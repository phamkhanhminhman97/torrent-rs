// SPDX-FileCopyrightText: 2026 The superseedr Contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Torrent files and magnet links handed to the app from outside: Finder, a browser, a drop on the
//! window, or a second launch.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, Url};

use crate::{App, log::note, window};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Intake {
    File { path: PathBuf },
    Magnet { link: String },
}

/// What arrived before the page could take it.
#[derive(Default)]
pub struct Inbox {
    pub page_ready: bool,
    pub waiting: Vec<Intake>,
}

pub fn from_path(path: &Path) -> Option<Intake> {
    let torrent = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("torrent"));
    torrent.then(|| Intake::File { path: path.into() })
}

pub fn from_url(url: &Url) -> Option<Intake> {
    match url.scheme() {
        "magnet" => Some(Intake::Magnet {
            link: url.to_string(),
        }),
        "file" => from_path(&url.to_file_path().ok()?),
        _ => None,
    }
}

/// A command line argument. Relative paths start from `folder`.
pub fn from_arg(arg: &str, folder: &Path) -> Option<Intake> {
    match Url::parse(arg) {
        Ok(url) => from_url(&url),
        Err(_) => from_path(&folder.join(arg)),
    }
}

/// Passes items to the page, or keeps them until it asks, and brings the window forward.
pub fn deliver(app: &AppHandle, items: Vec<Intake>) {
    if items.is_empty() {
        return;
    }
    note(format!("intake: {}", items.len()));
    {
        let state = app.state::<App>();
        let mut inbox = state.inbox.lock().unwrap();
        if inbox.page_ready {
            for item in items {
                let _ = app.emit("intake", item);
            }
        } else {
            inbox.waiting.extend(items);
        }
    }
    window::show(app);
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn url(text: &str) -> Option<Intake> {
        from_url(&Url::parse(text).unwrap())
    }

    fn file(path: &str) -> Option<Intake> {
        Some(Intake::File { path: path.into() })
    }

    #[test]
    fn urls_from_finder_and_browsers() {
        assert_eq!(
            url("file:///tmp/M%C3%A1i%20ng%C3%B3i.torrent"),
            file("/tmp/Mái ngói.torrent")
        );
        assert_eq!(url("file:///tmp/notes.txt"), None);
        assert_eq!(url("https://example.org/a.torrent"), None);
        let link = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=Old+map&tr=udp%3A%2F%2Ftracker.example%3A1";
        assert_eq!(url(link), Some(Intake::Magnet { link: link.into() }));
        assert_eq!(
            url("MAGNET:?xt=urn:btih:00"),
            Some(Intake::Magnet {
                link: "magnet:?xt=urn:btih:00".into()
            })
        );
    }

    #[test]
    fn only_torrent_files_are_taken() {
        assert_eq!(from_path(Path::new("/a/B.TORRENT")), file("/a/B.TORRENT"));
        assert_eq!(from_path(Path::new("/a/torrent")), None);
        assert_eq!(from_path(Path::new("/a/b.torrent.zip")), None);
    }

    #[test]
    fn arguments_of_a_second_launch() {
        let here = Path::new("/here");
        assert_eq!(from_arg("a.torrent", here), file("/here/a.torrent"));
        assert_eq!(from_arg("/b/a.torrent", here), file("/b/a.torrent"));
        assert_eq!(from_arg("--version", here), None);
        assert!(matches!(
            from_arg("magnet:?xt=urn:btih:00", here),
            Some(Intake::Magnet { .. })
        ));
    }

    #[test]
    fn the_page_gets_the_shape_in_the_contract() {
        assert_eq!(
            json!(from_path(Path::new("/a.torrent"))),
            json!({"kind": "file", "path": "/a.torrent"})
        );
        assert_eq!(
            json!(url("magnet:?xt=1")),
            json!({"kind": "magnet", "link": "magnet:?xt=1"})
        );
    }
}
