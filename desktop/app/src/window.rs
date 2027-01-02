// SPDX-FileCopyrightText: 2026 The superseedr Contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The one window. Closing it only hides it, so the page and the downloads go on.

use std::{
    fs,
    path::PathBuf,
    ptr::NonNull,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    thread,
    time::Duration,
};

use block2::RcBlock;
use objc2::{msg_send, runtime::AnyObject, sel};
use objc2_app_kit::{
    NSWindow, NSWindowDidChangeOcclusionStateNotification, NSWindowDidExitFullScreenNotification,
    NSWindowOcclusionState,
};
use objc2_foundation::{NSNotification, NSNotificationCenter, NSNotificationName, NSString};
use tauri::{
    AppHandle, DragDropEvent, Emitter, LogicalPosition, Manager, Theme, TitleBarStyle, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder, WindowEvent, webview::PageLoadEvent, window::Color,
};

use crate::{App, intake, log::note, prefs};

const LABEL: &str = "main";
/// How long the page may take to ask for its intake after loading. Then the window opens anyway.
const PATIENCE: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct State {
    /// The page has something to show. Until then the window stays hidden.
    drawn: AtomicBool,
    /// Some part of the window can be seen.
    seen: AtomicBool,
    /// Closed in full screen. It hides after macOS has brought it back from there.
    leaving: AtomicBool,
}

pub fn build(app: &AppHandle) -> tauri::Result<()> {
    let theme = theme(app.state::<App>().prefs.lock().unwrap().theme);
    let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::default())
        .title("torrent-rust")
        .inner_size(1120.0, 740.0)
        .min_inner_size(640.0, 480.0)
        .center()
        .title_bar_style(TitleBarStyle::Overlay)
        .hidden_title(true)
        // Inside the top of the glass list, level with the button beside them.
        .traffic_light_position(LogicalPosition::new(24.0, 33.0))
        .theme(theme)
        .background_color(backdrop(theme.unwrap_or(Theme::Light)))
        .visible(false)
        .on_page_load(|window, page| {
            if page.event() == PageLoadEvent::Finished {
                thread::spawn(move || {
                    thread::sleep(PATIENCE);
                    drawn(window.app_handle());
                });
            }
        })
        .build()?;
    // Only now is it known which theme the system has.
    window.set_background_color(Some(backdrop(window.theme()?)))?;
    window.with_webview(|webview| allow_glass(webview.inner().cast()))?;
    let handle = app.clone();
    window.on_window_event(move |event| on_event(&handle, event));
    if let Ok(frame) = fs::read_to_string(frame_file(app)) {
        // It also moves the window back when the display it was on is gone.
        ns_window(&window)?.setFrameFromString(&NSString::from_str(&frame));
    }
    let handle = app.clone();
    // SAFETY: these are constants of AppKit.
    let (occlusion, windowed) = unsafe {
        (
            NSWindowDidChangeOcclusionStateNotification,
            NSWindowDidExitFullScreenNotification,
        )
    };
    observe(&window, occlusion, move || seen_changed(&handle))?;
    let handle = app.clone();
    observe(&window, windowed, move || {
        if handle.state::<App>().window.leaving.swap(false, Relaxed) {
            hide(&handle);
        }
    })
}

fn get(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window(LABEL)
}

/// Lets the page use the system's Liquid Glass, through a WebKit switch that is not public.
/// Without it, or before macOS 26, style.css falls back to a plain blur.
fn allow_glass(webview: *mut AnyObject) {
    // SAFETY: tao hands over its live WKWebView on the main thread, and the method takes one BOOL.
    unsafe {
        let webview = &*webview;
        if msg_send![webview, respondsToSelector: sel!(_setUseSystemAppearance:)] {
            let _: () = msg_send![webview, _setUseSystemAppearance: true];
        }
    }
}

/// Attaches a file dialog to the window.
pub fn on_window(app: &AppHandle, dialog: rfd::AsyncFileDialog) -> rfd::AsyncFileDialog {
    get(app)
        .into_iter()
        .fold(dialog, |dialog, window| dialog.set_parent(&window))
}

fn ns_window(window: &WebviewWindow) -> tauri::Result<&NSWindow> {
    // SAFETY: tao owns the window, which is never destroyed, and callers are on the main thread.
    Ok(unsafe { &*window.ns_window()?.cast() })
}

/// Calls back on the main thread for as long as the app runs.
fn observe(
    window: &WebviewWindow,
    name: &NSNotificationName,
    call: impl Fn() + 'static,
) -> tauri::Result<()> {
    let block = RcBlock::new(move |_: NonNull<NSNotification>| call());
    // SAFETY: AppKit posts both notifications on the main thread, where `call` was made.
    let token = unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(name),
            Some(ns_window(window)?),
            None,
            &block,
        )
    };
    std::mem::forget(token);
    Ok(())
}

