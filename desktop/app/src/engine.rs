// SPDX-FileCopyrightText: 2026 The superseedr Contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Runs the superseedr engine on its own threads and passes commands to it.

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

use superseedr::desktop::{self, Command, Options, Reply, Request, View};
use tauri::async_runtime::block_on;
use tokio::sync::{mpsc, oneshot, watch};

use crate::{fake, log::note};

pub struct Engine {
    requests: mpsc::Sender<Request>,
    views: watch::Receiver<Arc<View>>,
    /// Dropped or used once, to make the engine save and stop.
    stop: Mutex<Option<oneshot::Sender<()>>>,
    /// Why the engine ended, once it has.
    ended: watch::Receiver<Option<String>>,
}

impl Engine {
    pub fn start(options: Options) -> std::io::Result<Self> {
        let (requests, inbox) = mpsc::channel(64);
        let (view, views) = watch::channel(Arc::default());
        let (stop, stopped) = oneshot::channel();
        let (end, ended) = watch::channel(None);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        // The stack is what a main thread gets, which is where the terminal client runs this.
        thread::Builder::new()
            .name("engine".into())
            .stack_size(8 << 20)
            .spawn(move || {
                let result = catch_unwind(AssertUnwindSafe(|| {
                    if std::env::var_os("TORRENT_RUST_FAKE").is_some_and(|v| v == "1") {
                        runtime.block_on(fake::run(options, inbox, view, stopped))
                    } else {
                        runtime.block_on(desktop::run(options, inbox, view, stopped))
                    }
                }));
                let why = match result {
                    Ok(Ok(())) => "it finished without being asked to".into(),
                    Ok(Err(e)) => e.to_string(),
                    Err(_) => "it crashed".into(),
                };
                end.send_replace(Some(why));
                runtime.shutdown_background();
            })?;
        Ok(Self {
            requests,
            views,
            stop: Mutex::new(Some(stop)),
            ended,
        })
    }

    pub async fn act(&self, command: Command) -> Result<Reply, String> {
        let gone = || {
            self.ended
                .borrow()
                .clone()
                .unwrap_or_else(|| "The engine is stopping".into())
        };
        let (reply, answer) = oneshot::channel();
        self.requests
            .send(Request { command, reply })
            .await
            .map_err(|_| gone())?;
        answer.await.map_err(|_| gone())?
    }

    pub fn views(&self) -> watch::Receiver<Arc<View>> {
        self.views.clone()
    }

    /// Asks the engine to save and stop. False when there is nothing to wait for.
    pub fn stop(&self) -> bool {
        self.stop.lock().unwrap().take();
        self.ended.borrow().is_none()
    }

    /// The quit was asked for, so the engine ending is not a fault.
    pub fn stopping(&self) -> bool {
        self.stop.lock().unwrap().is_none()
    }

    /// Waits until the engine has ended and says why. None when that takes longer than `limit`.
    pub fn wait(&self, limit: Duration) -> Option<String> {
        let mut ended = self.ended.clone();
        block_on(async {
            let end = tokio::time::timeout(limit, ended.wait_for(Option::is_some))
                .await
                .ok()?
                .ok()?;
            end.clone()
        })
    }
}

/// Ends quietly when the engine does.
pub fn each_view(mut views: watch::Receiver<Arc<View>>, mut use_view: impl FnMut(Arc<View>)) {
    while block_on(views.changed()).is_ok() {
        let view = views.borrow_and_update().clone();
        use_view(view);
    }
    note("engine: no more views");
}
