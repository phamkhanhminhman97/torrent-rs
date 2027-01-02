// SPDX-FileCopyrightText: 2026 The superseedr Contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! A stand-in for the engine, to try the window without a network: TORRENT_RUST_FAKE=1. It starts from
//! fixtures/view.json, downloads nothing, and answers every command. Its files are small text files
//! in the data folder, so that Finder has something to show.

use std::{
    collections::HashMap,
    fs,
    path::Path,
    sync::Arc,
    time::{Duration, SystemTime},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use superseedr::desktop::*;
use tokio::sync::{mpsc, oneshot, watch};

const FIXTURE: &str = include_str!("../fixtures/view.json");

pub async fn run(
    options: Options,
    mut requests: mpsc::Receiver<Request>,
    view: watch::Sender<Arc<View>>,
    mut shutdown: oneshot::Receiver<()>,
) -> Result<(), Error> {
    let mut fake = Fake {
        view: read(&serde_json::from_str(FIXTURE)?),
        ..Fake::default()
    };
    fake.view.settings.download_folder = Some(options.download_folder);
    for torrent in &mut fake.view.torrents {
        torrent.location = torrent.location.take().map(|l| options.home.join(l));
        if torrent.phase != Phase::Missing
            && let Some(location) = &torrent.location
        {
            place(location, torrent.file_count)?;
        }
    }
    let mut second = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            _ = &mut shutdown => return Ok(()),
            _ = second.tick() => {
                fake.second();
                view.send_replace(Arc::new(fake.view.clone()));
            }
            Some(request) = requests.recv() => {
                let answer = fake.answer(request.command);
                // The view goes first here too, so that the page already sees what it asked for.
                view.send_replace(Arc::new(fake.view.clone()));
                let _ = request.reply.send(answer);
            }
        }
    }
}

fn place(location: &Path, count: usize) -> std::io::Result<()> {
    if count == 1 {
        fs::create_dir_all(location.parent().unwrap_or(location))?;
        return fs::write(location, "Not a real download.\n");
    }
    fs::create_dir_all(location)?;
    (0..count).try_for_each(|i| fs::write(location.join(file_name(i)), "Not a real download.\n"))
}

fn file_name(index: usize) -> String {
    format!("part {:02}.txt", index + 1)
}

#[derive(Default)]
struct Fake {
    view: View,
    focus: Option<String>,
    priorities: HashMap<(String, usize), Priority>,
    /// Seconds since a magnet preview started.
    waited: u32,
}

impl Fake {
    fn second(&mut self) {
        for t in &mut self.view.torrents {
            match t.phase {
                Phase::Downloading => {
                    t.downloaded = (t.downloaded + t.download_speed).min(t.size);
                    t.uploaded += t.upload_speed;
                    t.progress = t.downloaded as f64 / t.size as f64;
                    t.eta = (t.size - t.downloaded).checked_div(t.download_speed);
                    if t.downloaded == t.size {
                        (t.phase, t.download_speed, t.eta) = (Phase::Seeding, 0, None);
                    }
                }
                Phase::Checking => {
                    t.progress = (t.progress + 0.03).min(1.0);
                    if t.progress == 1.0 {
                        (t.phase, t.downloaded) = (Phase::Seeding, t.size);
                    }
                }
                Phase::Seeding => t.uploaded += t.upload_speed,
                _ => {}
            }
        }
        self.waited += 1;
        if let Some(preview) = &mut self.view.preview
            && !preview.ready
        {
            preview.peers += 1;
            if self.waited > 4 {
                *preview = previewed(&preview.hash, &preview.name, preview.duplicate);
            }
        }
        self.view.download_speed = self.view.torrents.iter().map(|t| t.download_speed).sum();
        self.view.upload_speed = self.view.torrents.iter().map(|t| t.upload_speed).sum();
        let focused = self
            .view
            .torrents
            .iter()
            .find(|t| Some(&t.hash) == self.focus.as_ref());
        self.view.focus = focused.map(|t| focus(t, &self.priorities));
    }

