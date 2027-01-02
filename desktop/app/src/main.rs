// SPDX-FileCopyrightText: 2026 The superseedr Contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The macOS shell of torrent-rust. It owns the window and everything the system has to do with it, and carries
//! data between the superseedr engine and the page. desktop/CONTRACT.md lists the commands and events.

mod engine;
mod fake;
mod finder;
mod finish;
mod follow;
mod intake;
mod log;
mod menu;
mod notify;
mod power;
mod prefs;
mod quit;
mod single;
mod window;

use std::{
    env, fs,
    path::{Path, PathBuf},
    process,
    sync::{Arc, Mutex},
};

use serde_json::{Map, Value};
use superseedr::desktop::{Command, Options, Reply, View};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, async_runtime};
use tokio::sync::oneshot;

use engine::Engine;
use intake::{Inbox, Intake};
use log::note;
use prefs::{Prefs, Shown};

/// From the app's first name, Góp. Changing it would make this another app to macOS, without the
/// torrents and permissions it has.
const IDENTIFIER: &str = "io.github.phamkhanhminhman97.gop";

pub struct App {
    /// Holds the engine's data and the shell's own files.
    home: PathBuf,
    downloads: PathBuf,
    engine: Engine,
    /// None before the first view.
    latest: Mutex<Option<Arc<View>>>,
    prefs: Mutex<Prefs>,
    inbox: Mutex<Inbox>,
    /// Why the engine stopped, when nobody asked it to.
    stopped: Mutex<Option<String>>,
    window: window::State,
}

impl App {
    fn prefs_file(&self) -> PathBuf {
        self.home.join("prefs.json")
    }

    fn allowed(&self, path: &Path) -> Result<PathBuf, String> {
        let view = self.latest.lock().unwrap().clone();
        finder::allowed(path, view.as_deref(), &self.downloads)
    }
}

#[tauri::command]
async fn act(app: AppHandle, command: Command) -> Result<Reply, String> {
    let state = app.state::<App>();
    let reply = state.engine.act(command).await?;
    if matches!(
        reply,
        Reply::Added {
            duplicate: false,
            ..
        }
    ) && state.prefs.lock().unwrap().notify_done
    {
        notify::ask();
    }
    Ok(reply)
}

#[tauri::command]
fn view(state: State<App>) -> Option<Arc<View>> {
    state.latest.lock().unwrap().clone()
}

#[tauri::command]
fn prefs(state: State<App>) -> Shown {
    state.prefs.lock().unwrap().shown()
}

#[tauri::command]
fn set_prefs(app: AppHandle, patch: Map<String, Value>) -> Result<Shown, String> {
    let state = app.state::<App>();
    let (old, new) = {
        let mut prefs = state.prefs.lock().unwrap();
        let new = prefs.patched(patch)?;
        new.save(&state.prefs_file()).map_err(|e| e.to_string())?;
        (std::mem::replace(&mut *prefs, new.clone()), new)
    };
    if old.theme != new.theme {
        window::set_theme(&app, new.theme);
    }
    if old.words() != new.words() {
        menu::set(&app, new.words()).map_err(|e| e.to_string())?;
    }
    Ok(new.shown())
}

#[tauri::command]
async fn pick_torrents(app: AppHandle) -> Result<Vec<PathBuf>, String> {
    let files = pick(&app, |dialog| {
        dialog.add_filter("Torrent", &["torrent"]).pick_files()
    })
    .await?;
    Ok(files
        .unwrap_or_default()
        .iter()
        .map(|f| f.path().into())
        .collect())
}

#[tauri::command]
async fn pick_folder(app: AppHandle, current: Option<PathBuf>) -> Result<Option<PathBuf>, String> {
    let folder = pick(&app, |dialog| {
        let dialog = dialog.set_can_create_directories(true);
        current
            .into_iter()
            .fold(dialog, |dialog, folder| dialog.set_directory(folder))
            .pick_folder()
    });
    Ok(folder.await?.map(|f| f.path().into()))
}

