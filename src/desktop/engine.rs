// SPDX-FileCopyrightText: 2026 The superseedr Contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The half of the bridge that needs the engine's private state. It is mounted
//! as a child of `app::native`, so upstream items keep their own visibility.

use super::*;
use crate::desktop::intake::{Job, MagnetLink, Payload, Task};
use crate::desktop::{detail, intake, view, Network, Phase, Preview, Priority, Reply};
use crate::desktop::{Settings as ShownSettings, SettingsPatch, View};
use crate::integrations::control::service::find_torrent_settings_index_by_info_hash as find_saved;
use crate::persistence::MultiFileInfo;
use crate::torrent_file::Torrent;

/// Both ends of the conversation with the window, held by the event loop.
pub(crate) struct Link {
    pub jobs: mpsc::Receiver<Job>,
    pub view: watch::Sender<Arc<View>>,
    pub shutdown: tokio::sync::oneshot::Receiver<()>,
}

pub(crate) enum Event {
    Job(Job),
    Shutdown,
}

impl Link {
    pub(super) async fn next(&mut self) -> Event {
        tokio::select! {
            biased;
            _ = &mut self.shutdown => Event::Shutdown,
            Some(job) = self.jobs.recv() => Event::Job(job),
        }
    }
}

/// What the window asked for that the engine has no place for.
pub(crate) struct Session {
    download_folder: PathBuf,
    focus: Option<Vec<u8>>,
    preview: Option<MagnetPreview>,
    /// Layouts rebuilt from saved file lists, see `view::saved_layout`.
    layouts: HashMap<Vec<u8>, Arc<MultiFileInfo>>,
    /// Someone with a public address has connected to us.
    reached: bool,
    /// Torrents whose storage trouble was already reported.
    faults: HashSet<Vec<u8>>,
    dismissed: Option<String>,
    looked_at_files: Instant,
    rounds: u32,
}

struct MagnetPreview {
    hash: Vec<u8>,
    duplicate: bool,
    metadata: Option<Box<Torrent>>,
}

impl Session {
    pub fn new(download_folder: PathBuf) -> Self {
        Self {
            download_folder,
            focus: None,
            preview: None,
            layouts: HashMap::new(),
            reached: false,
            faults: HashSet::new(),
            dismissed: None,
            looked_at_files: Instant::now(),
            rounds: 0,
        }
    }
}

const GONE: &str = "This torrent is no longer in the list.";

// Called by upstream code, each from one place.
impl App {
    pub(super) async fn handle_desktop_event(&mut self, link: &mut Link, event: Event) {
        match event {
            Event::Shutdown => self.app_state.should_quit = true,
            Event::Job(Job { task, reply }) => {
                let before = self.app_state.system_error.clone();
                let result = self.carry_out(task).await;
                if result.is_err() {
                    // The reply carries the reason. Showing it twice helps nobody.
                    self.app_state.system_error = before;
                }
                // The view goes first, so whoever awaits the reply already sees the change.
                self.publish_desktop_view(link);
                let _ = reply.send(result);
            }
        }
    }

    pub(super) async fn tick_desktop(&mut self, link: &Link) {
        self.drop_refused_magnets();
        self.report_storage_faults().await;
        self.look_for_missing_files();
        self.publish_desktop_view(link);
    }

    /// Keeps the metadata of a magnet that is only being previewed in memory.
    /// True means upstream must not write it down.
    pub(super) fn hold_desktop_metadata(&mut self, hash: &[u8], torrent: &Torrent) -> bool {
        let Some(session) = self.desktop.as_mut() else {
            return false;
        };
        if let Some(preview) = &mut session.preview {
            if preview.hash == hash && !preview.duplicate {
                preview.metadata = Some(Box::new(torrent.clone()));
                return true;
            }
        }
        self.save_magnet_as_file(hash, torrent);
        false
    }

