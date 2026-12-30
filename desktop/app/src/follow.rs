// SPDX-FileCopyrightText: 2026 The superseedr Contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Everything that happens because of what the engine reports.

use std::{
    sync::Arc,
    thread,
    time::{Duration, SystemTime},
};

use superseedr::desktop::{Command, Phase, View};
use tauri::{AppHandle, Emitter, Manager, async_runtime};

use crate::{App, engine, finish::Finishes, log::note, notify, power::Power, window};

pub fn start(app: AppHandle) {
    thread::spawn(move || {
        let state = app.state::<App>();
        let since = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let mut finishes = Finishes::new(since);
        let mut power = Power::default();
        let mut badge = 0;
        engine::each_view(state.engine.views(), |view| {
            *state.latest.lock().unwrap() = Some(view.clone());
            window::send_view(&app);
            finished(&app, &mut finishes, &view);
            let downloads = view
                .torrents
                .iter()
                .filter(|t| t.phase == Phase::Downloading)
                .count();
            power.set(
                downloads > 0 && state.prefs.lock().unwrap().keep_awake,
                moving(&view),
            );
            if badge != downloads {
                badge = downloads;
                window::badge(&app, badge);
            }
        });
        window::badge(&app, 0);
        drop(power);
        let why = state
            .engine
            .wait(Duration::from_secs(5))
            .unwrap_or_else(|| "it stopped answering".into());
        if !state.engine.stopping() {
            note(format!("engine: stopped, {why}"));
            engine_stopped(&app, why);
        }
    });
}

/// Something is being sent or received, or may be asked for at any moment.
fn moving(view: &View) -> bool {
    view.torrents
        .iter()
        .any(|t| !matches!(t.phase, Phase::Paused | Phase::Done | Phase::Missing))
}

fn finished(app: &AppHandle, finishes: &mut Finishes, view: &Arc<View>) {
    let state = app.state::<App>();
    let prefs = state.prefs.lock().unwrap().clone();
    for torrent in finishes.next(view) {
        note("a download finished");
        if prefs.notify_done {
            notify::show(
                &torrent.hash,
                prefs.words().pick("Đã tải xong", "Download finished"),
                &torrent.name,
            );
        }
        if !prefs.keep_sharing && torrent.phase == Phase::Seeding {
            let (app, hash) = (app.clone(), torrent.hash.clone());
            async_runtime::spawn(async move {
                if let Err(e) = app.state::<App>().engine.act(Command::Pause { hash }).await {
                    note(format!("pausing a finished download: {e}"));
                }
            });
        }
    }
}

/// Tells the page, now or as soon as it listens.
fn engine_stopped(app: &AppHandle, why: String) {
    let state = app.state::<App>();
    let inbox = state.inbox.lock().unwrap();
    *state.stopped.lock().unwrap() = Some(why.clone());
    if inbox.page_ready {
        let _ = app.emit("engine-stopped", why);
    }
}
