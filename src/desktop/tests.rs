// SPDX-FileCopyrightText: 2026 The superseedr Contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Everything that can be checked without a running engine. The engine itself
//! is covered by `tests/desktop.rs`, one process per engine.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use data_encoding::BASE64;
use serde_json::{json, Value};

use super::detail::{has, pack, refusal, Detail, Stage};
use super::intake::{
    check_folder, check_subfolder, parse_hardware_names, read_magnet, read_torrent,
    torrent_file_from_magnet,
};
use super::*;
use crate::app::{
    FilePriority, PeerInfo, TorrentControlState, TorrentDisplayState, TorrentMetrics,
};
use crate::config::{TorrentMetadataEntry, TorrentMetadataFileEntry};
use crate::persistence::{FileInfo, MultiFileInfo};
use crate::torrent_file::{Info, InfoFile, Torrent as TorrentFile};

const HASH: [u8; 20] = [0xab; 20];

fn command(value: Value) -> Command {
    serde_json::from_value(value).unwrap()
}

#[test]
fn commands_arrive_the_way_the_window_sends_them() {
    let hash = || "ab".to_string();
    let cases = [
        (
            json!({ "type": "previewFile", "path": "/a/b.torrent" }),
            Command::PreviewFile {
                path: "/a/b.torrent".into(),
            },
        ),
        (
            json!({ "type": "previewMagnet", "link": "magnet:?x" }),
            Command::PreviewMagnet {
                link: "magnet:?x".into(),
            },
        ),
        (json!({ "type": "cancelPreview" }), Command::CancelPreview),
        (
            json!({ "type": "add", "source": { "file": "/a/b.torrent" }, "folder": "/d" }),
            Command::Add {
                source: Source::File("/a/b.torrent".into()),
                folder: "/d".into(),
                subfolder: None,
                skip: Vec::new(),
            },
        ),
        (
            json!({
                "type": "add", "source": { "magnet": "magnet:?x" }, "folder": "/d",
                "subfolder": "Sample", "skip": [0, 2],
            }),
            Command::Add {
                source: Source::Magnet("magnet:?x".into()),
                folder: "/d".into(),
                subfolder: Some("Sample".into()),
                skip: vec![0, 2],
            },
        ),
        (
            json!({ "type": "pause", "hash": "ab" }),
            Command::Pause { hash: hash() },
        ),
        (
            json!({ "type": "resume", "hash": "ab" }),
            Command::Resume { hash: hash() },
        ),
        (
            json!({ "type": "remove", "hash": "ab", "deleteFiles": true }),
            Command::Remove {
                hash: hash(),
                delete_files: true,
            },
        ),
        (
            json!({ "type": "setPriority", "hash": "ab", "files": [1, 2], "priority": "high" }),
            Command::SetPriority {
                hash: hash(),
                files: vec![1, 2],
                priority: Priority::High,
            },
        ),
        (
            json!({ "type": "updateSettings", "patch": { "uploadLimit": 0, "interface": "" } }),
            Command::UpdateSettings {
                patch: SettingsPatch {
                    upload_limit: Some(0),
                    interface: Some(String::new()),
                    ..Default::default()
                },
            },
        ),
        (
            json!({ "type": "focus", "hash": null }),
            Command::Focus { hash: None },
        ),
        (
            json!({ "type": "focus", "hash": "ab" }),
            Command::Focus { hash: Some(hash()) },
        ),
        (json!({ "type": "listInterfaces" }), Command::ListInterfaces),
        (json!({ "type": "dismissError" }), Command::DismissError),
    ];
    for (sent, expected) in cases {
        assert_eq!(command(sent), expected);
    }
}

#[test]
fn replies_and_views_leave_in_camel_case() {
    let reply = |reply: Reply| serde_json::to_value(reply).unwrap();
    assert_eq!(reply(Reply::Done), json!({ "type": "done" }));
    assert_eq!(
        reply(Reply::Added {
            hash: "ab".into(),
            duplicate: true
        }),
        json!({ "type": "added", "value": { "hash": "ab", "duplicate": true } })
    );
    let view = serde_json::to_value(View {
        restoring: Some((1, 4)),
        ..Default::default()
    })
    .unwrap();
    assert_eq!(view["restoring"], json!([1, 4]));
    assert_eq!(view["downloadSpeed"], 0);
    assert_eq!(
        serde_json::to_value(Phase::FetchingInfo).unwrap(),
        "fetchingInfo"
    );
}

