// SPDX-FileCopyrightText: 2026 The superseedr Contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Lets the engine save before the app ends.
//!
//! Cmd+Q, Quit in the Dock and logging out all end in `terminate:` of NSApplication, which asks the
//! app's delegate whether it may go on. The delegate that tao installs has no answer to that question,
//! so macOS would end the app in the middle of a write. The answer is added to its class here.

use std::{ffi::CStr, mem::transmute, sync::OnceLock, thread, time::Duration};

use block2::RcBlock;
use objc2::{
    MainThreadMarker,
    ffi::class_addMethod,
    runtime::{AnyClass, AnyObject, Imp, Sel},
    sel,
};
use objc2_app_kit::{NSApplication, NSApplicationTerminateReply};
use objc2_core_foundation::{CFRunLoop, kCFRunLoopCommonModes};
use tauri::{AppHandle, Manager, async_runtime};
use tokio::signal::unix::{SignalKind, signal};

use crate::{App, log::note, window};

/// superseedr itself gives its shutdown 20 seconds.
const LIMIT: Duration = Duration::from_secs(25);
static APP: OnceLock<AppHandle> = OnceLock::new();

type ShouldTerminate =
    unsafe extern "C-unwind" fn(&AnyObject, Sel, &NSApplication) -> NSApplicationTerminateReply;

/// Call on the main thread, once the app runs.
pub fn wait_for_engine(app: &AppHandle) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let ns_app = NSApplication::sharedApplication(mtm);
    let Some(delegate) = ns_app.delegate() else {
        return;
    };
    let _ = APP.set(app.clone());
    let object: &AnyObject = (*delegate).as_ref();
    let class: *const AnyClass = object.class();
    const TYPES: &CStr = c"Q@:@";
    // SAFETY: the function has the signature of applicationShouldTerminate:, which TYPES describes.
    let added = unsafe {
        class_addMethod(
            class.cast_mut(),
            sel!(applicationShouldTerminate:),
            transmute::<ShouldTerminate, Imp>(should_terminate),
            TYPES.as_ptr(),
        )
    };
    if !added.as_bool() {
        note("quit: the delegate answers for itself");
    }
    // NSApplication looks up what its delegate can do when it is set.
    ns_app.setDelegate(None);
    ns_app.setDelegate(Some(&delegate));
    // pkill, as in scripts/install.sh, and Ctrl-C in a terminal end the app the same way. The engine
    // stops by itself on both, which would leave the window without it.
    for kind in [SignalKind::terminate(), SignalKind::interrupt()] {
        async_runtime::spawn(async move {
            let Ok(mut signal) = signal(kind) else { return };
            while signal.recv().await.is_some() {
                on_main(|ns_app| ns_app.terminate(None));
            }
        });
    }
}

/// Runs `call` on the main thread, also while `terminate:` sits there in a loop of its own waiting for
/// the reply. What goes through run_on_main_thread of Tauri may stand still then.
fn on_main(call: fn(&NSApplication)) {
    let Some(main) = CFRunLoop::main() else {
        return;
    };
    let block = RcBlock::new(move || {
        if let Some(mtm) = MainThreadMarker::new() {
            call(&NSApplication::sharedApplication(mtm));
        }
    });
    // SAFETY: the mode is a constant of the system, and the block holds nothing but a function.
    unsafe {
        main.perform_block(
            kCFRunLoopCommonModes.map(|mode| mode.as_ref()),
            Some(&block),
        )
    };
    main.wake_up();
}

unsafe extern "C-unwind" fn should_terminate(
    _: &AnyObject,
    _: Sel,
    _: &NSApplication,
) -> NSApplicationTerminateReply {
    let Some(app) = APP.get() else {
        return NSApplicationTerminateReply::TerminateNow;
    };
    let state = app.state::<App>();
    window::hide(app);
    if !state.engine.stop() {
        return NSApplicationTerminateReply::TerminateNow;
    }
    note("quit: waiting for the engine");
    thread::spawn(move || {
        match app.state::<App>().engine.wait(LIMIT) {
            Some(_) => note("quit: the engine has stopped"),
            None => note("quit: the engine did not stop in time"),
        }
        on_main(|ns_app| ns_app.replyToApplicationShouldTerminate(true));
    });
    NSApplicationTerminateReply::TerminateLater
}