    /// Upstream saves a torrent with skipped files as validated even when it is
    /// not finished, and then trusts every piece at the next launch, including
    /// those of the skipped files. Not validated makes it check the disk.
    pub(super) fn correct_desktop_checkpoint(&mut self, saved: &mut Settings) {
        if self.desktop.is_none() {
            return;
        }
        for torrent in saved
            .torrents
            .iter_mut()
            .chain(&mut self.client_configs.torrents)
        {
            let skips = torrent
                .file_priorities
                .values()
                .any(|p| *p == FilePriority::Skip);
            let whole = info_hash_from_torrent_source(&torrent.torrent_or_magnet)
                .and_then(|hash| self.app_state.torrents.get(&hash))
                .map(|display| &display.latest_state)
                .is_some_and(|metrics| {
                    metrics.number_of_pieces_total > 0
                        && metrics.number_of_pieces_completed == metrics.number_of_pieces_total
                });
            torrent.validation_status &= !skips || whole;
        }
    }

    pub(super) fn note_desktop_visitor(&mut self, address: std::net::IpAddr) {
        if let Some(session) = &mut self.desktop {
            session.reached |= is_public(address);
        }
    }
}

impl App {
    async fn carry_out(&mut self, task: Task) -> Result<Reply, String> {
        match task {
            Task::PreviewFile(file) => {
                self.close_preview();
                let duplicate = self.knows(&file.hash);
                let preview = view::preview(&file.hash, &file.torrent, duplicate, 0);
                return Ok(Reply::Preview(preview));
            }
            Task::PreviewMagnet(magnet) => {
                return self.preview_magnet(magnet).await.map(Reply::Preview)
            }
            Task::CancelPreview => self.close_preview(),
            Task::Add {
                source,
                folder,
                subfolder,
                skip,
            } => return self.add(source, folder, subfolder, skip).await,
            Task::Pause(hash) => {
                let info_hash_hex = self.settled(&hash).await?;
                self.request(ControlRequest::Pause { info_hash_hex })
                    .await?;
            }
            Task::Resume(hash) => self.resume(&hash).await?,
            Task::Remove(hash, delete_files) => {
                self.wake(&hash).await;
                if self.is_removing(&hash) {
                    return Ok(Reply::Done);
                }
                let info_hash_hex = self.settled(&hash).await?;
                self.request(ControlRequest::Delete {
                    info_hash_hex,
                    delete_files,
                })
                .await?;
            }
            Task::SetPriority(hash, files, priority) => {
                self.set_priority(&hash, &files, priority).await?;
            }
            Task::UpdateSettings(patch) => self.update_desktop_settings(patch).await?,
            Task::Focus(hash) => {
                if hash.as_deref().is_some_and(|hash| !self.knows(hash)) {
                    return Err(GONE.into());
                }
                self.session().focus = hash;
            }
            Task::DismissError => {
                self.app_state.system_error = None;
                self.session().dismissed = self.app_state.checkpoint.last_error.clone();
            }
        }
        Ok(Reply::Done)
    }

    fn session(&mut self) -> &mut Session {
        self.desktop
            .as_mut()
            .expect("only desktop runs handle desktop commands")
    }

    fn previewing(&self, hash: &[u8]) -> bool {
        self.app_state.pending_magnet_preview_info_hash.as_deref() == Some(hash)
    }

    /// In the user's list, whether running or still waiting to be restored.
    fn knows(&self, hash: &[u8]) -> bool {
        !self.previewing(hash)
            && (self.app_state.torrents.contains_key(hash)
                || self
                    .startup_deferred_load_queue
                    .iter()
                    .any(|queued| queued == hash))
    }

    fn is_removing(&self, hash: &[u8]) -> bool {
        self.app_state.torrents.get(hash).is_some_and(|display| {
            display.latest_state.torrent_control_state == TorrentControlState::Deleting
        })
    }

    /// Restores a torrent out of turn, so that it can take a command.
    async fn wake(&mut self, hash: &[u8]) {
        let waiting = self
            .startup_deferred_load_queue
            .iter()
            .position(|queued| queued == hash);
        let saved = find_saved(&self.client_configs, hash)
            .map(|index| self.client_configs.torrents[index].clone());
        if let (Some(position), Some(saved)) = (waiting, saved) {
            self.startup_deferred_load_queue.remove(position);
            if self.load_runtime_torrent_from_settings(saved).await {
                self.startup_loaded_torrent_count += 1;
            } else {
                self.startup_deferred_load_queue.push_back(hash.to_vec());
            }
            self.reschedule_startup_load_deadline();
        }
    }