fn on_event(app: &AppHandle, event: &WindowEvent) {
    match event {
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            hide(app);
        }
        WindowEvent::ThemeChanged(theme) => {
            if let Some(window) = get(app) {
                let _ = window.set_background_color(Some(backdrop(*theme)));
            }
        }
        WindowEvent::DragDrop(event) => on_drag(app, event),
        _ => {}
    }
}

fn on_drag(app: &AppHandle, event: &DragDropEvent) {
    let torrents = |paths: &[PathBuf]| {
        paths
            .iter()
            .filter_map(|p| intake::from_path(p))
            .collect::<Vec<_>>()
    };
    let over = |over: bool| {
        let _ = app.emit("drag", serde_json::json!({ "over": over }));
    };
    match event {
        DragDropEvent::Enter { paths, .. } if !torrents(paths).is_empty() => over(true),
        DragDropEvent::Drop { paths, .. } => {
            over(false);
            intake::deliver(app, torrents(paths));
        }
        DragDropEvent::Leave => over(false),
        _ => {}
    }
}

/// The page has drawn itself. The window opens the first time this is called.
pub fn drawn(app: &AppHandle) {
    if !app.state::<App>().window.drawn.swap(true, Relaxed) {
        show(app);
    }
}

/// Brings the window to the front, from wherever it is.
pub fn show(app: &AppHandle) {
    let state = app.state::<App>();
    if !state.window.drawn.load(Relaxed) || state.engine.stopping() {
        return;
    }
    let Some(window) = get(app) else { return };
    state.window.leaving.store(false, Relaxed);
    let result = app
        .show()
        .and_then(|_| window.unminimize())
        .and_then(|_| window.show())
        .and_then(|_| window.set_focus());
    match result {
        Ok(()) => note("window: shown"),
        Err(e) => note(format!("window: {e}")),
    }
}

pub fn hide(app: &AppHandle) {
    let Some(window) = get(app) else { return };
    // Hidden straight from full screen, it would leave an empty black space behind.
    if window.is_fullscreen().unwrap_or(false) {
        app.state::<App>().window.leaving.store(true, Relaxed);
        let _ = window.set_fullscreen(false);
        return;
    }
    if let Ok(ns_window) = ns_window(&window) {
        let _ = fs::write(
            frame_file(app),
            ns_window.stringWithSavedFrame().to_string(),
        );
    }
    let _ = window.hide();
    note("window: hidden");
}

fn frame_file(app: &AppHandle) -> PathBuf {
    app.state::<App>().home.join("window.txt")
}

/// Sends the latest view to the page, unless nobody can see it.
pub fn send_view(app: &AppHandle) {
    let state = app.state::<App>();
    let view = state.latest.lock().unwrap().clone();
    if state.window.seen.load(Relaxed)
        && let Some(view) = view
    {
        let _ = app.emit("view", &*view);
    }
}

/// Closed, minimised, on another space, behind other windows, or in view again.
fn seen_changed(app: &AppHandle) {
    let Some(window) = get(app) else { return };
    let Ok(ns_window) = ns_window(&window) else {
        return;
    };
    let seen = ns_window
        .occlusionState()
        .contains(NSWindowOcclusionState::Visible);
    if app.state::<App>().window.seen.swap(seen, Relaxed) != seen {
        note(if seen {
            "window: in view"
        } else {
            "window: out of view"
        });
        send_view(app);
    }
}

pub fn badge(app: &AppHandle, count: usize) {
    if let Some(window) = get(app) {
        let _ = window.set_badge_count(Some(count as i64).filter(|&n| n > 0));
    }
}

/// Gives the window, its menus and the page's prefers-color-scheme the chosen theme.
pub fn set_theme(app: &AppHandle, choice: prefs::Theme) {
    let Some(window) = get(app) else { return };
    let _ = window.set_theme(theme(choice));
    if let Ok(theme) = window.theme() {
        let _ = window.set_background_color(Some(backdrop(theme)));
    }
}

fn theme(choice: prefs::Theme) -> Option<Theme> {
    match choice {
        prefs::Theme::System => None,
        prefs::Theme::Light => Some(Theme::Light),
        prefs::Theme::Dark => Some(Theme::Dark),
    }
}

/// The colour of the window before the page covers it, the same as the page's own.
fn backdrop(theme: Theme) -> Color {
    match theme {
        Theme::Dark => Color(0x13, 0x14, 0x17, 0xFF),
        _ => Color(0xF4, 0xF5, 0xF7, 0xFF),
    }
}