    fn answer(&mut self, command: Command) -> Result<Reply, String> {
        match command {
            Command::PreviewFile { path } => {
                let name = path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let hash = hash_of(&name);
                let preview = previewed(&hash, &name, self.has(&hash));
                return Ok(Reply::Preview(preview));
            }
            Command::PreviewMagnet { link } => {
                let hash = hash_of(&link);
                let preview = Preview {
                    duplicate: self.has(&hash),
                    name: "Fake magnet".into(),
                    hash,
                    ready: false,
                    size: 0,
                    peers: 0,
                    files: Vec::new(),
                };
                self.waited = 0;
                self.view.preview = Some(preview.clone());
                return Ok(Reply::Preview(preview));
            }
            Command::CancelPreview => self.view.preview = None,
            Command::Add {
                source,
                folder,
                subfolder,
                ..
            } => {
                let (hash, name) = match source {
                    Source::File(path) => {
                        let name = path
                            .file_stem()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned();
                        (hash_of(&name), name)
                    }
                    Source::Magnet(link) => (hash_of(&link), "Fake magnet".into()),
                };
                self.view.preview = None;
                let duplicate = self.has(&hash);
                if !duplicate {
                    let preview = previewed(&hash, &name, false);
                    let now = SystemTime::now()
                        .duration_since(SystemTime::UNIX_EPOCH)
                        .unwrap_or_default();
                    self.view.torrents.push(Torrent {
                        hash: hash.clone(),
                        name,
                        phase: Phase::Downloading,
                        progress: 0.0,
                        size: preview.size,
                        downloaded: 0,
                        uploaded: 0,
                        download_speed: 9_000_000,
                        upload_speed: 0,
                        eta: None,
                        peers: 8,
                        file_count: preview.files.len(),
                        largest: Some("fake.mkv".into()),
                        added_at: Some(now.as_secs()),
                        location: Some(folder.join(subfolder.unwrap_or_default())),
                    });
                }
                return Ok(Reply::Added { hash, duplicate });
            }
            Command::Pause { hash } => {
                let t = self.torrent(&hash)?;
                t.phase = if t.phase == Phase::Seeding {
                    Phase::Done
                } else {
                    Phase::Paused
                };
                (t.download_speed, t.upload_speed, t.eta, t.peers) = (0, 0, None, 0);
            }
            Command::Resume { hash } => {
                let t = self.torrent(&hash)?;
                t.peers = 6;
                if t.phase == Phase::Done {
                    t.phase = Phase::Seeding;
                } else {
                    (t.phase, t.download_speed) = (Phase::Downloading, 2_500_000);
                }
            }
            Command::Remove { hash, .. } => {
                self.torrent(&hash)?;
                self.view.torrents.retain(|t| t.hash != hash);
            }
            Command::SetPriority {
                hash,
                files,
                priority,
            } => {
                self.torrent(&hash)?;
                self.priorities.extend(
                    files
                        .into_iter()
                        .map(|file| ((hash.clone(), file), priority)),
                );
            }
            Command::UpdateSettings { patch } => {
                let settings = &mut self.view.settings;
                settings.download_folder =
                    patch.download_folder.or(settings.download_folder.take());
                settings.download_limit = patch.download_limit.unwrap_or(settings.download_limit);
                settings.upload_limit = patch.upload_limit.unwrap_or(settings.upload_limit);
                settings.port = patch.port.unwrap_or(settings.port);
                if let Some(interface) = patch.interface {
                    settings.interface = Some(interface).filter(|i| !i.is_empty());
                }
                self.view.network.port = settings.port;
            }
            Command::Focus { hash } => self.focus = hash,
            Command::ListInterfaces => {
                let interface = |id: &str, name: &str, address: &str| Interface {
                    id: id.into(),
                    name: name.into(),
                    addresses: vec![address.into()],
                };
                return Ok(Reply::Interfaces(vec![
                    interface("en0", "Wi-Fi", "192.0.2.10"),
                    interface("utun4", "VPN", "198.51.100.4"),
                ]));
            }
            Command::DismissError => self.view.error = None,
        }
        Ok(Reply::Done)
    }

    fn has(&self, hash: &str) -> bool {
        self.view.torrents.iter().any(|t| t.hash == hash)
    }

    fn torrent(&mut self, hash: &str) -> Result<&mut Torrent, String> {
        self.view
            .torrents
            .iter_mut()
            .find(|t| t.hash == hash)
            .ok_or_else(|| "This torrent is not in the list".into())
    }
}

/// Forty hexadecimal digits that depend on the text only.
fn hash_of(text: &str) -> String {
    (0..5)
        .map(|i| format!("{:08x}", mix(text, i) as u32))
        .collect()
}