    /// The hash as text, once the torrent is known to take commands.
    async fn settled(&mut self, hash: &[u8]) -> Result<String, String> {
        self.wake(hash).await;
        if self.is_removing(hash) {
            return Err("This torrent is being removed.".into());
        }
        if self.previewing(hash) || !self.app_state.torrents.contains_key(hash) {
            return Err(GONE.into());
        }
        Ok(hex::encode(hash))
    }

    async fn request(&mut self, request: ControlRequest) -> Result<(), String> {
        self.apply_control_request(&request).await.map(|_| ())
    }

    async fn resume(&mut self, hash: &[u8]) -> Result<(), String> {
        let info_hash_hex = self.settled(hash).await?;
        let metrics = &self.app_state.torrents[hash].latest_state;
        // Missing files and a check that could not start need a fresh manager,
        // which looks at the disk again before it downloads anything.
        let stalled = metrics
            .detail
            .as_ref()
            .is_some_and(|detail| detail.storage_fault && detail.stage == detail::Stage::Checking);
        if stalled || view::phase(metrics) == Phase::Missing {
            // Opening it would create the folder, even where a disk should be.
            if let Some(folder) = &metrics.download_path {
                let look = tokio::fs::metadata(folder);
                if !matches!(time::timeout(Duration::from_secs(2), look).await, Ok(Ok(_))) {
                    return Err(format!("\"{}\" does not exist.", folder.display()));
                }
            }
            self.reopen(hash).await
        } else {
            self.request(ControlRequest::Resume { info_hash_hex }).await
        }
    }

    async fn reopen(&mut self, hash: &[u8]) -> Result<(), String> {
        let index = find_saved(&self.client_configs, hash).ok_or(GONE)?;
        let saved = &mut self.client_configs.torrents[index];
        saved.torrent_control_state = TorrentControlState::Running;
        saved.validation_status = false;
        let saved = saved.clone();
        if let Some(manager) = self.torrent_manager_command_txs.get(hash).cloned() {
            self.send_manager_command_until_shutdown(&manager, ManagerCommand::Shutdown)
                .await;
        }
        self.remove_torrent_runtime(hash);
        let opened = self.load_runtime_torrent_from_settings(saved).await;
        if !opened {
            // Queued torrents stay in the saved list and are tried again.
            self.startup_deferred_load_queue.push_back(hash.to_vec());
            self.reschedule_startup_load_deadline();
        }
        self.save_state_to_disk();
        if opened {
            Ok(())
        } else {
            Err("This torrent could not be opened again.".into())
        }
    }

    async fn set_priority(
        &mut self,
        hash: &[u8],
        files: &[usize],
        priority: Priority,
    ) -> Result<(), String> {
        let info_hash_hex = self.settled(hash).await?;
        let count = self
            .layout(hash)
            .ok_or("The file list has not arrived yet.")?
            .files
            .len();
        let index = find_saved(&self.client_configs, hash).ok_or(GONE)?;
        let saved = &self.client_configs.torrents[index];
        let mut priorities = saved.file_priorities.clone();
        for file in files {
            if *file >= count {
                return Err(format!("This torrent has no file number {file}."));
            }
            match priority {
                Priority::Skip => priorities.insert(*file, FilePriority::Skip),
                Priority::High => priorities.insert(*file, FilePriority::High),
                Priority::Normal => priorities.remove(file),
            };
        }
        self.request(ControlRequest::SetTorrentConfig {
            info_hash_hex,
            download_path: saved.download_path.clone(),
            container_name: saved.container_name.clone(),
            file_priorities: overrides(&priorities),
        })
        .await
    }

