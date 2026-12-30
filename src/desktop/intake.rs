// SPDX-FileCopyrightText: 2026 The superseedr Contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Checks requests before they reach the engine loop. Everything that touches a
//! disk the user picked happens here, so a slow drive cannot stall transfers.

use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use magnet_url::Magnet;
use tokio::sync::{mpsc, oneshot};

use super::detail::refusal;
use super::{Command, Interface, Priority, Reply, Request, SettingsPatch, Source};
use crate::networking::available_network_interfaces;
use crate::torrent_file::{parser::from_bytes, Torrent};
use crate::torrent_identity::{
    decode_info_hash, info_hash_from_torrent_bytes, parse_hybrid_hashes,
};

const LARGEST_TORRENT_FILE: u64 = 64 * 1024 * 1024;
const DISK_PATIENCE: Duration = Duration::from_secs(8);

/// A checked command. Hashes are decoded, paths exist, torrents are parsed.
pub(crate) enum Task {
    PreviewFile(Box<TorrentFile>),
    PreviewMagnet(MagnetLink),
    CancelPreview,
    Add {
        source: Payload,
        folder: PathBuf,
        /// Empty puts the files right in `folder`.
        subfolder: String,
        skip: Vec<usize>,
    },
    Pause(Vec<u8>),
    Resume(Vec<u8>),
    Remove(Vec<u8>, bool),
    SetPriority(Vec<u8>, Vec<usize>, Priority),
    UpdateSettings(SettingsPatch),
    Focus(Option<Vec<u8>>),
    DismissError,
}

pub(crate) struct TorrentFile {
    pub path: PathBuf,
    pub hash: Vec<u8>,
    pub torrent: Torrent,
}

pub(crate) struct MagnetLink {
    pub link: String,
    pub hash: Vec<u8>,
}

pub(crate) enum Payload {
    File(Box<TorrentFile>),
    Magnet(MagnetLink),
}

pub(crate) struct Job {
    pub task: Task,
    pub reply: oneshot::Sender<Result<Reply, String>>,
}

enum Checked {
    Task(Task),
    Answer(Reply),
}

/// Handles requests one at a time, so their order is kept.
pub(crate) async fn front_desk(mut requests: mpsc::Receiver<Request>, jobs: mpsc::Sender<Job>) {
    while let Some(Request { command, reply }) = requests.recv().await {
        // A disk that never answers leaves its thread behind, and only that.
        let checked = tokio::task::spawn_blocking(move || check(command));
        let checked = match tokio::time::timeout(DISK_PATIENCE, checked).await {
            Ok(Ok(checked)) => checked,
            Ok(Err(_)) => Err("Something went wrong while handling this.".into()),
            Err(_) => Err("The disk is not responding.".into()),
        };
        match checked {
            Ok(Checked::Task(task)) => {
                if jobs.send(Job { task, reply }).await.is_err() {
                    return;
                }
            }
            Ok(Checked::Answer(answer)) => {
                let _ = reply.send(Ok(answer));
            }
            Err(error) => {
                let _ = reply.send(Err(error));
            }
        }
    }
}

