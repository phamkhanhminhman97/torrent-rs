// SPDX-FileCopyrightText: 2026 The superseedr Contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a torrent manager reports to the window on top of upstream's metrics,
//! and the few rules the desktop adds to a manager.

use std::path::{Component, Path};
use std::sync::Arc;

use crate::persistence::MultiFileInfo;
use crate::torrent_file::Info;
use crate::torrent_manager::piece_manager::PieceStatus;
use crate::torrent_manager::state::{Action, Effect, TorrentState, TorrentStatus};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    FetchingInfo,
    Checking,
    Active,
    /// Every piece the user chose is on disk.
    Complete,
}

/// Built by the manager once per tick. The bitfields keep their allocation
/// until they change, so cloning and comparing metrics stays cheap.
#[derive(Debug, Clone)]
pub(crate) struct Detail {
    pub stage: Stage,
    pub paused: bool,
    /// Writing or creating files failed and has not worked since.
    pub storage_fault: bool,
    pub checked_pieces: u32,
    pub piece_count: usize,
    pub piece_length: u64,
    pub have: Arc<[u8]>,
    pub arriving: Arc<[u8]>,
    /// Its skip flags date from when the torrent was opened. Use the
    /// priorities in the metrics instead.
    pub layout: Option<Arc<MultiFileInfo>>,
}

impl PartialEq for Detail {
    fn eq(&self, other: &Self) -> bool {
        let same_layout = match (&self.layout, &other.layout) {
            (Some(left), Some(right)) => Arc::ptr_eq(left, right),
            (None, None) => true,
            _ => false,
        };
        same_layout
            && self.stage == other.stage
            && self.paused == other.paused
            && self.storage_fault == other.storage_fault
            && self.checked_pieces == other.checked_pieces
            && self.piece_count == other.piece_count
            && self.piece_length == other.piece_length
            && self.have == other.have
            && self.arriving == other.arriving
    }
}

impl Eq for Detail {}

impl Detail {
    pub fn capture(
        state: &TorrentState,
        layout: Option<Arc<MultiFileInfo>>,
        previous: Option<&Detail>,
    ) -> Self {
        let pieces = &state.piece_manager.bitfield;
        let landing = |index: usize| {
            let index = index as u32;
            state.verifying_pieces.contains(&index) || state.writing_pieces.contains(&index)
        };
        let done = |index: usize| pieces[index] == PieceStatus::Done && !landing(index);
        let have = pack(pieces.len(), (0..pieces.len()).filter(|index| done(*index)));
        // A piece being verified or written has left the request queue but is
        // not on disk yet, so it still counts as arriving.
        let arriving = pack(
            pieces.len(),
            state
                .piece_manager
                .pending_queue
                .keys()
                .chain(&state.verifying_pieces)
                .chain(&state.writing_pieces)
                .map(|index| *index as usize)
                .filter(|index| *index < pieces.len() && !done(*index)),
        );
        Self {
            stage: match state.torrent_status {
                TorrentStatus::AwaitingMetadata => Stage::FetchingInfo,
                TorrentStatus::Validating => Stage::Checking,
                TorrentStatus::Standard | TorrentStatus::Endgame => Stage::Active,
                TorrentStatus::Done => Stage::Complete,
            },
            paused: state.is_paused,
            storage_fault: state.storage_fault,
            checked_pieces: state.validation_pieces_found,
            piece_count: pieces.len(),
            piece_length: state
                .torrent
                .as_ref()
                .map_or(0, |torrent| torrent.info.piece_length.max(0) as u64),
            have: keep(previous.map(|previous| &previous.have), have),
            arriving: keep(previous.map(|previous| &previous.arriving), arriving),
            layout,
        }
    }
}

fn keep(previous: Option<&Arc<[u8]>>, next: Vec<u8>) -> Arc<[u8]> {
    match previous {
        Some(previous) if **previous == *next => previous.clone(),
        _ => next.into(),
    }
}

/// One bit per piece, most significant bit first, like the wire format.
pub(crate) fn pack(count: usize, set: impl IntoIterator<Item = usize>) -> Vec<u8> {
    let mut bits = vec![0; count.div_ceil(8)];
    for index in set {
        bits[index / 8] |= 0x80 >> (index % 8);
    }
    bits
}

pub(crate) fn has(bits: &[u8], index: usize) -> bool {
    bits.get(index / 8)
        .is_some_and(|byte| byte & (0x80 >> (index % 8)) != 0)
}

/// Upstream leaves a finished torrent finished when a skipped file is chosen
/// again. This puts it back to work and looks for people straight away.
pub(crate) fn wake_for_chosen_files(state: &mut TorrentState) -> Vec<Effect> {
    if state.torrent_status != TorrentStatus::Done || state.piece_manager.need_queue.is_empty() {
        return Vec::new();
    }
    state.torrent_status = TorrentStatus::Standard;
    if state.is_paused {
        return Vec::new();
    }
    let mut effects = Vec::new();
    for (url, tracker) in state.trackers.iter_mut() {
        tracker.next_announce_time = state.now + std::time::Duration::from_secs(60);
        effects.push(Effect::AnnounceToTracker { url: url.clone() });
    }
    for peer_id in state.peers.keys().cloned().collect::<Vec<_>>() {
        effects.extend(state.update(Action::AssignWork { peer_id }));
    }
    effects
}

/// Why this torrent must not be opened, if there is a reason. Its names come
/// from a stranger, and upstream joins them to the download folder as they are.
pub(crate) fn refusal(info: &Info) -> Option<&'static str> {
    let stays_inside = |name: &str| {
        !name.contains('\0')
            && Path::new(name)
                .components()
                .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
    };
    let parts = info.files.iter().flat_map(|file| &file.path);
    if !std::iter::once(&info.name)
        .chain(parts)
        .all(|name| stays_inside(name))
    {
        return Some("This torrent tries to write outside its folder, so it was not opened.");
    }
    if info.piece_length <= 0 || info.length < 0 || info.files.iter().any(|file| file.length < 0) {
        return Some("This is not a valid torrent.");
    }
    #[cfg(all(feature = "dht", feature = "pex"))]
    if info.private == Some(1) {
        return Some("This torrent is private. Only public torrents can be downloaded.");
    }
    None
}