/// A number that looks random and is the same every time.
fn mix(text: &str, salt: usize) -> u64 {
    let start = 0xcbf2_9ce4_8422_2325 ^ (salt as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let sum = text.bytes().fold(start, |sum, byte| {
        (sum ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    (sum ^ (sum >> 29)).wrapping_mul(0xbf58_476d_1ce4_e5b9) >> 16
}

fn previewed(hash: &str, name: &str, duplicate: bool) -> Preview {
    let files: Vec<_> = (0..6)
        .map(|index| PreviewFile {
            index,
            path: format!("{name}/{}", file_name(index)),
            size: 60_000_000 + index as u64,
        })
        .collect();
    let size = files.iter().map(|f| f.size).sum();
    Preview {
        hash: hash.into(),
        name: name.into(),
        ready: true,
        duplicate,
        size,
        peers: 0,
        files,
    }
}

/// Pieces arrive in an order that depends on the hash, so the floor fills the same way each time.
fn focus(t: &Torrent, priorities: &HashMap<(String, usize), Priority>) -> Focus {
    let piece_length = 4 << 20;
    let piece_count = t.size.div_ceil(piece_length) as usize;
    let progress = if t.phase == Phase::Checking {
        0.0
    } else {
        t.progress
    };
    let bits = |from: f64, to: f64| {
        let mut bytes = vec![0u8; piece_count.div_ceil(8)];
        for i in 0..piece_count {
            let turn = (mix(&t.hash, i) % 100_000) as f64 / 100_000.0;
            if (from..to).contains(&turn) {
                bytes[i / 8] |= 0x80 >> (i % 8);
            }
        }
        STANDARD.encode(bytes)
    };
    let running = t.phase == Phase::Downloading;
    let count = t.file_count.max(1) as u64;
    let files = (0..t.file_count).map(|index| {
        let size = t.size / count;
        let alone = t.file_count == 1;
        File {
            index,
            path: if alone {
                t.name.clone()
            } else {
                format!("{}/{}", t.name, file_name(index))
            },
            size,
            offset: size * index as u64,
            done: (t.phase != Phase::Checking).then_some((size as f64 * t.progress) as u64),
            priority: priorities
                .get(&(t.hash.clone(), index))
                .copied()
                .unwrap_or(Priority::Normal),
            location: t.location.as_ref().map(|l| {
                if alone {
                    l.clone()
                } else {
                    l.join(file_name(index))
                }
            }),
        }
    });
    let peers = (0..t.peers as u64).map(|i| Peer {
        address: format!("192.0.2.{}:51413", i + 20),
        client: ["Transmission 4.0", "qBittorrent 5.0", ""][i as usize % 3].into(),
        progress: (mix(&t.hash, i as usize) % 100) as f64 / 100.0,
        download_speed: t.download_speed / t.peers as u64,
        upload_speed: t.upload_speed / t.peers as u64,
        downloaded: t.downloaded / t.peers as u64,
        uploaded: t.uploaded / t.peers as u64,
    });
    Focus {
        hash: t.hash.clone(),
        piece_count,
        piece_length,
        have: bits(0.0, progress.max(f64::EPSILON)),
        arriving: if running {
            bits(progress, progress + 0.012)
        } else {
            bits(0.0, 0.0)
        },
        unavailable: if running {
            bits(0.97_f64.max(progress + 0.012), 1.0)
        } else {
            String::new()
        },
        files: files.collect(),
        peers: peers.collect(),
    }
}

/// The engine only ever writes views, so its types cannot be read back from JSON by themselves.
fn read(json: &Value) -> View {
    let text = |v: &Value| v.as_str().map(String::from);
    let network = &json["network"];
    let settings = &json["settings"];
    View {
        restoring: None,
        download_speed: number(&json["downloadSpeed"]),
        upload_speed: number(&json["uploadSpeed"]),
        network: Network {
            blocked: text(&network["blocked"]),
            reachable: network["reachable"] == true,
            port: number(&network["port"]) as u16,
        },
        settings: Settings {
            download_folder: text(&settings["downloadFolder"]).map(Into::into),
            download_limit: number(&settings["downloadLimit"]),
            upload_limit: number(&settings["uploadLimit"]),
            port: number(&settings["port"]) as u16,
            interface: text(&settings["interface"]),
        },
        error: text(&json["error"]),
        torrents: json["torrents"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(read_torrent)
            .collect(),
        focus: None,
        preview: None,
    }
}

fn number(json: &Value) -> u64 {
    json.as_u64().unwrap_or_default()
}

fn read_torrent(json: &Value) -> Option<Torrent> {
    use Phase::*;
    let phases = [
        FetchingInfo,
        Checking,
        Downloading,
        Seeding,
        Paused,
        Done,
        Missing,
        Removing,
    ];
    Some(Torrent {
        hash: json["hash"].as_str()?.into(),
        name: json["name"].as_str()?.into(),
        phase: phases
            .into_iter()
            .find(|phase| json!(phase) == json["phase"])?,
        progress: json["progress"].as_f64()?,
        size: number(&json["size"]),
        downloaded: number(&json["downloaded"]),
        uploaded: number(&json["uploaded"]),
        download_speed: number(&json["downloadSpeed"]),
        upload_speed: number(&json["uploadSpeed"]),
        eta: json["eta"].as_u64(),
        peers: number(&json["peers"]) as usize,
        file_count: number(&json["fileCount"]) as usize,
        largest: json["largest"].as_str().map(Into::into),
        added_at: json["addedAt"].as_u64(),
        location: json["location"].as_str().map(Into::into),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fixture_is_a_view() {
        let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
        assert_eq!(json!(read(&fixture)), fixture);
    }
}
