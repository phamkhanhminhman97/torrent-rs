// SPDX-FileCopyrightText: 2026 The superseedr Contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a desktop window can ask of the engine, and what it is shown.
//! Everything here is plain data. JSON is camelCase.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Command {
    /// Reads a .torrent file without adding it. Replies `Preview`.
    PreviewFile {
        path: PathBuf,
    },
    /// Starts fetching a magnet's file list without writing payload. Replies
    /// `Preview` at once. The list arrives later in `View::preview`.
    PreviewMagnet {
        link: String,
    },
    /// Drops the preview. A magnet that was never added leaves nothing behind.
    CancelPreview,
    Add {
        source: Source,
        folder: PathBuf,
        /// Subfolder created for the payload. None puts files right in `folder`.
        #[serde(default)]
        subfolder: Option<String>,
        /// File indexes that must not be downloaded.
        #[serde(default)]
        skip: Vec<usize>,
    },
    Pause {
        hash: String,
    },
    Resume {
        hash: String,
    },
    Remove {
        hash: String,
        delete_files: bool,
    },
    SetPriority {
        hash: String,
        files: Vec<usize>,
        priority: Priority,
    },
    UpdateSettings {
        patch: SettingsPatch,
    },
    /// Chooses the one torrent whose pieces, files and peers appear in `View::focus`.
    Focus {
        hash: Option<String>,
    },
    /// Replies `Interfaces`.
    ListInterfaces,
    /// Hides the current engine error.
    DismissError,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    File(PathBuf),
    Magnet(String),
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Priority {
    Skip,
    Normal,
    High,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum Reply {
    Done,
    Added { hash: String, duplicate: bool },
    Preview(Preview),
    Interfaces(Vec<Interface>),
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Interface {
    /// Exact name the operating system uses, for example "utun4".
    pub id: String,
    pub name: String,
    pub addresses: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub hash: String,
    pub name: String,
    /// False while a magnet's file list has not arrived yet.
    pub ready: bool,
    /// Already in the list before this preview started.
    pub duplicate: bool,
    pub size: u64,
    /// People connected while the file list is being fetched.
    pub peers: usize,
    pub files: Vec<PreviewFile>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PreviewFile {
    pub index: usize,
    /// Path inside the torrent, joined with "/".
    pub path: String,
    pub size: u64,
}

/// Absent fields stay as they are. Rates are bytes per second, 0 means unlimited.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct SettingsPatch {
    pub download_folder: Option<PathBuf>,
    pub download_limit: Option<u64>,
    pub upload_limit: Option<u64>,
    pub port: Option<u16>,
    /// Some("") goes back to any network.
    pub interface: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub download_folder: Option<PathBuf>,
    pub download_limit: u64,
    pub upload_limit: u64,
    pub port: u16,
    pub interface: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct View {
    /// (loaded, total) while saved torrents are being restored at launch.
    pub restoring: Option<(usize, usize)>,
    pub download_speed: u64,
    pub upload_speed: u64,
    pub network: Network,
    pub settings: Settings,
    pub error: Option<String>,
    /// Oldest first. Never contains a magnet that is only being previewed.
    pub torrents: Vec<Torrent>,
    pub focus: Option<Focus>,
    pub preview: Option<Preview>,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Network {
    /// Why nothing can connect at all, for example a missing VPN interface.
    pub blocked: Option<String>,
    /// Someone outside has reached this Mac on the listening port.
    pub reachable: bool,
    pub port: u16,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    /// Waiting for a magnet's file list.
    FetchingInfo,
    /// Reading files already on disk.
    Checking,
    Downloading,
    /// Complete and running, so others can take pieces.
    Seeding,
    Paused,
    /// Complete and paused.
    Done,
    /// Files that should be on disk are gone.
    Missing,
    Removing,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Torrent {
    pub hash: String,
    pub name: String,
    pub phase: Phase,
    /// 0 to 1, of the files the user chose. While checking, how much was read.
    pub progress: f64,
    /// Bytes of the chosen files.
    pub size: u64,
    pub downloaded: u64,
    /// Bytes sent to others since this torrent was loaded.
    pub uploaded: u64,
    pub download_speed: u64,
    pub upload_speed: u64,
    /// Seconds. None when it cannot be estimated.
    pub eta: Option<u64>,
    pub peers: usize,
    pub file_count: usize,
    /// Name of its largest file, which tells what kind of thing it is.
    pub largest: Option<String>,
    /// Unix seconds.
    pub added_at: Option<u64>,
    /// The file or folder to show in Finder, when known.
    pub location: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Focus {
    pub hash: String,
    pub piece_count: usize,
    pub piece_length: u64,
    /// Base64 bitfields, most significant bit first, one bit per piece.
    pub have: String,
    /// Requested from someone right now.
    pub arriving: String,
    /// Still needed, and nobody connected has it. Empty when nobody is connected.
    pub unavailable: String,
    pub files: Vec<File>,
    pub peers: Vec<Peer>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct File {
    pub index: usize,
    pub path: String,
    pub size: u64,
    /// Byte offset inside the whole torrent, to find its pieces.
    pub offset: u64,
    /// None while unknown, for example during a check.
    pub done: Option<u64>,
    pub priority: Priority,
    /// Absolute path on disk, when known.
    pub location: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Peer {
    pub address: String,
    /// Client name read from the peer id, for example "Transmission 4.0". Empty when unknown.
    pub client: String,
    /// 0 to 1, how much of the torrent they have.
    pub progress: f64,
    pub download_speed: u64,
    pub upload_speed: u64,
    pub downloaded: u64,
    pub uploaded: u64,
}
