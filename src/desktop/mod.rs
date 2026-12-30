// SPDX-FileCopyrightText: 2026 The superseedr Contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Runs the engine inside a desktop app: commands in, one `View` per second out.

pub(crate) mod detail;
pub(crate) mod intake;
mod model;
#[cfg(test)]
mod tests;
pub(crate) mod view;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{mpsc, oneshot, watch};

use crate::app::native_desktop::{Link, Session};
use crate::app::{App, AppRuntimeMode};
use crate::native::entrypoint;
use crate::persistence::AppPersistence;
use crate::telemetry::download_diagnostics;

pub use model::*;

pub type Error = Box<dyn std::error::Error + Send + Sync>;

/// One command and where its answer goes. Errors are short English sentences.
pub struct Request {
    pub command: Command,
    pub reply: oneshot::Sender<Result<Reply, String>>,
}

pub struct Options {
    /// Holds config, data and state. Nothing is read or written elsewhere,
    /// apart from the folders the user downloads into.
    pub home: PathBuf,
    /// Used until the user picks a folder.
    pub download_folder: PathBuf,
}

/// Runs until `shutdown` fires or its sender is dropped, then saves and stops.
/// Ctrl-C and SIGTERM stop it too. A process can only ever use one `home`.
pub async fn run(
    options: Options,
    requests: mpsc::Receiver<Request>,
    view: watch::Sender<Arc<View>>,
    shutdown: oneshot::Receiver<()>,
) -> Result<(), Error> {
    // The engine's futures are large and cannot move between threads. Its own
    // runtime also guarantees that nothing keeps running once this returns.
    let (finished, outcome) = oneshot::channel();
    std::thread::Builder::new()
        .name("superseedr".into())
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            let _ = finished.send(run_here(options, requests, view, shutdown));
        })?;
    outcome
        .await
        .unwrap_or_else(|_| Err("The engine stopped unexpectedly.".into()))
}

fn run_here(
    options: Options,
    requests: mpsc::Receiver<Request>,
    view: watch::Sender<Arc<View>>,
    shutdown: oneshot::Receiver<()>,
) -> Result<(), Error> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(async {
        let mut app = open(&options.home).await?;
        let (jobs_in, jobs) = mpsc::channel(16);
        tokio::spawn(intake::front_desk(requests, jobs_in));
        let mut link = Link {
            jobs,
            view,
            shutdown,
        };
        app.run_desktop(Session::new(options.download_folder), &mut link)
            .await
            .map_err(readable)?;
        match app.app_state.checkpoint.last_error.take() {
            Some(error) => Err(format!("Your list could not be saved: {error}").into()),
            None => Ok(()),
        }
    });
    runtime.shutdown_timeout(Duration::from_secs(2));
    result
}

/// The desktop's version of the terminal client's startup.
async fn open(home: &Path) -> Result<App, Error> {
    let home = std::path::absolute(home)?;
    crate::config::use_desktop_home(&home)?;
    let lock = entrypoint::try_acquire_app_lock()?.ok_or("Another copy is already running.")?;

    let persistence = AppPersistence::native();
    if crate::config::local_settings_path().is_some_and(|path| !path.exists()) {
        persistence.save_settings(&first_settings())?;
    }
    let mut settings = persistence.load_settings()?;
    // Only the terminal client draws graphs, and both of these keep the hashes
    // of torrents that were only previewed or have been removed.
    settings.persist_graph_history = false;
    settings.download_diagnostics.global.detail = download_diagnostics::Detail::Off;
    crate::config::ensure_watch_directories(&settings)?;

    let private_build = !cfg!(all(feature = "dht", feature = "pex"));
    if settings.private_client && !private_build {
        return Err("These settings belong to a build for private trackers.".into());
    }
    let client_id = if settings.client_id.is_empty() {
        Some(entrypoint::generate_client_id_string())
    } else {
        crate::peer_manager::refresh_superseedr_peer_id_version(&settings.client_id)
    };
    if client_id.is_some() || settings.private_client != private_build {
        settings.client_id = client_id.unwrap_or(settings.client_id);
        settings.private_client = private_build;
        persistence.save_settings(&settings)?;
    }

    // Apps opened from Finder start with room for 256 open files, which the
    // engine would read as a very small machine.
    #[cfg(unix)]
    let _ = rlimit::increase_nofile_limit(10_240);

    App::new_with_lock_and_persistence(settings, AppRuntimeMode::Normal, Some(lock), persistence)
        .await
        .map_err(readable)
}

fn first_settings() -> crate::config::Settings {
    let defaults = crate::config::Settings::default();
    crate::config::Settings {
        client_port: free_port().unwrap_or(defaults.client_port),
        ..defaults
    }
}

/// Upstream's default port is likely taken when the terminal client is installed
/// too. The range stays clear of the ports macOS hands out by itself.
fn free_port() -> Option<u16> {
    use rand::RngExt;
    let mut rng = rand::rng();
    std::iter::repeat_with(|| rng.random_range(20_000..45_000))
        .take(50)
        .find(|port| crate::networking::port_is_free(*port))
}

fn readable(error: Box<dyn std::error::Error>) -> Error {
    error.to_string().into()
}