#[test]
fn bits_are_packed_from_the_left() {
    assert_eq!(pack(10, [0, 7, 9]), [0b1000_0001, 0b0100_0000]);
    assert_eq!(pack(0, []), Vec::<u8>::new());
    let bits = pack(10, [0, 7, 9]);
    let set: Vec<_> = (0..20).filter(|index| has(&bits, *index)).collect();
    assert_eq!(set, [0, 7, 9]);
}

fn detail(stage: Stage) -> Detail {
    Detail {
        stage,
        paused: false,
        storage_fault: false,
        checked_pieces: 0,
        piece_count: 10,
        piece_length: 100,
        have: pack(10, []).into(),
        arriving: pack(10, []).into(),
        layout: None,
    }
}

fn metrics(stage: Stage, control: TorrentControlState) -> TorrentMetrics {
    TorrentMetrics {
        torrent_name: "Sample".into(),
        torrent_control_state: control,
        download_path: Some("/downloads".into()),
        detail: Some(Arc::new(detail(stage))),
        ..Default::default()
    }
}

#[test]
fn every_phase_comes_from_real_state() {
    use TorrentControlState::{Deleting, Paused, Running};
    let cases = [
        (Stage::FetchingInfo, Running, true, Phase::FetchingInfo),
        (Stage::FetchingInfo, Paused, true, Phase::Paused),
        (Stage::Checking, Running, true, Phase::Checking),
        (Stage::Checking, Paused, true, Phase::Checking),
        (Stage::Active, Running, true, Phase::Downloading),
        (Stage::Active, Paused, true, Phase::Paused),
        (Stage::Active, Running, false, Phase::Missing),
        (Stage::Complete, Running, true, Phase::Seeding),
        (Stage::Complete, Paused, true, Phase::Done),
        (Stage::Complete, Paused, false, Phase::Missing),
        (Stage::Complete, Deleting, true, Phase::Removing),
        (Stage::FetchingInfo, Deleting, true, Phase::Removing),
    ];
    for (stage, control, data_available, expected) in cases {
        let metrics = TorrentMetrics {
            data_available,
            ..metrics(stage, control)
        };
        assert_eq!(view::phase(&metrics), expected, "{stage:?}");
    }
    // Before a manager's first report.
    let quiet = |source: &str| TorrentMetrics {
        torrent_or_magnet: source.into(),
        ..Default::default()
    };
    assert_eq!(view::phase(&quiet("magnet:?x")), Phase::FetchingInfo);
    assert_eq!(view::phase(&quiet("/data/ab.torrent")), Phase::Checking);
}

/// Three files of 250, 250 and 450 bytes in pieces of 100, with padding of 50
/// after the second one.
fn layout(root: &str) -> MultiFileInfo {
    let files = [
        ("a.bin", 250, false),
        ("b/c.bin", 250, false),
        (".pad/50", 50, true),
        ("d.bin", 450, false),
    ];
    let mut offset = 0;
    let files = files
        .into_iter()
        .map(|(path, length, is_padding)| {
            let start = offset;
            offset += length;
            FileInfo {
                path: Path::new(root).join(path),
                length,
                global_start_offset: start,
                is_padding,
                is_skipped: false,
            }
        })
        .collect();
    MultiFileInfo {
        files,
        total_size: offset,
    }
}

