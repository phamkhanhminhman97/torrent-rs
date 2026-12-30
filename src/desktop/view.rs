// SPDX-FileCopyrightText: 2026 The superseedr Contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Turns engine state into what the window shows. No I/O and no engine access.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use data_encoding::BASE64;

use super::detail::{has, pack, Detail, Stage};
use super::{File, Focus, Peer, Phase, Preview, PreviewFile, Priority, Torrent};
use crate::app::{
    FilePriority, PeerInfo, TorrentControlState, TorrentDisplayState, TorrentMetrics,
};
use crate::config::{TorrentMetadataEntry, TorrentSettings};
use crate::persistence::{FileInfo, MultiFileInfo};

type Priorities = HashMap<usize, FilePriority>;

/// Beyond this an estimate says nothing useful.
const LONGEST_ETA: u64 = 100 * 24 * 60 * 60;

pub(crate) fn phase(metrics: &TorrentMetrics) -> Phase {
    let paused = metrics.torrent_control_state == TorrentControlState::Paused;
    // A manager that has not reported yet is about to do its first step.
    let stage = match &metrics.detail {
        Some(detail) => detail.stage,
        None if metrics.torrent_or_magnet.starts_with("magnet:") => Stage::FetchingInfo,
        None => Stage::Checking,
    };
    match stage {
        _ if metrics.torrent_control_state == TorrentControlState::Deleting => Phase::Removing,
        Stage::FetchingInfo if paused => Phase::Paused,
        Stage::FetchingInfo => Phase::FetchingInfo,
        Stage::Checking => Phase::Checking,
        _ if !metrics.data_available => Phase::Missing,
        Stage::Complete if paused => Phase::Done,
        Stage::Complete => Phase::Seeding,
        Stage::Active if paused => Phase::Paused,
        Stage::Active => Phase::Downloading,
    }
}

pub(crate) fn torrent(
    hash: &[u8],
    display: &TorrentDisplayState,
    layout: Option<&MultiFileInfo>,
) -> Torrent {
    let metrics = &display.latest_state;
    let phase = phase(metrics);
    let (size, downloaded) = match layout {
        Some(layout) => chosen_bytes(layout, &metrics.file_priorities, metrics.detail.as_deref()),
        None => (metrics.total_size, 0),
    };
    let moving = matches!(phase, Phase::Downloading | Phase::Seeding);
    let speed = |bits: u64| if moving { bits / 8 } else { 0 };
    let download_speed = speed(metrics.download_speed_bps);
    Torrent {
        hash: hex::encode(hash),
        name: metrics.torrent_name.clone(),
        phase,
        progress: progress(metrics.detail.as_deref(), size, downloaded),
        size,
        downloaded,
        uploaded: metrics.session_total_uploaded,
        download_speed,
        upload_speed: speed(metrics.upload_speed_bps),
        eta: (phase == Phase::Downloading)
            .then(|| (size - downloaded).div_ceil(download_speed.max(1)))
            .filter(|eta| download_speed > 0 && *eta <= LONGEST_ETA),
        peers: connected(metrics).count(),
        file_count: layout.map_or(metrics.file_count.unwrap_or(0), |layout| {
            real_files(layout).count()
        }),
        largest: layout.and_then(largest),
        added_at: display.added_at_unix_secs,
        location: location(metrics, layout),
    }
}

/// A saved torrent that is still waiting for its turn at launch.
pub(crate) fn waiting(
    hash: &[u8],
    saved: &TorrentSettings,
    layout: Option<&MultiFileInfo>,
) -> Torrent {
    let metrics = TorrentMetrics {
        torrent_control_state: saved.torrent_control_state.clone(),
        torrent_or_magnet: saved.torrent_or_magnet.clone(),
        torrent_name: saved.name.clone(),
        download_path: saved.download_path.clone(),
        container_name: saved.container_name.clone(),
        file_priorities: saved.file_priorities.clone(),
        ..Default::default()
    };
    let display = TorrentDisplayState {
        latest_state: metrics,
        added_at_unix_secs: saved.added_at_unix_secs,
        ..Default::default()
    };
    torrent(hash, &display, layout)
}

