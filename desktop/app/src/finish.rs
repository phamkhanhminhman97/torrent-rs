// SPDX-FileCopyrightText: 2026 The superseedr Contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Notices when a torrent goes from unfinished to complete.

use std::collections::HashSet;

use superseedr::desktop::{Phase, Torrent, View};

pub struct Finishes {
    /// Unix seconds. Torrents added later than this are new to the user.
    since: u64,
    known: HashSet<String>,
    /// Seen unfinished, and not complete since.
    unfinished: HashSet<String>,
}

impl Finishes {
    pub fn new(since: u64) -> Self {
        Self {
            since,
            known: HashSet::new(),
            unfinished: HashSet::new(),
        }
    }

    /// The torrents that became complete since the last view.
    ///
    /// A check says nothing by itself: every launch checks complete torrents again, and one of them
    /// turning from Checking to Seeding is no news. A torrent added since launch always is, also when
    /// it was complete before the first view that shows it.
    pub fn next<'a>(&mut self, view: &'a View) -> Vec<&'a Torrent> {
        let here: HashSet<_> = view.torrents.iter().map(|t| t.hash.clone()).collect();
        self.known.retain(|hash| here.contains(hash));
        self.unfinished.retain(|hash| here.contains(hash));
        let mut finished = Vec::new();
        for torrent in &view.torrents {
            let new = self.known.insert(torrent.hash.clone())
                && torrent.added_at.is_some_and(|at| at >= self.since);
            if new
                || matches!(
                    torrent.phase,
                    Phase::FetchingInfo | Phase::Downloading | Phase::Paused
                )
            {
                self.unfinished.insert(torrent.hash.clone());
            }
            if matches!(torrent.phase, Phase::Seeding | Phase::Done)
                && self.unfinished.remove(&torrent.hash)
            {
                finished.push(torrent);
            }
        }
        finished
    }
}

#[cfg(test)]
mod tests {
    use Phase::*;

    use super::*;

    const LAUNCH: u64 = 1000;

    /// Feeds one torrent through its phases, None for a view without it, and lists the views in which
    /// it was reported.
    fn reported(added_at: u64, phases: &[Option<Phase>]) -> Vec<usize> {
        let mut finishes = Finishes::new(LAUNCH);
        let view = |phase: &Option<Phase>| View {
            torrents: phase
                .iter()
                .map(|&phase| torrent(added_at, phase))
                .collect(),
            ..View::default()
        };
        (0..phases.len())
            .filter(|&i| !finishes.next(&view(&phases[i])).is_empty())
            .collect()
    }

    fn torrent(added_at: u64, phase: Phase) -> Torrent {
        Torrent {
            hash: "a".into(),
            name: "Tile patterns".into(),
            phase,
            progress: 0.0,
            size: 1,
            downloaded: 0,
            uploaded: 0,
            download_speed: 0,
            upload_speed: 0,
            eta: None,
            peers: 0,
            file_count: 1,
            largest: None,
            added_at: Some(added_at),
            location: None,
        }
    }

    #[test]
    fn a_download_is_reported_once() {
        let phases = [Downloading, Downloading, Seeding, Seeding, Done, Seeding].map(Some);
        assert_eq!(reported(1, &phases), [2]);
        assert_eq!(
            reported(1, &[Downloading, Checking, Seeding].map(Some)),
            [2]
        );
        assert_eq!(reported(1, &[FetchingInfo, Seeding].map(Some)), [1]);
        assert_eq!(reported(1, &[Paused, Done].map(Some)), [1]);
    }

    #[test]
    fn torrents_restored_complete_are_not_news() {
        assert!(reported(1, &[Seeding, Seeding].map(Some)).is_empty());
        assert!(reported(1, &[Checking, Seeding].map(Some)).is_empty());
        assert!(reported(1, &[None, Some(Seeding)]).is_empty());
        assert!(reported(1, &[Missing, Checking, Done].map(Some)).is_empty());
    }

    #[test]
    fn torrents_added_since_launch_are() {
        assert_eq!(
            reported(LAUNCH + 5, &[None, Some(Seeding), Some(Seeding)]),
            [1]
        );
        assert_eq!(
            reported(LAUNCH + 5, &[None, Some(Checking), Some(Seeding)]),
            [2]
        );
    }

    #[test]
    fn choosing_more_files_starts_over() {
        assert_eq!(reported(1, &[Seeding, Downloading, Seeding].map(Some)), [2]);
    }

    #[test]
    fn a_removed_torrent_is_forgotten() {
        assert!(reported(1, &[Some(Downloading), None, Some(Checking), Some(Seeding)]).is_empty());
    }
}