#[test]
fn only_chosen_files_count() {
    let mut metrics = metrics(Stage::Active, TorrentControlState::Running);
    metrics.file_priorities = HashMap::from([(1, FilePriority::Skip)]);
    metrics.download_speed_bps = 8 * 50;
    metrics.container_name = Some("Sample".into());
    let known = detail(Stage::Active);
    // Pieces 0 and 2 are here. Piece 2 is half file 0, half file 1.
    metrics.detail = Some(Arc::new(Detail {
        have: pack(10, [0, 2]).into(),
        ..known
    }));
    let layout = layout("/downloads/Sample");
    let display = TorrentDisplayState {
        latest_state: metrics.clone(),
        ..Default::default()
    };
    let shown = view::torrent(&HASH, &display, Some(&layout));
    assert_eq!((shown.size, shown.downloaded), (700, 150));
    assert_eq!(shown.progress, 150.0 / 700.0);
    assert_eq!(shown.download_speed, 50, "bytes, not bits");
    assert_eq!(shown.eta, Some(11));
    assert_eq!(shown.file_count, 3, "padding is not a file");
    let sizes = layout.files.iter().filter(|file| !file.is_padding);
    let biggest = sizes.max_by_key(|file| file.length).unwrap();
    assert_eq!(
        shown.largest.as_deref(),
        biggest.path.file_name().unwrap().to_str()
    );
    assert_eq!(shown.location, Some("/downloads/Sample".into()));

    let root = Path::new("/downloads/Sample");
    let focus = view::focus(&HASH, &metrics, Some(&layout), Some(root));
    let files: Vec<_> = focus
        .files
        .iter()
        .map(|file| {
            (
                file.index,
                file.path.as_str(),
                file.offset,
                file.done,
                file.priority,
            )
        })
        .collect();
    assert_eq!(
        files,
        [
            (0, "a.bin", 0, Some(150), Priority::Normal),
            (1, "b/c.bin", 250, Some(50), Priority::Skip),
            (3, "d.bin", 550, Some(0), Priority::Normal),
        ]
    );
    // The skipped file has a neighbour's piece, so it does exist.
    assert_eq!(
        focus.files[1].location,
        Some("/downloads/Sample/b/c.bin".into())
    );

    metrics.detail = Some(Arc::new(Detail {
        checked_pieces: 4,
        ..detail(Stage::Checking)
    }));
    let focus = view::focus(&HASH, &metrics, Some(&layout), Some(root));
    assert!(
        focus.files.iter().all(|file| file.done.is_none()),
        "unknown during a check"
    );
    let display = TorrentDisplayState {
        latest_state: metrics,
        ..Default::default()
    };
    assert_eq!(view::torrent(&HASH, &display, Some(&layout)).progress, 0.4);
}

#[test]
fn locations_are_what_finder_would_show() {
    let locate = |files: &[&str]| {
        let mut layout = layout("/downloads");
        layout.files.truncate(files.len());
        for (file, path) in layout.files.iter_mut().zip(files) {
            file.path = Path::new("/downloads").join(path);
            file.is_padding = false;
        }
        let metrics = metrics(Stage::Active, TorrentControlState::Running);
        let display = TorrentDisplayState {
            latest_state: metrics,
            ..Default::default()
        };
        view::torrent(&HASH, &display, Some(&layout))
            .location
            .unwrap()
    };
    assert_eq!(locate(&["one.bin"]), PathBuf::from("/downloads/one.bin"));
    assert_eq!(
        locate(&["set/one.bin", "set/two.bin"]),
        PathBuf::from("/downloads/set")
    );
    assert_eq!(locate(&["one.bin", "two.bin"]), PathBuf::from("/downloads"));
}

fn peer(id: &[u8], bitfield: Vec<bool>) -> PeerInfo {
    PeerInfo {
        address: "tcp://[::ffff:192.0.2.1]:6881".into(),
        peer_id: id.to_vec(),
        bitfield,
        ..Default::default()
    }
}