    async fn update_desktop_settings(&mut self, patch: SettingsPatch) -> Result<(), String> {
        let mut next = self.client_configs.clone();
        if let Some(folder) = patch.download_folder {
            next.default_download_folder = Some(folder);
        }
        if let Some(limit) = patch.download_limit {
            next.global_download_limit_bps = limit_to_bits(limit);
        }
        if let Some(limit) = patch.upload_limit {
            next.global_upload_limit_bps = limit_to_bits(limit);
        }
        if let Some(port) = patch.port {
            // Upstream would accept a port that is only free for IPv6.
            if port != next.client_port && !crate::networking::port_is_free(port) {
                return Err(port_refused(port));
            }
            next.client_port = port;
            next.randomize_client_port = false;
        }
        match patch.interface.as_deref() {
            None => {}
            Some("") => {
                next.network_binding = NetworkBindingConfig {
                    dns_policy: next.network_binding.dns_policy,
                    dns_servers: next.network_binding.dns_servers,
                    ..Default::default()
                }
            }
            Some(interface) => {
                let known = available_network_interfaces().unwrap_or_default();
                crate::native::entrypoint::apply_persisted_network_interface(
                    &mut next, interface, &known,
                )
                .map_err(|_| format!("The network connection {interface} is not available."))?;
            }
        }
        if next == self.client_configs {
            return Ok(());
        }
        self.apply_settings_update(next, true).await;
        match (&self.app_state.settings_application.last_error, patch.port) {
            (None, _) => Ok(()),
            (Some(_), Some(port)) => Err(port_refused(port)),
            (Some(error), None) => Err(error.clone()),
        }
    }

    async fn preview_magnet(&mut self, magnet: MagnetLink) -> Result<Preview, String> {
        let MagnetLink { link, hash } = magnet;
        if !self.previewing(&hash) {
            self.close_preview();
            let duplicate = self.knows(&hash);
            self.session().preview = Some(MagnetPreview {
                hash: hash.clone(),
                duplicate,
                metadata: None,
            });
            if !duplicate {
                // Set first, so nothing about this magnet is written down.
                self.app_state.pending_magnet_preview_info_hash = Some(hash.clone());
                // Without a folder the manager stops once it has the file list.
                let started = self
                    .add_magnet_torrent(
                        String::new(),
                        link,
                        None,
                        false,
                        TorrentControlState::Running,
                        HashMap::new(),
                        None,
                    )
                    .await;
                if let CommandIngestResult::Failed { message, .. }
                | CommandIngestResult::Invalid { message, .. } = started
                {
                    self.close_preview();
                    return Err(message);
                }
            }
        }
        self.current_preview().ok_or_else(|| GONE.into())
    }

    fn close_preview(&mut self) {
        self.session().preview = None;
        self.cleanup_pending_magnet_preview_runtime();
    }

    async fn add(
        &mut self,
        source: Payload,
        folder: PathBuf,
        subfolder: String,
        skip: Vec<usize>,
    ) -> Result<Reply, String> {
        let hash = match &source {
            Payload::File(file) => file.hash.clone(),
            Payload::Magnet(magnet) => magnet.hash.clone(),
        };
        let added = |duplicate| Reply::Added {
            hash: hex::encode(&hash),
            duplicate,
        };
        if self.knows(&hash) {
            let session = self.session();
            session.preview = session
                .preview
                .take()
                .filter(|preview| preview.hash != hash);
            return Ok(added(true));
        }
        let previewed = self.previewing(&hash);
        let fetched = self.session().preview.as_ref().filter(|_| previewed);
        let known_files = match &source {
            Payload::File(file) => Some(view::preview(&hash, &file.torrent, false, 0).files),
            Payload::Magnet(_) => fetched
                .and_then(|preview| preview.metadata.as_ref())
                .map(|torrent| view::preview(&hash, torrent, false, 0).files),
        };
        if !skip.is_empty() {
            let files = known_files.ok_or("The file list has not arrived yet.")?;
            if let Some(unknown) = skip
                .iter()
                .find(|index| files.iter().all(|f| f.index != **index))
            {
                return Err(format!("This torrent has no file number {unknown}."));
            }
            if files.iter().all(|file| skip.contains(&file.index)) {
                return Err("Choose at least one file.".into());
            }
        }
        let priorities = skip
            .into_iter()
            .map(|index| (index, FilePriority::Skip))
            .collect();
        let file_priorities = overrides(&priorities);
        // It may have been in the list before, in another folder.
        self.session().layouts.remove(&hash);
        // Naming the folder ourselves stops upstream from inventing one.
        let container_name = Some(subfolder);
        let request = match source {
            Payload::File(file) => ControlRequest::AddTorrentFile {
                source_path: file.path,
                download_path: Some(folder),
                container_name,
                validation_status: false,
                file_priorities,
            },
            Payload::Magnet(magnet) => ControlRequest::AddMagnet {
                magnet_link: magnet.link,
                download_path: Some(folder),
                container_name,
                validation_status: false,
                file_priorities,
            },
        };
        self.request(request).await?;
        if previewed {
            let preview = self.session().preview.take();
            if let Some(display) = self.app_state.torrents.get_mut(&hash) {
                display.added_at_unix_secs = Some(current_unix_secs());
            }
            if let Some(torrent) = preview.and_then(|preview| preview.metadata) {
                self.persist_torrent_metadata_snapshot(&hash, &torrent, &priorities);
            }
            self.save_state_to_disk();
        }
        Ok(added(false))
    }