fn check(command: Command) -> Result<Checked, String> {
    Ok(Checked::Task(match command {
        Command::PreviewFile { path } => Task::PreviewFile(Box::new(read_torrent(path)?)),
        Command::PreviewMagnet { link } => Task::PreviewMagnet(read_magnet(&link)?),
        Command::CancelPreview => Task::CancelPreview,
        Command::Add {
            source,
            folder,
            subfolder,
            skip,
        } => {
            let source = match source {
                Source::File(path) => Payload::File(Box::new(read_torrent(path)?)),
                Source::Magnet(link) => Payload::Magnet(read_magnet(&link)?),
            };
            let subfolder = subfolder.unwrap_or_default();
            check_subfolder(&subfolder)?;
            check_folder(&folder)?;
            Task::Add {
                source,
                folder,
                subfolder,
                skip,
            }
        }
        Command::Pause { hash } => Task::Pause(read_hash(&hash)?),
        Command::Resume { hash } => Task::Resume(read_hash(&hash)?),
        Command::Remove { hash, delete_files } => Task::Remove(read_hash(&hash)?, delete_files),
        Command::SetPriority {
            hash,
            files,
            priority,
        } => Task::SetPriority(read_hash(&hash)?, files, priority),
        Command::UpdateSettings { patch } => {
            if let Some(folder) = &patch.download_folder {
                check_folder(folder)?;
            }
            if patch.port == Some(0) {
                return Err("Choose a port from 1 to 65535.".into());
            }
            Task::UpdateSettings(patch)
        }
        Command::Focus { hash } => Task::Focus(hash.as_deref().map(read_hash).transpose()?),
        Command::ListInterfaces => return Ok(Checked::Answer(Reply::Interfaces(interfaces()?))),
        Command::DismissError => Task::DismissError,
    }))
}

fn read_hash(hash: &str) -> Result<Vec<u8>, String> {
    decode_info_hash(hash).map_err(|_| "This is not a torrent hash.".into())
}

pub(crate) fn read_magnet(link: &str) -> Result<MagnetLink, String> {
    const BROKEN: &str = "This is not a valid magnet link.";
    let link = link.trim();
    // The engine only recognizes the lowercase scheme.
    let rest = link
        .get(..7)
        .filter(|scheme| scheme.eq_ignore_ascii_case("magnet:"))
        .map(|_| &link[7..])
        .ok_or(BROKEN)?;
    let link = format!("magnet:{rest}");
    Magnet::new(&link).map_err(|_| BROKEN)?;
    let (v1, v2) = parse_hybrid_hashes(&link);
    let hash = v1.or(v2).ok_or(BROKEN)?;
    Ok(MagnetLink { link, hash })
}

pub(crate) fn read_torrent(path: PathBuf) -> Result<TorrentFile, String> {
    let name = display(&path);
    let invalid = || format!("{name} is not a valid torrent file.");
    let size = std::fs::metadata(&path)
        .map_err(|error| explain("open", &path, &error))?
        .len();
    if size > LARGEST_TORRENT_FILE {
        return Err(invalid());
    }
    let bytes = std::fs::read(&path).map_err(|error| explain("open", &path, &error))?;
    let torrent = from_bytes(&bytes).map_err(|_| invalid())?;
    let hash = info_hash_from_torrent_bytes(&bytes).ok_or_else(invalid)?;
    match refusal(&torrent.info) {
        Some(reason) => Err(reason.into()),
        None => Ok(TorrentFile {
            path,
            hash,
            torrent,
        }),
    }
}

/// A single plain name. Empty is allowed and means no subfolder.
pub(crate) fn check_subfolder(name: &str) -> Result<(), String> {
    let mut parts = Path::new(name).components();
    let plain = match (parts.next(), parts.next()) {
        (None, _) => name.is_empty(),
        (Some(Component::Normal(only)), None) => only == name && !name.contains('\0'),
        _ => false,
    };
    if plain {
        Ok(())
    } else {
        Err(format!("\"{name}\" cannot be used as a folder name."))
    }
}

/// Writing a file is the only reliable test on macOS, where privacy settings
/// can block a folder whose permissions look fine.
pub(crate) fn check_folder(folder: &Path) -> Result<(), String> {
    if !folder.is_absolute() {
        return Err("Choose a folder first.".into());
    }
    let metadata = std::fs::metadata(folder).map_err(|error| explain("use", folder, &error))?;
    if !metadata.is_dir() {
        return Err(format!("{} is not a folder.", display(folder)));
    }
    tempfile::tempfile_in(folder)
        .map(|_| ())
        .map_err(|error| explain("save files in", folder, &error))
}