#[test]
fn unavailable_means_wanted_and_offered_by_nobody() {
    let layout = layout("/downloads/Sample");
    let mut metrics = metrics(Stage::Active, TorrentControlState::Running);
    metrics.file_priorities = HashMap::from([(3, FilePriority::Skip)]);
    metrics.detail = Some(Arc::new(Detail {
        have: pack(10, [0]).into(),
        ..detail(Stage::Active)
    }));
    let show = |metrics: &TorrentMetrics| view::focus(&HASH, metrics, Some(&layout), None);
    assert_eq!(show(&metrics).unavailable, "", "nobody is connected");

    let offers = (0..10).map(|piece| piece == 1 || piece == 9).collect();
    metrics.peers = vec![
        peer(b"-TR4060-abcdefghijkl", offers),
        peer(b"", vec![true; 10]),
    ];
    let focus = show(&metrics);
    // Pieces 6 to 9 only hold the skipped file. The second peer never answered.
    assert_eq!(focus.unavailable, BASE64.encode(&pack(10, [2, 3, 4])));
    assert_eq!(focus.peers.len(), 1);
    assert_eq!(focus.peers[0].address, "192.0.2.1:6881");
    assert_eq!(focus.peers[0].client, "Transmission 4.0.6");
    assert_eq!(focus.peers[0].progress, 0.2);

    metrics.torrent_control_state = TorrentControlState::Paused;
    assert_eq!(show(&metrics).peers, []);
}

#[test]
fn client_versions_are_readable() {
    let cases = [
        ("Transmission 4060", "Transmission 4.0.6"),
        ("qBittorrent 5000", "qBittorrent 5.0"),
        ("Deluge 21A0", "Deluge 2.1.10"),
        ("Superseedr 1.0.18", "Superseedr 1.0.18"),
        ("Mainline 7.10.1", "Mainline 7.10.1"),
        ("Unknown (XX0001)", ""),
        ("Unknown", ""),
    ];
    for (parsed, shown) in cases {
        assert_eq!(view::client(parsed), shown);
    }
    assert_eq!(
        view::address("https://example.org/seed/"),
        "https://example.org/seed/"
    );
    assert_eq!(
        view::address("utp://[2001:db8::1]:51413"),
        "[2001:db8::1]:51413"
    );
}

fn info(name: &str, files: &[&[&str]]) -> Info {
    Info {
        name: name.into(),
        piece_length: 16_384,
        pieces: vec![0; 20],
        files: files
            .iter()
            .map(|path| InfoFile {
                length: 10,
                md5sum: None,
                path: path.iter().map(ToString::to_string).collect(),
                attr: None,
            })
            .collect(),
        ..Default::default()
    }
}

#[test]
fn torrents_that_leave_their_folder_are_refused() {
    assert_eq!(
        refusal(&info("Sample", &[&["a", "b.bin"], &["..c", "d..bin"]])),
        None
    );
    for name in ["..", "/etc/sample", "a/../../b", "bad\0name"] {
        assert!(refusal(&info(name, &[])).is_some(), "{name:?}");
        assert!(
            refusal(&info("Sample", &[&["a", name]])).is_some(),
            "{name:?}"
        );
    }
    let flat = Info {
        piece_length: 0,
        ..info("Sample", &[])
    };
    assert!(refusal(&flat).is_some(), "upstream would divide by it");
}

fn torrent_bytes(info: &Info) -> Vec<u8> {
    let torrent = TorrentFile {
        info: info.clone(),
        ..Default::default()
    };
    serde_bencode::to_bytes(&torrent).unwrap()
}

#[test]
fn a_file_can_be_previewed() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("sample.torrent");
    let mut sample = info("Sample", &[&["a", "b.bin"], &[".pad", "6"], &["c.bin"]]);
    sample.files[1].attr = Some("p".into());
    std::fs::write(&path, torrent_bytes(&sample)).unwrap();
    let file = read_torrent(path).unwrap();
    let preview = view::preview(&file.hash, &file.torrent, true, 0);
    assert_eq!(preview.hash, hex::encode(&file.hash));
    assert_eq!((preview.name.as_str(), preview.size), ("Sample", 20));
    assert!(preview.ready && preview.duplicate);
    let files: Vec<_> = preview
        .files
        .iter()
        .map(|f| (f.index, f.path.as_str()))
        .collect();
    assert_eq!(
        files,
        [(0, "a/b.bin"), (2, "c.bin")],
        "indexes skip the padding"
    );

    let error = |name: &str| read_torrent(folder.path().join(name)).err().unwrap();
    assert!(error("absent.torrent").ends_with("does not exist."));
}