    /// Upstream keeps only the link, so after a restart even a finished torrent
    /// waits for a stranger to send its file list again.
    fn save_magnet_as_file(&mut self, hash: &[u8], torrent: &Torrent) {
        let Some(display) = self.app_state.torrents.get_mut(hash) else {
            return;
        };
        let source = &mut display.latest_state.torrent_or_magnet;
        if !source.starts_with("magnet:") {
            return;
        }
        let Some(bytes) =
            intake::torrent_file_from_magnet(source, &torrent.info_dict_bencode, hash)
        else {
            return;
        };
        let Some(folder) = crate::config::torrent_storage_dir() else {
            return;
        };
        let path = folder.join(format!("{}.torrent", hex::encode(hash)));
        let written = fs::create_dir_all(&folder)
            .and_then(|()| crate::persistence::atomic::write_bytes_atomically(&path, &bytes));
        match written {
            Ok(()) => *source = path.to_string_lossy().into_owned(),
            Err(error) => tracing::warn!(%error, "Could not save a magnet's file list"),
        }
    }

    /// A manager gives up quietly on metadata it will not open, because it is
    /// private or unsafe. Say so and take the torrent out of the list.
    fn drop_refused_magnets(&mut self) {
        let refused: Vec<_> = self
            .torrent_manager_command_txs
            .iter()
            .filter(|(_, manager)| manager.is_closed())
            .map(|(hash, _)| hash.clone())
            .filter(|hash| {
                self.app_state.torrents.get(hash).is_some_and(|display| {
                    view::phase(&display.latest_state) == Phase::FetchingInfo
                })
            })
            .collect();
        for hash in refused {
            if self.previewing(&hash) {
                self.close_preview();
            } else {
                self.remove_torrent_runtime(&hash);
                self.save_state_to_disk();
            }
            self.app_state.system_error = Some(
                "This magnet cannot be downloaded. Its torrent is private or not safe to open."
                    .into(),
            );
        }
    }

    /// Upstream plans to look at finished files again after a minute, or half an
    /// hour for very large torrents. Its scheduler moves that moment back on
    /// every tick, so it never comes. This asks for the same checks in time.
    fn look_for_missing_files(&mut self) {
        const ROUND: Duration = Duration::from_secs(60);
        const MANY_FILES: usize = 1_000;
        let session = self.session();
        if session.looked_at_files.elapsed() < ROUND {
            return;
        }
        session.looked_at_files = Instant::now();
        session.rounds = session.rounds.wrapping_add(1);
        let everything = session.rounds.is_multiple_of(30);
        for (hash, display) in &self.app_state.torrents {
            let metrics = &display.latest_state;
            let small = metrics.file_count.is_some_and(|count| count < MANY_FILES);
            let finished = matches!(view::phase(metrics), Phase::Seeding | Phase::Done);
            if finished && (small || everything) {
                // The name is upstream's. All it does is make a check due now.
                self.integrity_scheduler.on_metadata_loaded(hash);
            }
        }
    }