fn explain(action: &str, path: &Path, error: &std::io::Error) -> String {
    let name = display(path);
    match error.kind() {
        ErrorKind::NotFound => format!("{name} does not exist."),
        ErrorKind::PermissionDenied => {
            format!("Cannot {action} {name}. This app has no permission to do that.")
        }
        ErrorKind::ReadOnlyFilesystem => format!("Cannot {action} {name}. The disk is read-only."),
        ErrorKind::StorageFull => format!("Cannot {action} {name}. The disk is full."),
        _ => format!("Cannot {action} {name}: {error}."),
    }
}

fn display(path: &Path) -> String {
    format!("\"{}\"", path.display())
}

fn interfaces() -> Result<Vec<Interface>, String> {
    let names = hardware_names();
    Ok(available_network_interfaces()
        .map_err(|error| format!("Cannot list network connections: {error}."))?
        .into_iter()
        .filter(|interface| interface.is_selectable())
        .filter_map(|interface| {
            // macOS keeps several interfaces that only have a link-local
            // address. Nothing outside this Mac can be reached through them.
            let ipv4 = interface
                .ipv4_addresses
                .iter()
                .filter(|address| !address.is_link_local())
                .map(ToString::to_string);
            let ipv6 = interface
                .ipv6_addresses
                .iter()
                .filter(|address| !address.is_unicast_link_local())
                .map(ToString::to_string);
            let addresses: Vec<_> = ipv4.chain(ipv6).collect();
            let name = names
                .iter()
                .find(|(id, _)| *id == interface.identity)
                .map_or(interface.display_name, |(_, name)| name.clone());
            (!addresses.is_empty()).then_some(Interface {
                id: interface.identity,
                name,
                addresses,
            })
        })
        .collect())
}

/// Names such as "Wi-Fi" by interface, as System Settings shows them.
fn hardware_names() -> Vec<(String, String)> {
    if !cfg!(target_os = "macos") {
        return Vec::new();
    }
    std::process::Command::new("/usr/sbin/networksetup")
        .arg("-listallhardwareports")
        .output()
        .map(|output| parse_hardware_names(&String::from_utf8_lossy(&output.stdout)))
        .unwrap_or_default()
}

pub(crate) fn parse_hardware_names(listing: &str) -> Vec<(String, String)> {
    let mut name = "";
    let mut names = Vec::new();
    for line in listing.lines() {
        if let Some(port) = line.strip_prefix("Hardware Port: ") {
            name = port;
        } else if let Some(device) = line.strip_prefix("Device: ") {
            names.push((device.to_string(), name.to_string()));
        }
    }
    names
}

/// The magnet's metadata as a .torrent file, or None when that would not
/// describe the same torrent. Version 2 needs hashes a magnet does not carry.
pub(crate) fn torrent_file_from_magnet(link: &str, info: &[u8], hash: &[u8]) -> Option<Vec<u8>> {
    let trackers: Vec<String> = Magnet::new(link)
        .ok()?
        .trackers()
        .iter()
        .filter_map(|url| Some(urlencoding::decode(url).ok()?.into_owned()))
        .collect();
    let mut bytes = b"d".to_vec();
    let text = |bytes: &mut Vec<u8>, value: &str| {
        bytes.extend(format!("{}:{value}", value.len()).into_bytes());
    };
    if let Some(first) = trackers.first() {
        text(&mut bytes, "announce");
        text(&mut bytes, first);
        text(&mut bytes, "announce-list");
        bytes.push(b'l');
        for tracker in &trackers {
            bytes.push(b'l');
            text(&mut bytes, tracker);
            bytes.push(b'e');
        }
        bytes.push(b'e');
    }
    text(&mut bytes, "info");
    bytes.extend_from_slice(info);
    bytes.push(b'e');

    let torrent = from_bytes(&bytes).ok()?;
    let same = info_hash_from_torrent_bytes(&bytes).as_deref() == Some(hash);
    (same && torrent.info.meta_version != Some(2)).then_some(bytes)
}
