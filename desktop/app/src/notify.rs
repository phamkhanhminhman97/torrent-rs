// SPDX-FileCopyrightText: 2026 The superseedr Contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Notifications through the system's own framework, so that a click can open the window.

use std::sync::{Once, OnceLock};

use block2::{DynBlock, RcBlock};
use objc2::{
    AnyThread, define_class, msg_send,
    rc::Retained,
    runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject},
};
use objc2_foundation::{NSBundle, NSError, NSString};
use objc2_user_notifications::*;
use tauri::AppHandle;

use crate::{log::note, window};

static APP: OnceLock<AppHandle> = OnceLock::new();

/// Asking for the notification center outside an app bundle ends the process.
fn center() -> Option<Retained<UNUserNotificationCenter>> {
    NSBundle::mainBundle().bundleIdentifier()?;
    Some(UNUserNotificationCenter::currentNotificationCenter())
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and Delegate does not implement Drop.
    #[unsafe(super(NSObject))]
    #[name = "GopNotificationDelegate"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        // Without this macOS hides a notification that arrives while the window is in front.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            done: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            done.call((UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::List
                | UNNotificationPresentationOptions::Sound,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            _response: &UNNotificationResponse,
            done: &DynBlock<dyn Fn()>,
        ) {
            if let Some(app) = APP.get() {
                window::show(app);
            }
            done.call(());
        }
    }
);

/// Listens for clicks. It has to be set before the app has finished launching, or the click that
/// started the app is lost.
pub fn start(app: &AppHandle) {
    let _ = APP.set(app.clone());
    let Some(center) = center() else { return };
    let delegate: Retained<Delegate> = unsafe { msg_send![Delegate::alloc(), init] };
    center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    // The center does not keep its delegate, and this one has to last as long as the app.
    std::mem::forget(delegate);
}

/// macOS shows its question once in the life of the app and remembers the answer. Its settings say
/// "denied" also before it was ever asked, so they are not looked at.
pub fn ask() {
    static ASKED: Once = Once::new();
    ASKED.call_once(|| {
        let Some(center) = center() else { return };
        center.requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
            &RcBlock::new(|granted: Bool, error: *mut NSError| {
                note(format!("notifications: allowed {}", granted.as_bool()));
                report(error);
            }),
        );
    });
}

pub fn show(id: &str, title: &str, body: &str) {
    let Some(center) = center() else {
        return note("notifications: none outside an app bundle");
    };
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    content.setBody(&NSString::from_str(body));
    content.setSound(Some(&UNNotificationSound::defaultSound()));
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
        &NSString::from_str(id),
        &content,
        None,
    );
    center.addNotificationRequest_withCompletionHandler(&request, Some(&RcBlock::new(report)));
}

fn report(error: *mut NSError) {
    // SAFETY: the system passes null or an error that is valid for the length of the call.
    if let Some(error) = unsafe { error.as_ref() } {
        note(format!("notifications: {}", error.localizedDescription()));
    }
}
