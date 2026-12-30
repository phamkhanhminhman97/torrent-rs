// SPDX-FileCopyrightText: 2026 The superseedr Contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Shows and opens downloaded items. The page names a path, and only paths that belong to a torrent
//! or are the download folder itself get through.

use std::{
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::Command,
};

use objc2_foundation::{NSArray, NSString, NSURL, NSURLContentTypeKey};
use objc2_uniform_type_identifiers::{
    UTType, UTTypeBundle, UTTypeExecutable, UTTypeInternetLocation, UTTypePackage, UTTypeScript,
};
use superseedr::desktop::View;

pub fn reveal(path: &Path) -> Result<(), String> {
    open(&["-R"], path)
}

/// Opens an item with its usual app. Anything that would run when opened is shown in Finder instead:
/// it came from strangers, and macOS does not check files that a torrent app wrote.
pub fn open_or_reveal(path: &Path) -> Result<(), String> {
    if runs(path) {
        reveal(path)
    } else {
        open(&[], path)
    }
}

fn open(options: &[&str], path: &Path) -> Result<(), String> {
    let result = Command::new("/usr/bin/open")
        .args(options)
        .arg(path)
        .output()
        .map_err(|e| e.to_string())?;
    if result.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&result.stderr).trim().into())
    }
}

/// The real path behind `path`, if the page may use it.
pub fn allowed(path: &Path, view: Option<&View>, downloads: &Path) -> Result<PathBuf, String> {
    let real = path
        .canonicalize()
        .map_err(|_| "This item is no longer on disk")?;
    let is = |other: &Path| other.canonicalize().is_ok_and(|other| real == other);
    // Links are followed first, so one inside a torrent does not lead out of it.
    let within = |root: &Path| root.canonicalize().is_ok_and(|root| real.starts_with(root));
    let known = is(downloads)
        || view.is_some_and(|view| {
            view.settings.download_folder.as_deref().is_some_and(is)
                || view
                    .torrents
                    .iter()
                    .filter_map(|t| t.location.as_deref())
                    .any(within)
                || view
                    .focus
                    .iter()
                    .flat_map(|f| &f.files)
                    .filter_map(|f| f.location.as_deref())
                    .any(is)
        });
    if known {
        Ok(real)
    } else {
        Err("This item does not belong to a torrent".into())
    }
}

/// Opening it would start a program, a script, an installer or a link. An item macOS cannot name the
/// kind of counts as one.
fn runs(path: &Path) -> bool {
    // Kinds that do something when opened, although macOS does not call them executable.
    const ACTIVE: [&str; 4] = ["mobileconfig", "pkg", "shortcut", "terminal"];
    if path
        .extension()
        .is_some_and(|e| ACTIVE.iter().any(|a| e.eq_ignore_ascii_case(a)))
    {
        return true;
    }
    let Some(kind) = kind(path) else { return true };
    // SAFETY: constants of the system, there since macOS 11.
    let active = unsafe {
        [
            UTTypeExecutable,
            UTTypeScript,
            UTTypeBundle,
            UTTypePackage,
            UTTypeInternetLocation,
        ]
    };
    active.iter().any(|a| kind.conformsToType(a))
}

fn kind(path: &Path) -> Option<objc2::rc::Retained<UTType>> {
    let text = std::str::from_utf8(path.as_os_str().as_bytes()).ok()?;
    let url = NSURL::fileURLWithPath(&NSString::from_str(text));
    // SAFETY: a constant of the system, there since macOS 11.
    let key = unsafe { NSURLContentTypeKey };
    let values = url
        .resourceValuesForKeys_error(&NSArray::from_slice(&[key]))
        .ok()?;
    values.objectForKey(key)?.downcast().ok()
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };

    use superseedr::desktop::{Phase, Settings, Torrent};

    use super::*;

    fn view(location: PathBuf, downloads: PathBuf) -> View {
        let torrent = Torrent {
            hash: "a".into(),
            name: "Tile patterns".into(),
            phase: Phase::Seeding,
            progress: 1.0,
            size: 1,
            downloaded: 1,
            uploaded: 0,
            download_speed: 0,
            upload_speed: 0,
            eta: None,
            peers: 0,
            file_count: 1,
            largest: None,
            added_at: None,
            location: Some(location),
        };
        let settings = Settings {
            download_folder: Some(downloads),
            ..Settings::default()
        };
        View {
            torrents: vec![torrent],
            settings,
            ..View::default()
        }
    }

    #[test]
    fn only_items_of_a_torrent_get_through() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        fs::create_dir_all(at("downloads/tiles/old")).unwrap();
        fs::create_dir_all(at("downloads/tiles-private")).unwrap();
        for name in [
            "downloads/tiles/old/a.txt",
            "downloads/other.txt",
            "downloads/tiles-private/b.txt",
            "secret.txt",
        ] {
            fs::write(at(name), "x").unwrap();
        }
        symlink(at("secret.txt"), at("downloads/tiles/way-out.txt")).unwrap();
        let view = view(at("downloads/tiles"), at("downloads"));
        let check = |name: &str| allowed(&at(name), Some(&view), Path::new("/nowhere"));

        assert_eq!(
            check("downloads/tiles"),
            Ok(at("downloads/tiles").canonicalize().unwrap())
        );
        assert!(check("downloads/tiles/old/a.txt").is_ok());
        assert!(check("downloads").is_ok());
        for outside in [
            "downloads/other.txt",
            "downloads/tiles-private/b.txt",
            "downloads/tiles/../other.txt",
            "downloads/tiles/way-out.txt",
            "downloads/tiles/gone.txt",
            "secret.txt",
            "",
        ] {
            assert!(check(outside).is_err(), "{outside}");
        }
        assert!(
            allowed(&at("downloads"), None, &at("downloads")).is_ok(),
            "before the first view"
        );
        assert!(allowed(&at("downloads/tiles"), None, &at("downloads")).is_err());
    }

    #[test]
    fn nothing_that_runs_is_opened() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, content: &[u8], mode: u32| {
            let path = dir.path().join(name);
            fs::write(&path, content).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
            path
        };
        let folder = |name: &str| {
            let path = dir.path().join(name);
            fs::create_dir(&path).unwrap();
            path
        };
        for name in [
            "a.command",
            "a.sh",
            "a.py",
            "a.jar",
            "a.pkg",
            "a.webloc",
            "a.terminal",
            "a.TERMINAL",
        ] {
            assert!(runs(&file(name, b"x", 0o644)), "{name}");
        }
        assert!(runs(&file("tool", &fs::read("/bin/ls").unwrap(), 0o755)));
        assert!(runs(&folder("Tiles.app")));
        assert!(runs(&folder("Tiles.workflow")));
        assert!(runs(&dir.path().join("gone")));

        // Every file on an exFAT disk has the executable bit, films included.
        for (name, mode) in [
            ("a.mp4", 0o755),
            ("a.txt", 0o755),
            ("a.pdf", 0o644),
            ("a.srt", 0o644),
            ("a.zip", 0o644),
        ] {
            assert!(!runs(&file(name, b"x", mode)), "{name}");
        }
        assert!(!runs(&folder("Season one")));
    }
}