    async fn report_storage_faults(&mut self) {
        let mut halted = Vec::new();
        for (hash, display) in &self.app_state.torrents {
            let metrics = &display.latest_state;
            let detail = metrics.detail.as_deref();
            let faulty = detail.is_some_and(|detail| detail.storage_fault);
            let session = self.desktop.as_mut().expect("only desktop runs tick here");
            if !faulty {
                session.faults.remove(hash);
                continue;
            }
            if session.faults.insert(hash.clone()) {
                let folder = metrics.download_path.as_deref().unwrap_or(Path::new(""));
                self.app_state.system_error = Some(format!(
                    "Cannot write \"{}\" to \"{}\". Check that the disk is connected, has free space and allows changes.",
                    metrics.torrent_name,
                    folder.display()
                ));
            }
            let running = metrics.torrent_control_state == TorrentControlState::Running;
            if running && detail.is_some_and(|detail| detail.paused) {
                halted.push(hex::encode(hash));
            }
        }
        // The manager paused itself. Recording that lets Resume work later.
        for info_hash_hex in halted {
            let _ = self.request(ControlRequest::Pause { info_hash_hex }).await;
        }
    }

    /// The layout the manager uses, or the saved one until it reports.
    fn layout(&mut self, hash: &[u8]) -> Option<Arc<MultiFileInfo>> {
        let (folder, container) = match self.app_state.torrents.get(hash) {
            Some(display) => {
                let metrics = &display.latest_state;
                if let Some(layout) = metrics.detail.as_ref().and_then(|d| d.layout.clone()) {
                    return Some(layout);
                }
                (
                    metrics.download_path.clone(),
                    metrics.container_name.clone(),
                )
            }
            None => {
                let saved = &self.client_configs.torrents[find_saved(&self.client_configs, hash)?];
                (saved.download_path.clone(), saved.container_name.clone())
            }
        };
        if let Some(layout) = self.session().layouts.get(hash) {
            return Some(layout.clone());
        }
        let root = view::root(&folder?, container.as_deref());
        let entry = self.persisted_torrent_metadata_cache.get(hash)?;
        let layout = Arc::new(view::saved_layout(entry, &root)?);
        self.session().layouts.insert(hash.to_vec(), layout.clone());
        Some(layout)
    }

    fn current_preview(&mut self) -> Option<Preview> {
        let preview = self.desktop.as_ref()?.preview.as_ref()?;
        let hash = preview.hash.clone();
        if let Some(torrent) = &preview.metadata {
            let metrics = &self.app_state.torrents.get(&hash)?.latest_state;
            let peers = view::magnet_preview(&hash, metrics, None, None, false).peers;
            return Some(view::preview(&hash, torrent, false, peers));
        }
        let duplicate = preview.duplicate;
        let layout = if duplicate { self.layout(&hash) } else { None };
        let metrics = &self.app_state.torrents.get(&hash)?.latest_state;
        let root = payload_root(metrics);
        Some(view::magnet_preview(
            &hash,
            metrics,
            layout.as_deref(),
            root.as_deref(),
            duplicate,
        ))
    }

    fn publish_desktop_view(&mut self, link: &Link) {
        let next = self.desktop_view();
        link.view.send_if_modified(|current| {
            let changed = **current != next;
            if changed {
                *current = Arc::new(next);
            }
            changed
        });
    }

    fn desktop_view(&mut self) -> View {
        let mut hashes: Vec<_> = self.app_state.torrents.keys().cloned().collect();
        hashes.extend(self.startup_deferred_load_queue.iter().cloned());
        hashes.sort();
        hashes.dedup();
        hashes.retain(|hash| !self.previewing(hash));

        let mut torrents = Vec::with_capacity(hashes.len());
        for hash in &hashes {
            let layout = self.layout(hash);
            if let Some(display) = self.app_state.torrents.get(hash) {
                torrents.push(view::torrent(hash, display, layout.as_deref()));
            } else if let Some(index) = find_saved(&self.client_configs, hash) {
                let saved = &self.client_configs.torrents[index];
                torrents.push(view::waiting(hash, saved, layout.as_deref()));
            }
        }
        // The hashes were sorted, so torrents added in the same second keep their order.
        torrents.sort_by_key(|torrent| torrent.added_at);

        let focus = self.session().focus.clone().and_then(|hash| {
            let layout = self.layout(&hash);
            let metrics = &self.app_state.torrents.get(&hash)?.latest_state;
            let root = payload_root(metrics);
            Some(view::focus(
                &hash,
                metrics,
                layout.as_deref(),
                root.as_deref(),
            ))
        });
        let preview = self.current_preview();
        let settings = &self.client_configs;
        View {
            restoring: self
                .app_state
                .startup_load_progress
                .as_ref()
                .map(|progress| (progress.loaded, progress.total)),
            download_speed: torrents.iter().map(|torrent| torrent.download_speed).sum(),
            upload_speed: torrents.iter().map(|torrent| torrent.upload_speed).sum(),
            settings: ShownSettings {
                download_folder: settings
                    .default_download_folder
                    .clone()
                    .or_else(|| Some(self.desktop.as_ref()?.download_folder.clone())),
                download_limit: limit_to_bytes(settings.global_download_limit_bps),
                upload_limit: limit_to_bytes(settings.global_upload_limit_bps),
                port: settings.client_port,
                interface: settings.network_binding.interface.clone(),
            },
            network: self.desktop_network(),
            error: self.desktop_error(),
            torrents,
            focus,
            preview,
        }
    }