#[test]
fn magnets_are_recognized_in_any_case() {
    let hash = "ab".repeat(20);
    let magnet = read_magnet(&format!("  MAGNET:?xt=urn:btih:{hash}&dn=Sample ")).unwrap();
    assert_eq!(magnet.hash, HASH);
    assert!(magnet.link.starts_with("magnet:?xt="));
    for broken in [
        "",
        "magnet:",
        "magnet:?dn=Sample",
        "https://example.org",
        "é",
    ] {
        assert!(read_magnet(broken).is_err(), "{broken:?}");
    }
}

#[test]
fn a_magnet_becomes_a_torrent_file() {
    use sha1::Digest;
    let info = serde_bencode::to_bytes(&info("Sample", &[&["a.bin"]])).unwrap();
    let hash = sha1::Sha1::digest(&info).to_vec();
    let link = format!(
        "magnet:?xt=urn:btih:{}&tr=http%3A%2F%2Fone.example%2Fa&tr=udp%3A%2F%2Ftwo.example%3A80",
        hex::encode(&hash)
    );
    let bytes = torrent_file_from_magnet(&link, &info, &hash).unwrap();
    let torrent = crate::torrent_file::parser::from_bytes(&bytes).unwrap();
    assert_eq!(torrent.info.name, "Sample");
    assert_eq!(torrent.announce.as_deref(), Some("http://one.example/a"));
    assert_eq!(
        torrent.announce_list,
        Some(vec![
            vec!["http://one.example/a".into()],
            vec!["udp://two.example:80".into()]
        ])
    );
    assert_eq!(
        torrent_file_from_magnet(&link, &info, &HASH),
        None,
        "another torrent"
    );
}

#[test]
fn folders_are_checked_by_writing_to_them() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path();
    check_folder(path).unwrap();
    assert_eq!(
        std::fs::read_dir(path).unwrap().count(),
        0,
        "the test file is gone"
    );
    assert!(check_folder(Path::new("relative")).is_err());
    let file = path.join("file");
    std::fs::write(&file, "").unwrap();
    assert!(check_folder(&file)
        .unwrap_err()
        .ends_with("is not a folder."));
    for name in ["", "Sample", "Sample [1]", ".hidden"] {
        check_subfolder(name).unwrap();
    }
    for name in ["..", ".", "a/b", "/a", "a/", "a\0"] {
        assert!(check_subfolder(name).is_err(), "{name:?}");
    }
}

#[test]
fn a_saved_file_list_stands_in_for_a_manager() {
    let file = |relative_path: &str, length| TorrentMetadataFileEntry {
        relative_path: relative_path.into(),
        length,
    };
    let entry = TorrentMetadataEntry {
        files: vec![file("a.bin", 30), file(".pad/2", 2), file("b/c.bin", 5)],
        ..Default::default()
    };
    let layout = view::saved_layout(&entry, Path::new("/d")).unwrap();
    assert_eq!(layout.total_size, 37);
    assert_eq!(layout.files[2].path, Path::new("/d/b/c.bin"));
    assert_eq!(layout.files[2].global_start_offset, 32);
    assert!(layout.files[1].is_padding);
    assert!(view::saved_layout(&TorrentMetadataEntry::default(), Path::new("/d")).is_none());
}

#[test]
fn interfaces_get_their_names_from_the_system() {
    let listing = "\nHardware Port: Wi-Fi\nDevice: en0\nEthernet Address: 02:00:00:00:00:01\n\n\
                   Hardware Port: Thunderbolt Bridge\nDevice: bridge0\n";
    assert_eq!(
        parse_hardware_names(listing),
        [
            ("en0".into(), "Wi-Fi".into()),
            ("bridge0".into(), "Thunderbolt Bridge".into())
        ]
    );
}

#[test]
fn a_first_launch_picks_its_own_port_and_no_folder() {
    let settings = first_settings();
    assert!((20_000..45_000).contains(&settings.client_port));
    assert_eq!(settings.default_download_folder, None, "the shell decides");
}