fn progress(detail: Option<&Detail>, size: u64, downloaded: u64) -> f64 {
    match detail {
        Some(detail) if detail.stage == Stage::Checking && detail.piece_count > 0 => {
            (f64::from(detail.checked_pieces) / detail.piece_count as f64).min(1.0)
        }
        Some(detail) if detail.stage == Stage::Complete => 1.0,
        _ if size > 0 => downloaded as f64 / size as f64,
        _ => 0.0,
    }
}

/// Peers who answered. Pausing hangs up at once, before the manager says so.
fn connected(metrics: &TorrentMetrics) -> impl Iterator<Item = &PeerInfo> {
    let running = metrics.torrent_control_state == TorrentControlState::Running;
    // The id arrives with the handshake. Before that it is only an attempt.
    let answered = move |peer: &&PeerInfo| running && !peer.peer_id.is_empty();
    metrics.peers.iter().filter(answered)
}

fn real_files(layout: &MultiFileInfo) -> impl Iterator<Item = (usize, &FileInfo)> {
    layout
        .files
        .iter()
        .enumerate()
        .filter(|(_, file)| !file.is_padding)
}

fn chosen(priorities: &Priorities, index: usize) -> bool {
    priorities.get(&index) != Some(&FilePriority::Skip)
}

fn largest(layout: &MultiFileInfo) -> Option<String> {
    let (_, file) = real_files(layout).max_by_key(|(_, file)| file.length)?;
    Some(file.path.file_name()?.to_string_lossy().into_owned())
}

/// Size of the chosen files, and how much of them is on disk.
fn chosen_bytes(
    layout: &MultiFileInfo,
    priorities: &Priorities,
    detail: Option<&Detail>,
) -> (u64, u64) {
    real_files(layout)
        .filter(|(index, _)| chosen(priorities, *index))
        .fold((0, 0), |(size, done), (_, file)| {
            let on_disk = detail.map_or(0, |detail| bytes_on_disk(file, detail));
            (size + file.length, done + on_disk)
        })
}

/// The pieces a file touches. Empty files touch none.
fn pieces_of(file: &FileInfo, piece_length: u64) -> std::ops::Range<usize> {
    if file.length == 0 || piece_length == 0 {
        return 0..0;
    }
    let end = file.global_start_offset + file.length;
    (file.global_start_offset / piece_length) as usize..end.div_ceil(piece_length) as usize
}

fn bytes_on_disk(file: &FileInfo, detail: &Detail) -> u64 {
    let end = file.global_start_offset + file.length;
    pieces_of(file, detail.piece_length)
        .filter(|piece| has(&detail.have, *piece))
        .map(|piece| {
            let start = piece as u64 * detail.piece_length;
            end.min(start + detail.piece_length) - file.global_start_offset.max(start)
        })
        .sum()
}

/// Where the payload starts, before the paths inside the torrent.
pub(crate) fn root(folder: &Path, container: Option<&str>) -> PathBuf {
    match container {
        Some(name) if !name.is_empty() => folder.join(name),
        _ => folder.to_path_buf(),
    }
}

/// The one item that holds the whole payload. Loose files share only their folder.
fn location(metrics: &TorrentMetrics, layout: Option<&MultiFileInfo>) -> Option<PathBuf> {
    let folder = metrics.download_path.as_ref()?;
    let layout = layout?;
    let mut tops = real_files(layout).map(|(_, file)| {
        let first = file.path.strip_prefix(folder).ok()?.components().next()?;
        Some(folder.join(first))
    });
    let top = tops.next()??;
    if tops.all(|other| other.as_ref() == Some(&top)) {
        Some(top)
    } else {
        Some(folder.clone())
    }
}

