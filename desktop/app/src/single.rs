// SPDX-FileCopyrightText: 2026 The superseedr Contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! One running app per data folder. A second launch hands over what it was given and ends.
//!
//! The single instance plugin of Tauri allows one per app identifier, so a test run on another folder
//! would only wake the installed app.

use std::{
    fs::{self, File},
    io::{self, Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::Path,
    thread,
    time::Duration,
};

use tauri::AppHandle;

use crate::{
    intake::{self, Intake},
    log::note,
    window,
};

const SOCKET: &str = "gop.sock";

/// The first instance gets the socket to listen on. For any other this returns None, after the first
/// one has been told.
pub fn claim(home: &Path, items: &[Intake]) -> io::Result<Option<UnixListener>> {
    let lock = File::create(home.join("gop.lock"))?;
    if lock.try_lock().is_ok() {
        // The lock lasts as long as the file stays open, which is until the app ends.
        std::mem::forget(lock);
        let socket = home.join(SOCKET);
        let _ = fs::remove_file(&socket);
        return UnixListener::bind(socket).map(Some);
    }
    let message = serde_json::to_vec(items)?;
    // The first instance may hold the lock and not listen yet.
    for _ in 0..20 {
        if let Ok(mut stream) = UnixStream::connect(home.join(SOCKET)) {
            stream.write_all(&message)?;
            return Ok(None);
        }
        thread::sleep(Duration::from_millis(100));
    }
    Err(io::Error::other("the running app does not answer"))
}

pub fn listen(app: AppHandle, socket: UnixListener) {
    thread::spawn(move || {
        for stream in socket.incoming().flatten() {
            let items = read(stream);
            note(format!("another launch: {} items", items.len()));
            window::show(&app);
            intake::deliver(&app, items);
        }
    });
}

fn read(mut stream: UnixStream) -> Vec<Intake> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let mut message = Vec::new();
    let _ = stream.read_to_end(&mut message);
    serde_json::from_slice(&message).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_launch_hands_over_its_items() {
        let home = tempfile::tempdir().unwrap();
        // Left behind by a crash.
        fs::write(home.path().join(SOCKET), "").unwrap();
        let socket = claim(home.path(), &[])
            .unwrap()
            .expect("the first one listens");
        let items = [Intake::Magnet {
            link: "magnet:?xt=urn:btih:00".into(),
        }];
        assert!(claim(home.path(), &items).unwrap().is_none());
        assert_eq!(read(socket.accept().unwrap().0), items);
        let other = tempfile::tempdir().unwrap();
        assert!(
            claim(other.path(), &[]).unwrap().is_some(),
            "another folder is another app"
        );
    }
}