    fn desktop_network(&mut self) -> Network {
        let answered = self.app_state.externally_accessable_port_v4
            || self.app_state.externally_accessable_port_v6;
        // The engine clears its flags when the port or the network changes.
        self.session().reached &= answered;
        let (blocked, port) = match self.network_activation.status() {
            NetworkActivationStatus::Blocked { reason } => {
                let interface = self.client_configs.network_binding.interface.as_deref();
                let gone = interface.filter(|interface| {
                    !available_network_interfaces().is_ok_and(|known| {
                        known
                            .iter()
                            .any(|one| one.identity == *interface && one.is_selectable())
                    })
                });
                let reason = match gone {
                    Some(interface) => {
                        format!("The network connection {interface} is not available.")
                    }
                    None => reason.to_string(),
                };
                (Some(reason), self.client_configs.client_port)
            }
            NetworkActivationStatus::Active { listen_port, .. } => (None, listen_port),
            NetworkActivationStatus::Pending { .. } => (None, self.client_configs.client_port),
        };
        Network {
            blocked,
            reachable: self.session().reached,
            port,
        }
    }

    fn desktop_error(&mut self) -> Option<String> {
        let unsaved = self.app_state.checkpoint.last_error.clone();
        let session = self.session();
        if unsaved.is_none() {
            session.dismissed = None;
        }
        let unsaved = unsaved.filter(|error| session.dismissed.as_ref() != Some(error));
        let unsaved = unsaved.map(|error| format!("Your list could not be saved: {error}"));
        self.app_state.system_error.clone().or(unsaved)
    }
}

fn payload_root(metrics: &TorrentMetrics) -> Option<PathBuf> {
    let folder = metrics.download_path.as_deref()?;
    Some(view::root(folder, metrics.container_name.as_deref()))
}

fn overrides(priorities: &HashMap<usize, FilePriority>) -> Vec<ControlFilePriorityOverride> {
    priorities
        .iter()
        .map(|(file_index, priority)| ControlFilePriorityOverride {
            file_index: *file_index,
            priority: *priority,
        })
        .collect()
}

fn port_refused(port: u16) -> String {
    format!("Port {port} cannot be used. Another app may be using it. The previous port was kept.")
}

/// The engine counts bits per second and has its own number for no limit.
fn limit_to_bits(bytes: u64) -> u64 {
    match bytes {
        0 => crate::config::UNLIMITED_RATE_LIMIT_BPS,
        _ => bytes
            .saturating_mul(8)
            .min(crate::config::UNLIMITED_RATE_LIMIT_BPS),
    }
}

fn limit_to_bytes(bits: u64) -> u64 {
    if crate::config::is_unlimited_rate_limit_bps(bits) {
        0
    } else {
        bits / 8
    }
}

/// False for this Mac, the local network and carrier or VPN address space.
fn is_public(address: std::net::IpAddr) -> bool {
    match address.to_canonical() {
        std::net::IpAddr::V4(address) => {
            let [first, second, ..] = address.octets();
            let carrier = first == 100 && (64..128).contains(&second);
            !(address.is_loopback()
                || address.is_private()
                || address.is_link_local()
                || address.is_unspecified()
                || carrier)
        }
        std::net::IpAddr::V6(address) => {
            !(address.is_loopback()
                || address.is_unspecified()
                || address.is_unique_local()
                || address.is_unicast_link_local())
        }
    }
}