/// Rebuilds the layout from the saved file list, for torrents whose manager is
/// not running or has not opened its files yet.
pub(crate) fn saved_layout(entry: &TorrentMetadataEntry, root: &Path) -> Option<MultiFileInfo> {
    let mut offset = 0;
    let files: Vec<_> = entry
        .files
        .iter()
        .map(|file| {
            let start = offset;
            offset += file.length;
            FileInfo {
                path: root.join(&file.relative_path),
                length: file.length,
                global_start_offset: start,
                is_padding: file.relative_path.starts_with(".pad/"),
                is_skipped: false,
            }
        })
        .collect();
    (!files.is_empty()).then_some(MultiFileInfo {
        files,
        total_size: offset,
    })
}

pub(crate) fn focus(
    hash: &[u8],
    metrics: &TorrentMetrics,
    layout: Option<&MultiFileInfo>,
    root: Option<&Path>,
) -> Focus {
    let detail = metrics.detail.as_deref();
    let peers: Vec<_> = connected(metrics).collect();
    let (have, arriving) = detail.map_or((&[][..], &[][..]), |detail| {
        (&*detail.have, &*detail.arriving)
    });
    Focus {
        hash: hex::encode(hash),
        piece_count: detail.map_or(0, |detail| detail.piece_count),
        piece_length: detail.map_or(0, |detail| detail.piece_length),
        have: BASE64.encode(have),
        arriving: BASE64.encode(arriving),
        unavailable: match (detail, layout) {
            (Some(detail), Some(layout)) => BASE64.encode(&unavailable(
                detail,
                layout,
                &metrics.file_priorities,
                &peers,
            )),
            _ => String::new(),
        },
        files: layout
            .map(|layout| files(metrics, layout, root))
            .unwrap_or_default(),
        peers: people(&peers),
    }
}

/// Empty when nobody has told us yet which pieces they have.
fn unavailable(
    detail: &Detail,
    layout: &MultiFileInfo,
    priorities: &Priorities,
    peers: &[&PeerInfo],
) -> Vec<u8> {
    let offers: Vec<_> = peers
        .iter()
        .map(|peer| &peer.bitfield)
        .filter(|bitfield| !bitfield.is_empty())
        .collect();
    if offers.is_empty() || detail.stage != Stage::Active {
        return Vec::new();
    }
    let wanted = real_files(layout)
        .filter(|(index, _)| chosen(priorities, *index))
        .flat_map(|(_, file)| pieces_of(file, detail.piece_length))
        .filter(|piece| *piece < detail.piece_count && !has(&detail.have, *piece))
        .filter(|piece| !offers.iter().any(|offer| offer.get(*piece) == Some(&true)));
    pack(detail.piece_count, wanted)
}

fn files(metrics: &TorrentMetrics, layout: &MultiFileInfo, root: Option<&Path>) -> Vec<File> {
    let detail = metrics.detail.as_deref();
    let known = detail.filter(|detail| matches!(detail.stage, Stage::Active | Stage::Complete));
    real_files(layout)
        .map(|(index, file)| {
            let done = known.map(|detail| bytes_on_disk(file, detail));
            let priority = match metrics.file_priorities.get(&index) {
                Some(FilePriority::Skip) => Priority::Skip,
                Some(FilePriority::High) => Priority::High,
                _ => Priority::Normal,
            };
            // A skipped file exists only when it shares a piece with a chosen one.
            let on_disk = priority != Priority::Skip || done > Some(0);
            File {
                index,
                path: inner_path(file, root),
                size: file.length,
                offset: file.global_start_offset,
                done,
                priority,
                location: (on_disk && root.is_some()).then(|| file.path.clone()),
            }
        })
        .collect()
}

