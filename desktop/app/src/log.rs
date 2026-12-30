// SPDX-FileCopyrightText: 2026 The superseedr Contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! A short log.txt in the app's folder, for finding out what went wrong. The shell never writes the
//! name, path or link of a torrent into it. An error of the engine is kept as it came.

use std::{
    fmt::Display,
    fs::{self, File, OpenOptions},
    io::Write,
    path::Path,
    sync::{Mutex, OnceLock},
};

static FILE: OnceLock<Mutex<File>> = OnceLock::new();
const MOST: u64 = 200_000;

pub fn start(home: &Path) {
    let path = home.join("log.txt");
    let full = fs::metadata(&path).is_ok_and(|m| m.len() > MOST);
    if let Ok(file) = OpenOptions::new()
        .create(true)
        .write(true)
        .append(!full)
        .truncate(full)
        .open(path)
    {
        let _ = FILE.set(Mutex::new(file));
    }
}

pub fn note(text: impl Display) {
    eprintln!("{text}");
    if let Some(file) = FILE.get() {
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
        let _ = writeln!(file.lock().unwrap(), "{now} {text}");
    }
}
