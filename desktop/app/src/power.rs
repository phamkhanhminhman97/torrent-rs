// SPDX-FileCopyrightText: 2026 The superseedr Contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Keeps the Mac from sleeping or slowing the app down, only while there is a reason to.

use objc2::{
    rc::Retained,
    runtime::{NSObjectProtocol, ProtocolObject},
};
use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};

use crate::log::note;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Need {
    #[default]
    Nothing,
    /// Transfers go on behind a hidden window, where macOS would otherwise put the app to nap.
    Running,
    /// The same, and the Mac does not sleep by itself. Its display still may.
    Awake,
}

/// Belongs to one thread. Dropping it lets go.
#[derive(Default)]
pub struct Power {
    need: Need,
    held: Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
}

impl Power {
    pub fn set(&mut self, awake: bool, running: bool) {
        let need = match (awake, running) {
            (true, _) => Need::Awake,
            (false, true) => Need::Running,
            (false, false) => Need::Nothing,
        };
        if need == self.need {
            return;
        }
        note(format!("power: {need:?}"));
        self.release();
        self.need = need;
        let options = match need {
            Need::Nothing => return,
            Need::Running => NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
            Need::Awake => NSActivityOptions::UserInitiated,
        };
        // Plain letters: pmset garbles any other.
        let reason = NSString::from_str("Transferring torrents");
        self.held =
            Some(NSProcessInfo::processInfo().beginActivityWithOptions_reason(options, &reason));
    }

    fn release(&mut self) {
        if let Some(held) = self.held.take() {
            // SAFETY: it came from beginActivityWithOptions_reason and is ended once.
            unsafe { NSProcessInfo::processInfo().endActivity(&held) };
        }
    }
}

impl Drop for Power {
    fn drop(&mut self) {
        self.release();
    }
}