fn inner_path(file: &FileInfo, root: Option<&Path>) -> String {
    root.and_then(|root| file.path.strip_prefix(root).ok())
        .unwrap_or(&file.path)
        .iter()
        .map(|part| part.to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// In a fixed order, because the engine's own order changes as people come and go.
fn people(peers: &[&PeerInfo]) -> Vec<Peer> {
    let mut shown: Vec<_> = peers.iter().map(|info| peer(info)).collect();
    shown.sort_by(|left, right| left.address.cmp(&right.address));
    shown
}

fn peer(peer: &PeerInfo) -> Peer {
    let held = peer.bitfield.iter().filter(|has_piece| **has_piece).count();
    Peer {
        address: address(&peer.address),
        client: client(&crate::peer_manager::parse_peer_client(&peer.peer_id)),
        progress: held as f64 / peer.bitfield.len().max(1) as f64,
        download_speed: peer.download_speed_bps / 8,
        upload_speed: peer.upload_speed_bps / 8,
        downloaded: peer.total_downloaded,
        uploaded: peer.total_uploaded,
    }
}

/// "tcp://[::ffff:192.0.2.1]:6881" is "192.0.2.1:6881" to everyone else.
pub(crate) fn address(raw: &str) -> String {
    let bare = raw.split_once("://").map_or(raw, |(_, rest)| rest);
    match bare.parse() {
        Ok(address) => crate::networking::normalize_socket_addr(address).to_string(),
        // Web seeds are addresses of another kind.
        Err(_) => raw.to_string(),
    }
}

/// Upstream leaves the version as the four raw characters of the peer id, so
/// "Transmission 4060" becomes "Transmission 4.0.6".
pub(crate) fn client(parsed: &str) -> String {
    if parsed.starts_with("Unknown") {
        return String::new();
    }
    let Some((name, version)) = parsed.rsplit_once(' ') else {
        return parsed.to_string();
    };
    let digits: Option<Vec<u32>> = version.chars().map(|digit| digit.to_digit(36)).collect();
    match digits {
        Some(digits) if digits.len() == 4 => {
            let used = digits.iter().rposition(|digit| *digit != 0).unwrap_or(0);
            // The last character is often a build letter, not a number.
            let shown = &digits[..used.clamp(1, 2) + 1];
            let version: Vec<_> = shown.iter().map(ToString::to_string).collect();
            format!("{name} {}", version.join("."))
        }
        _ => parsed.to_string(),
    }
}

pub(crate) fn preview(
    hash: &[u8],
    torrent: &crate::torrent_file::Torrent,
    duplicate: bool,
    peers: usize,
) -> Preview {
    let padding = |index: usize| {
        torrent
            .info
            .files
            .get(index)
            .and_then(|file| file.attr.as_deref())
            .is_some_and(|attributes| attributes.contains('p'))
    };
    let files: Vec<_> = torrent
        .file_list()
        .into_iter()
        .enumerate()
        .filter(|(index, _)| !padding(*index))
        .map(|(index, (path, size))| PreviewFile {
            index,
            path: path.join("/"),
            size,
        })
        .collect();
    Preview {
        hash: hex::encode(hash),
        name: torrent.info.name.clone(),
        ready: true,
        duplicate,
        size: files.iter().map(|file| file.size).sum(),
        peers,
        files,
    }
}

/// A magnet that is still being fetched, or one that is already in the list.
pub(crate) fn magnet_preview(
    hash: &[u8],
    metrics: &TorrentMetrics,
    layout: Option<&MultiFileInfo>,
    root: Option<&Path>,
    duplicate: bool,
) -> Preview {
    let files: Vec<_> = layout
        .into_iter()
        .flat_map(real_files)
        .map(|(index, file)| PreviewFile {
            index,
            path: inner_path(file, root),
            size: file.length,
        })
        .collect();
    Preview {
        hash: hex::encode(hash),
        name: metrics.torrent_name.clone(),
        ready: layout.is_some(),
        duplicate,
        size: files.iter().map(|file| file.size).sum(),
        peers: connected(metrics).count(),
        files,
    }
}