/// Opens a file dialog on the window. macOS wants it made on the main thread, not waited for there.
async fn pick<T: Send + 'static, F: Future<Output = Option<T>> + Send + 'static>(
    app: &AppHandle,
    open: impl FnOnce(rfd::AsyncFileDialog) -> F + Send + 'static,
) -> Result<Option<T>, String> {
    let (send, answer) = oneshot::channel();
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let dialog = window::on_window(&handle, rfd::AsyncFileDialog::new());
        let choice = open(dialog);
        async_runtime::spawn(async move {
            let _ = send.send(choice.await);
        });
    })
    .map_err(|e| e.to_string())?;
    answer.await.map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn reveal(state: State<App>, path: PathBuf) -> Result<(), String> {
    finder::reveal(&state.allowed(&path)?)
}

#[tauri::command(async)]
fn open_path(state: State<App>, path: PathBuf) -> Result<(), String> {
    finder::open_or_reveal(&state.allowed(&path)?)
}

/// The page asks for this once it listens, so it also counts as the page being ready.
#[tauri::command]
fn take_intake(app: AppHandle) -> Vec<Intake> {
    let state = app.state::<App>();
    let waiting = {
        let mut inbox = state.inbox.lock().unwrap();
        inbox.page_ready = true;
        std::mem::take(&mut inbox.waiting)
    };
    if let Some(why) = &*state.stopped.lock().unwrap() {
        let _ = app.emit("engine-stopped", why);
    }
    window::drawn(&app);
    waiting
}

fn main() {
    let user = env::home_dir().expect("the user has a home folder");
    let home = env::var_os("TORRENT_RUST_DIR").map_or_else(
        || user.join("Library/Application Support").join(IDENTIFIER),
        PathBuf::from,
    );
    let downloads = user.join("Downloads");
    fs::create_dir_all(&home).expect("the data folder can be created");

    let here = env::current_dir().unwrap_or_default();
    let given: Vec<_> = env::args()
        .skip(1)
        .filter_map(|arg| intake::from_arg(&arg, &here))
        .collect();
    let socket = match single::claim(&home, &given) {
        Ok(Some(socket)) => socket,
        Ok(None) => return println!("torrent-rust is already running"),
        Err(e) => {
            eprintln!("torrent-rust could not start: {e}");
            process::exit(1);
        }
    };
    log::start(&home);
    note(format!(
        "torrent-rust {} started",
        env!("CARGO_PKG_VERSION")
    ));

    let options = Options {
        home: home.clone(),
        download_folder: downloads.clone(),
    };
    let state = App {
        engine: Engine::start(options).expect("the engine's threads can be started"),
        latest: Mutex::default(),
        prefs: Mutex::new(Prefs::load(&home.join("prefs.json"))),
        inbox: Mutex::new(Inbox {
            page_ready: false,
            waiting: given,
        }),
        stopped: Mutex::default(),
        window: window::State::default(),
        home,
        downloads,
    };
    tauri::Builder::default()
        // Before anything else: macOS passes on the files the app was opened with before setup runs.
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            act,
            view,
            prefs,
            set_prefs,
            pick_torrents,
            pick_folder,
            reveal,
            open_path,
            take_intake
        ])
        .on_menu_event(menu::on_event)
        // macOS ends the page's process when memory runs short, which leaves an empty window.
        .on_web_content_process_terminate(|page| {
            note("page: ended by macOS, loading it again");
            page.state::<App>().inbox.lock().unwrap().page_ready = false;
            let _ = page.reload();
        })
        .setup(|app| {
            let app = app.handle();
            let words = app.state::<App>().prefs.lock().unwrap().words();
            menu::set(app, words)?;
            window::build(app)?;
            notify::start(app);
            quit::wait_for_engine(app);
            single::listen(app.clone(), socket);
            follow::start(app.clone());
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("the app could not start")
        .run(|app, event| match event {
            RunEvent::Opened { urls } => {
                intake::deliver(app, urls.iter().filter_map(intake::from_url).collect())
            }
            // The Dock icon was clicked, or the app was opened again from Finder.
            RunEvent::Reopen { .. } => window::show(app),
            RunEvent::Exit => note("ended"),
            _ => {}
        });
}
