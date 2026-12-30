// SPDX-FileCopyrightText: 2026 The superseedr Contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Real engines behind the desktop interface, one process each because an
//! engine owns its process-wide home. Peers meet through a tracker in this
//! file, and nothing leaves the loopback interface. Run with
//!
//!     cargo test --features desktop --test desktop
#![cfg(feature = "desktop")]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command as Process, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use data_encoding::BASE64;
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use superseedr::desktop::{self, Options, Request, View};
use tempfile::TempDir;

const PIECE: usize = 32 * 1024;
const SOON: Duration = Duration::from_secs(20);
const EVENTUALLY: Duration = Duration::from_secs(90);

// ---------------------------------------------------------------- one engine

const CHILD: &str = "DESKTOP_TEST_ENGINE";

/// Does nothing by itself. The other tests start this binary again and ask for
/// this test only, which gives them an engine in a process of its own.
#[test]
fn engine_process() {
    let Some(home) = std::env::var_os(CHILD).map(PathBuf::from) else {
        return;
    };
    if std::env::var_os("DESKTOP_TEST_LOG").is_some() {
        tracing_subscriber::fmt()
            .with_writer(std::io::stderr)
            .with_max_level(tracing_subscriber::filter::LevelFilter::DEBUG)
            .init();
    }
    let options = Options {
        download_folder: std::env::current_dir().unwrap(),
        home,
    };
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let (requests, inbox) = tokio::sync::mpsc::channel(8);
        let (view, mut views) = tokio::sync::watch::channel(Arc::new(View::default()));
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let latest = views.clone();
        tokio::spawn(async move {
            while views.changed().await.is_ok() {
                let view = views.borrow_and_update().clone();
                println!("\n#view {}", serde_json::to_string(&*view).unwrap());
            }
        });
        let runtime = tokio::runtime::Handle::current();
        std::thread::spawn(move || {
            for line in std::io::stdin().lines() {
                let command = serde_json::from_str(&line.unwrap()).unwrap();
                let (reply, answer) = tokio::sync::oneshot::channel();
                let answer = runtime.block_on(async {
                    requests.send(Request { command, reply }).await.ok()?;
                    answer.await.ok()
                });
                let answer = match answer {
                    Some(Ok(reply)) => json!({ "ok": reply }),
                    Some(Err(error)) => json!({ "error": error }),
                    None => json!({ "error": "no answer" }),
                };
                let view = latest.borrow().clone();
                println!("\n#view {}", serde_json::to_string(&*view).unwrap());
                println!("\n#reply {answer}");
            }
            drop(stop);
        });
        let result = desktop::run(options, inbox, view, stopped).await;
        let error = result.err().map(|error| error.to_string());
        println!("\n#end {}", json!(error));
    });
}

struct Engine {
    child: Child,
    input: Option<ChildStdin>,
    replies: mpsc::Receiver<Value>,
    end: mpsc::Receiver<Value>,
    views: Arc<Mutex<Vec<Value>>>,
}

impl Engine {
    /// `downloads` is the working directory and the default download folder.
    fn start(home: &Path, downloads: &Path) -> Self {
        write_settings(home, "");
        Self::start_as_is(home, downloads, &[])
    }

    fn start_as_is(home: &Path, downloads: &Path, env: &[(&str, &Path)]) -> Self {
        let mut child = Process::new(std::env::current_exe().unwrap())
            .args(["--exact", "engine_process", "--nocapture"])
            .env(CHILD, home)
            .env("NO_PROXY", "127.0.0.1")
            .envs(env.iter().copied())
            .current_dir(downloads)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let (reply_in, replies) = mpsc::channel();
        let (end_in, end) = mpsc::channel();
        let views = Arc::new(Mutex::new(Vec::new()));
        let shared = views.clone();
        std::thread::spawn(move || {
            for line in output.lines().map_while(Result::ok) {
                let Some((kind, body)) = line.split_once(' ') else {
                    continue;
                };
                let parse = || serde_json::from_str::<Value>(body).unwrap();
                match kind {
                    "#view" => shared.lock().unwrap().push(parse()),
                    "#reply" => drop(reply_in.send(parse())),
                    "#end" => drop(end_in.send(parse())),
                    _ => {}
                }
            }
        });
        Self {
            input: child.stdin.take(),
            child,
            replies,
            end,
            views,
        }
    }

    fn act(&mut self, command: Value) -> Result<Value, String> {
        writeln!(self.input.as_mut().unwrap(), "{command}").unwrap();
        let mut answer = self.replies.recv_timeout(SOON).expect("an answer");
        match answer["error"].take() {
            Value::String(error) => Err(error),
            _ => Ok(answer["ok"].take()),
        }
    }

    fn view(&self) -> Value {
        self.views
            .lock()
            .unwrap()
            .last()
            .cloned()
            .unwrap_or_default()
    }

    fn wait(&self, what: &str, patience: Duration, ready: impl Fn(&Value) -> bool) -> Value {
        let start = Instant::now();
        loop {
            let view = self.view();
            if ready(&view) {
                return view;
            }
            assert!(
                start.elapsed() < patience,
                "never saw {what}. Last view: {view:#}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn wait_phase(&self, hash: &str, phase: &str) -> Value {
        self.wait(phase, EVENTUALLY, |view| {
            torrent(view, hash)["phase"] == phase
        })
    }

    /// Closes the window and returns the engine's error, if any.
    fn stop(mut self) -> Option<String> {
        self.input = None;
        let end = self
            .end
            .recv_timeout(Duration::from_secs(40))
            .expect("a clean stop");
        self.child.wait().unwrap();
        end.as_str().map(str::to_string)
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn torrent<'a>(view: &'a Value, hash: &str) -> &'a Value {
    let torrents = view["torrents"].as_array().map_or(&[][..], Vec::as_slice);
    torrents
        .iter()
        .find(|torrent| torrent["hash"] == hash)
        .unwrap_or(&Value::Null)
}

/// No DHT, so nobody outside this computer is ever contacted.
fn write_settings(home: &Path, extra: &str) {
    let path = home.join("config/settings.toml");
    if path.exists() {
        return;
    }
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let settings = format!("client_port = {port}\nbootstrap_nodes = []\n{extra}\n");
    fs::write(path, settings).unwrap();
}

// ------------------------------------------------------ torrents and tracker

fn noise(length: usize, mut seed: u64) -> Vec<u8> {
    std::iter::repeat_with(|| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as u8
    })
    .take(length)
    .collect()
}

struct Sample {
    hash: String,
    file: Vec<u8>,
    files: Vec<(String, Vec<u8>)>,
    tracker: String,
}

fn text(value: &str) -> String {
    format!("{}:{value}", value.len())
}

/// One file named like the torrent, or several files below it.
fn sample(name: &str, files: &[(&str, usize)], tracker: &str, extra: &str) -> Sample {
    let files: Vec<_> = files
        .iter()
        .enumerate()
        .map(|(seed, (path, length))| (path.to_string(), noise(*length, seed as u64 + 7)))
        .collect();
    let payload: Vec<u8> = files.iter().flat_map(|(_, bytes)| bytes.clone()).collect();
    let pieces: Vec<u8> = payload.chunks(PIECE).flat_map(Sha1::digest).collect();
    let mut info = String::from("d");
    if files.len() > 1 {
        info += "5:filesl";
        for (path, bytes) in &files {
            let parts: String = path.split('/').map(text).collect();
            info += &format!("d6:lengthi{}e4:pathl{parts}ee", bytes.len());
        }
        info += "e";
    } else {
        info += &format!("6:lengthi{}e", payload.len());
    }
    info += &format!(
        "4:name{}12:piece lengthi{PIECE}e6:pieces{}:",
        text(name),
        pieces.len()
    );
    let mut info = info.into_bytes();
    info.extend(pieces);
    info.extend(format!("{extra}e").into_bytes());
    let mut file = format!("d8:announce{}4:info", text(tracker)).into_bytes();
    file.extend(&info);
    file.push(b'e');
    Sample {
        hash: hex::encode(Sha1::digest(&info)),
        file,
        files,
        tracker: tracker.to_string(),
    }
}

impl Sample {
    /// Writes the .torrent file.
    fn save(&self, folder: &Path) -> PathBuf {
        let path = folder.join(format!("{}.torrent", &self.hash[..8]));
        fs::write(&path, &self.file).unwrap();
        path
    }

    fn write_payload(&self, root: &Path) {
        for (path, bytes) in &self.files {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
    }

    fn magnet(&self) -> String {
        let tracker = urlencoding::encode(&self.tracker);
        format!(
            "magnet:?xt=urn:btih:{}&dn=Sample%20Link&tr={tracker}",
            self.hash
        )
    }
}

/// Remembers who announced which torrent and tells the others.
fn start_tracker() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/announce", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let mut swarms: BTreeMap<String, BTreeSet<u16>> = BTreeMap::new();
        for stream in listener.incoming() {
            let _ = answer_announce(stream.unwrap(), &mut swarms);
        }
    });
    url
}

fn answer_announce(
    mut stream: TcpStream,
    swarms: &mut BTreeMap<String, BTreeSet<u16>>,
) -> Option<()> {
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    let mut request = Vec::new();
    let mut chunk = [0; 2048];
    while !request.windows(4).any(|end| end == b"\r\n\r\n") {
        let read = stream.read(&mut chunk).ok().filter(|read| *read > 0)?;
        request.extend_from_slice(&chunk[..read]);
    }
    let request = String::from_utf8_lossy(&request).into_owned();
    let query = request
        .split_whitespace()
        .nth(1)?
        .split_once('?')?
        .1
        .to_string();
    let field = |name: &str| {
        let mut fields = query.split('&').filter_map(|field| field.split_once('='));
        fields
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.to_string())
    };
    let port: u16 = field("port")?.parse().ok()?;
    let swarm = swarms.entry(field("info_hash")?).or_default();
    if field("event").as_deref() == Some("stopped") {
        swarm.remove(&port);
    } else {
        swarm.insert(port);
    }
    let others = swarm.iter().filter(|other| **other != port);
    let peers: Vec<u8> = others
        .flat_map(|other| [127, 0, 0, 1, (other >> 8) as u8, *other as u8])
        .collect();
    let mut body = format!("d8:intervali2e12:min intervali1e5:peers{}:", peers.len()).into_bytes();
    body.extend(peers);
    body.push(b'e');
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).ok()?;
    stream.write_all(&body).ok()
}

/// A stranger who offers nothing but metadata, the way a real peer would.
fn start_metadata_peer(sample: &Sample) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let hash = hex::decode(&sample.hash).unwrap();
    let start = sample
        .file
        .windows(6)
        .position(|part| part == b"4:info")
        .unwrap()
        + 6;
    let info = sample.file[start..sample.file.len() - 1].to_vec();
    let announce = format!(
        "GET /announce?info_hash={}&port={port} HTTP/1.1\r\n\r\n",
        urlencoding::encode_binary(&hash)
    );
    let tracker = sample.tracker.trim_start_matches("http://");
    let mut stream = TcpStream::connect(tracker.split('/').next().unwrap()).unwrap();
    stream.write_all(announce.as_bytes()).unwrap();
    stream.read_to_end(&mut Vec::new()).unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let (hash, info) = (hash.clone(), info.clone());
            std::thread::spawn(move || serve_metadata(stream.unwrap(), &hash, &info));
        }
    });
}

fn serve_metadata(mut stream: TcpStream, hash: &[u8], info: &[u8]) -> Option<()> {
    let mut hello = [0; 68];
    stream.read_exact(&mut hello).ok()?;
    let mut answer = b"\x13BitTorrent protocol\0\0\0\0\0\x10\0\0".to_vec();
    answer.extend(hash);
    answer.extend(b"-XX0001-abcdefghijkl");
    stream.write_all(&answer).ok()?;
    let mut extended = |id: u8, body: &[u8]| {
        let mut message = (body.len() as u32 + 2).to_be_bytes().to_vec();
        message.extend([20, id]);
        message.extend(body);
        stream.write_all(&message).ok()?;
        stream.try_clone().ok()
    };
    let offer = format!("d1:md11:ut_metadatai1ee13:metadata_sizei{}ee", info.len());
    let mut stream = extended(0, offer.as_bytes())?;
    let mut their_id = 0;
    loop {
        let mut length = [0; 4];
        stream.read_exact(&mut length).ok()?;
        let mut message = vec![0; u32::from_be_bytes(length) as usize];
        stream.read_exact(&mut message).ok()?;
        match message.get(..2) {
            Some([20, 0]) => {
                let text = String::from_utf8_lossy(&message).into_owned();
                let id = text.split_once("11:ut_metadatai")?.1.split('e').next()?;
                their_id = id.parse().ok()?;
            }
            Some([20, 1]) => {
                let head = format!("d8:msg_typei1e5:piecei0e10:total_sizei{}ee", info.len());
                extended(their_id, &[head.as_bytes(), info].concat())?;
            }
            _ => {}
        }
    }
}

// ------------------------------------------------------------------- helpers

struct Place {
    dir: TempDir,
}

impl Place {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn folder(&self, name: &str) -> PathBuf {
        // Resolved, because macOS temporary folders sit behind a symlink.
        let path = self.dir.path().canonicalize().unwrap().join(name);
        fs::create_dir_all(&path).unwrap();
        path
    }
}

fn add_file(path: &Path, folder: &Path, subfolder: Option<&str>, skip: &[usize]) -> Value {
    json!({
        "type": "add",
        "source": { "file": path },
        "folder": folder,
        "subfolder": subfolder,
        "skip": skip,
    })
}

fn on(kind: &str, hash: &str) -> Value {
    json!({ "type": kind, "hash": hash })
}

/// An engine that already has the whole payload and offers it.
fn start_seeder(place: &Place, sample: &Sample) -> Engine {
    let shared = place.folder("shared");
    sample.write_payload(&shared);
    let mut engine = Engine::start(&place.folder("seeder"), &shared);
    engine
        .act(add_file(
            &sample.save(&place.folder("torrents")),
            &shared,
            None,
            &[],
        ))
        .unwrap();
    engine.wait_phase(&sample.hash, "seeding");
    engine
}

fn bits(encoded: &Value) -> Vec<bool> {
    let bytes = BASE64.decode(encoded.as_str().unwrap().as_bytes()).unwrap();
    bytes
        .iter()
        .flat_map(|byte| (0..8).map(move |bit| byte & (0x80 >> bit) != 0))
        .collect()
}

fn count(encoded: &Value) -> usize {
    bits(encoded).into_iter().filter(|bit| *bit).count()
}

fn all_files(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.path().is_dir() {
            found.extend(all_files(&entry.path()));
        } else {
            found.push(entry.path());
        }
    }
    found.sort();
    found
}

// --------------------------------------------------------------------- tests

#[test]
fn a_file_travels_between_two_engines() {
    let place = Place::new();
    let sample = sample(
        "sample-alpha.bin",
        &[("sample-alpha.bin", 4_000_000)],
        &start_tracker(),
        "",
    );
    let pieces = 4_000_000usize.div_ceil(PIECE);
    let hash = &sample.hash;
    let mut seeder = start_seeder(&place, &sample);
    seeder.act(on("focus", hash)).unwrap();

    let downloads = place.folder("downloads");
    let mut leecher = Engine::start(&place.folder("leecher"), &downloads);
    // Slow enough to watch, which also shows that limits count bytes.
    leecher
        .act(json!({ "type": "updateSettings", "patch": { "downloadLimit": 600_000 } }))
        .unwrap();
    let started = Instant::now();
    let added = leecher
        .act(add_file(
            &sample.save(&place.folder("torrents")),
            &downloads,
            None,
            &[],
        ))
        .unwrap();
    assert_eq!(
        added,
        json!({ "type": "added", "value": { "hash": hash, "duplicate": false } })
    );
    leecher.act(on("focus", hash)).unwrap();

    let halfway = leecher.wait("half the pieces", EVENTUALLY, |view| {
        view["focus"]["have"].is_string() && count(&view["focus"]["have"]) > pieces / 2
    });
    let shown = torrent(&halfway, hash);
    assert_eq!(shown["phase"], "downloading");
    // Two, when both happened to call each other.
    assert!(shown["peers"].as_u64() >= Some(1));
    assert_eq!(shown["size"], 4_000_000);
    assert!(shown["downloadSpeed"].as_u64().unwrap() > 0);
    assert!(shown["eta"].as_u64().unwrap() < 60);
    assert_eq!(halfway["focus"]["pieceCount"], pieces);
    assert_eq!(halfway["focus"]["pieceLength"], PIECE);
    assert_eq!(
        count(&halfway["focus"]["unavailable"]),
        0,
        "the seeder has everything"
    );
    let peer = &halfway["focus"]["peers"][0];
    assert!(
        peer["client"].as_str().unwrap().starts_with("Superseedr "),
        "{peer}"
    );
    assert!(
        peer["address"].as_str().unwrap().starts_with("127.0.0.1:"),
        "{peer}"
    );
    assert_eq!(peer["progress"], 1.0);
    let done = halfway["focus"]["files"][0]["done"].as_u64().unwrap();
    assert_eq!(done, shown["downloaded"].as_u64().unwrap());
    assert!((shown["progress"].as_f64().unwrap() - done as f64 / 4_000_000.0).abs() < 1e-9);

    let finished = leecher.wait_phase(hash, "seeding");
    assert!(
        started.elapsed() > Duration::from_secs(3),
        "the limit was ignored"
    );
    let shown = torrent(&finished, hash);
    let landed = downloads.join("sample-alpha.bin");
    assert_eq!(shown["progress"], 1.0);
    assert_eq!(shown["downloaded"], 4_000_000);
    assert_eq!(shown["location"], json!(landed));
    assert_eq!(fs::read(&landed).unwrap(), sample.files[0].1);

    // The pieces filled in step by step, and never went backwards.
    let views = leecher.views.lock().unwrap();
    let focused = || {
        views
            .iter()
            .map(|view| &view["focus"])
            .filter(|focus| focus["have"].is_string())
    };
    let steps: Vec<_> = focused().map(|focus| count(&focus["have"])).collect();
    assert!(steps.is_sorted(), "{steps:?}");
    assert_eq!(steps.last(), Some(&pieces));
    let between: BTreeSet<_> = steps
        .iter()
        .filter(|have| **have > 0 && **have < pieces)
        .collect();
    assert!(between.len() >= 3, "{steps:?}");
    assert!(focused().any(|focus| count(&focus["arriving"]) > 0));
    drop(views);

    let given = seeder.wait("the upload total", SOON, |view| {
        torrent(view, hash)["uploaded"].as_u64() >= Some(4_000_000)
    });
    assert_eq!(
        given["network"]["reachable"], false,
        "loopback is not the outside"
    );
    assert_eq!(leecher.stop(), None);
    assert_eq!(seeder.stop(), None);
}

#[test]
fn a_magnet_is_previewed_then_added_without_one_file() {
    let place = Place::new();
    // Whole pieces per file, so the skipped one shares none with the others.
    let files = [
        ("first.bin", PIECE * 20),
        ("extra/second.bin", PIECE * 10),
        ("third.bin", PIECE * 5 + 99),
    ];
    let sample = sample("Sample Collection", &files, &start_tracker(), "");
    let hash = &sample.hash;
    let seeder = start_seeder(&place, &sample);

    let home = place.folder("leecher");
    let downloads = place.folder("downloads");
    let mut leecher = Engine::start(&home, &downloads);
    let reply = leecher
        .act(json!({ "type": "previewMagnet", "link": sample.magnet() }))
        .unwrap();
    assert_eq!(reply["value"]["hash"], json!(hash));
    assert_eq!(reply["value"]["ready"], false);
    assert_eq!(reply["value"]["name"], "Sample Link");

    let view = leecher.wait("the file list", EVENTUALLY, |view| {
        view["preview"]["ready"] == true
    });
    let preview = &view["preview"];
    assert_eq!(preview["name"], "Sample Collection");
    assert_eq!(preview["duplicate"], false);
    assert_eq!(preview["size"], PIECE * 35 + 99);
    assert_eq!(
        preview["files"][1],
        json!({ "index": 1, "path": "extra/second.bin", "size": PIECE * 10 })
    );
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(
        leecher.view()["torrents"],
        json!([]),
        "a preview is not in the list"
    );
    assert_eq!(all_files(&downloads), Vec::<PathBuf>::new());
    assert!(
        mentions(&home, hash).is_empty(),
        "{:?}",
        mentions(&home, hash)
    );

    let added = leecher
        .act(json!({
            "type": "add",
            "source": { "magnet": sample.magnet() },
            "folder": downloads,
            "subfolder": "Chosen Name",
            "skip": [1],
        }))
        .unwrap();
    assert_eq!(added["value"]["duplicate"], false);
    let view = leecher.view();
    assert_eq!(view["preview"], Value::Null);
    assert_eq!(view["torrents"].as_array().unwrap().len(), 1);

    let view = leecher.wait_phase(hash, "seeding");
    let shown = torrent(&view, hash);
    let root = downloads.join("Chosen Name");
    assert_eq!(shown["size"], PIECE * 25 + 99);
    assert_eq!(shown["progress"], 1.0);
    assert_eq!(shown["fileCount"], 3);
    assert_eq!(shown["location"], json!(root));
    assert_eq!(
        all_files(&root),
        [root.join("first.bin"), root.join("third.bin")]
    );
    assert_eq!(fs::read(root.join("first.bin")).unwrap(), sample.files[0].1);
    assert_eq!(fs::read(root.join("third.bin")).unwrap(), sample.files[2].1);
    assert_eq!(leecher.stop(), None);

    // Nobody else is there now, so the file list has to come from our own disk.
    assert_eq!(seeder.stop(), None);
    let mut leecher = Engine::start(&home, &downloads);
    leecher.act(on("focus", hash)).unwrap();
    let view = leecher.wait_phase(hash, "seeding");
    let shown = torrent(&view, hash);
    assert_eq!(shown["name"], "Sample Collection");
    assert_eq!(shown["downloaded"], PIECE * 25 + 99);
    assert_eq!(count(&view["focus"]["have"]), 26);
    let skipped = &view["focus"]["files"][1];
    assert_eq!(skipped["priority"], "skip");
    assert_eq!(skipped["done"], 0);
    assert_eq!(skipped["location"], Value::Null);
    assert!(!root.join("extra/second.bin").exists());

    // Choosing the skipped file after all wakes a finished torrent up.
    leecher
        .act(json!({ "type": "setPriority", "hash": hash, "files": [1], "priority": "normal" }))
        .unwrap();
    let view = leecher.wait_phase(hash, "downloading");
    assert_eq!(torrent(&view, hash)["size"], PIECE * 35 + 99);
    let seeder = Engine::start(&place.folder("seeder"), &place.folder("shared"));
    leecher.wait_phase(hash, "seeding");
    assert_eq!(
        fs::read(root.join("extra/second.bin")).unwrap(),
        sample.files[1].1
    );
    assert_eq!(leecher.stop(), None);
    assert_eq!(seeder.stop(), None);
}

/// Files below `home` that contain the hash in their name or text.
fn mentions(home: &Path, hash: &str) -> Vec<PathBuf> {
    let raw = hex::decode(hash).unwrap();
    all_files(home)
        .into_iter()
        .filter(|path| {
            let bytes = fs::read(path).unwrap_or_default();
            path.to_string_lossy().contains(hash)
                || bytes.windows(40).any(|part| part == hash.as_bytes())
                || bytes.windows(20).any(|part| part == raw)
        })
        .collect()
}

#[test]
fn a_preview_leaves_nothing_behind_and_never_touches_the_list() {
    let place = Place::new();
    let tracker = start_tracker();
    let sample = sample(
        "sample-beta.bin",
        &[("sample-beta.bin", 300_000)],
        &tracker,
        "",
    );
    let hash = &sample.hash;
    let seeder = start_seeder(&place, &sample);

    let home = place.folder("home");
    let downloads = place.folder("downloads");
    let mut engine = Engine::start(&home, &downloads);
    let preview = json!({ "type": "previewMagnet", "link": sample.magnet() });
    engine.act(preview.clone()).unwrap();
    engine.wait("the file list", EVENTUALLY, |view| {
        view["preview"]["ready"] == true
    });
    engine.act(json!({ "type": "cancelPreview" })).unwrap();
    assert_eq!(engine.view()["preview"], Value::Null);
    std::thread::sleep(Duration::from_secs(4));
    assert!(
        mentions(&home, hash).is_empty(),
        "{:?}",
        mentions(&home, hash)
    );

    // Closing the app in the middle of a preview forgets it as well.
    engine.act(preview.clone()).unwrap();
    engine.wait("the file list", EVENTUALLY, |view| {
        view["preview"]["ready"] == true
    });
    assert_eq!(engine.stop(), None);
    assert!(
        mentions(&home, hash).is_empty(),
        "{:?}",
        mentions(&home, hash)
    );
    let mut engine = Engine::start(&home, &downloads);
    let view = engine.wait("the first view", SOON, |view| view["torrents"].is_array());
    assert_eq!(view["torrents"], json!([]));
    assert_eq!(view["preview"], Value::Null);

    // Previewing something that is already there says so and changes nothing.
    let torrent_file = sample.save(&place.folder("torrents"));
    engine
        .act(add_file(&torrent_file, &downloads, None, &[]))
        .unwrap();
    engine.wait_phase(hash, "seeding");
    engine.act(on("pause", hash)).unwrap();
    engine.wait_phase(hash, "done");
    let before = torrent(&engine.view(), hash).clone();
    for command in [
        json!({ "type": "previewFile", "path": torrent_file }),
        preview,
    ] {
        let reply = engine.act(command).unwrap();
        assert_eq!(reply["value"]["duplicate"], true, "{reply}");
        assert_eq!(reply["value"]["ready"], true, "{reply}");
        assert_eq!(reply["value"]["files"][0]["path"], "sample-beta.bin");
        std::thread::sleep(Duration::from_secs(2));
        engine.act(json!({ "type": "cancelPreview" })).unwrap();
        assert_eq!(torrent(&engine.view(), hash), &before);
    }
    let elsewhere = place.folder("elsewhere");
    let again = engine
        .act(json!({ "type": "add", "source": { "magnet": sample.magnet() }, "folder": elsewhere }))
        .unwrap();
    assert_eq!(again["value"]["duplicate"], true);
    assert_eq!(torrent(&engine.view(), hash), &before);
    assert_eq!(engine.stop(), None);
    assert_eq!(seeder.stop(), None);
}

#[test]
fn pausing_resuming_and_removing() {
    let place = Place::new();
    let files = [("one.bin", 100_000), ("deep/two.bin", 70_000)];
    let sample = sample("Sample Set", &files, &start_tracker(), "");
    let hash = &sample.hash;
    let folder = place.folder("downloads");
    let root = folder.join("Sample Set");
    sample.write_payload(&root);
    fs::write(folder.join("unrelated.txt"), "mine").unwrap();
    let torrent_file = sample.save(&place.folder("torrents"));
    let home = place.folder("home");
    let mut engine = Engine::start(&home, &folder);
    let add = add_file(&torrent_file, &folder, Some("Sample Set"), &[]);

    engine.act(add.clone()).unwrap();
    engine.wait_phase(hash, "seeding");
    engine.act(on("pause", hash)).unwrap();
    // The view that follows a command already shows its effect.
    assert_eq!(torrent(&engine.view(), hash)["phase"], "done");
    assert_eq!(engine.stop(), None);

    let mut engine = Engine::start(&home, &folder);
    let view = engine.wait_phase(hash, "done");
    assert_eq!(torrent(&view, hash)["progress"], 1.0);
    engine.act(on("resume", hash)).unwrap();
    assert_eq!(torrent(&engine.view(), hash)["phase"], "seeding");

    engine
        .act(json!({ "type": "remove", "hash": hash, "deleteFiles": false }))
        .unwrap();
    engine.wait("an empty list", SOON, |view| view["torrents"] == json!([]));
    assert_eq!(all_files(&root).len(), 2, "the files stay");
    assert_eq!(
        engine.act(on("pause", hash)),
        Err("This torrent is no longer in the list.".into())
    );

    engine.act(add).unwrap();
    engine.wait_phase(hash, "seeding");
    engine
        .act(json!({ "type": "remove", "hash": hash, "deleteFiles": true }))
        .unwrap();
    engine.wait("an empty list", SOON, |view| view["torrents"] == json!([]));
    assert!(!root.exists(), "its folder goes too");
    assert_eq!(all_files(&folder), [folder.join("unrelated.txt")]);
    assert_eq!(engine.stop(), None);
    let engine = Engine::start(&home, &folder);
    let view = engine.wait("the first view", SOON, |view| view["torrents"].is_array());
    assert_eq!(view["torrents"], json!([]));
}

#[test]
fn a_partly_chosen_torrent_keeps_its_progress_across_restarts() {
    let place = Place::new();
    let files = [("one.bin", PIECE * 40), ("two.bin", PIECE * 2)];
    let sample = sample("Sample Pair", &files, &start_tracker(), "");
    let hash = &sample.hash;
    let seeder = start_seeder(&place, &sample);
    let home = place.folder("home");
    let folder = place.folder("downloads");
    let mut engine = Engine::start(&home, &folder);
    engine
        .act(json!({ "type": "updateSettings", "patch": { "downloadLimit": 250_000 } }))
        .unwrap();
    let torrent_file = sample.save(&place.folder("torrents"));
    engine
        .act(add_file(&torrent_file, &folder, None, &[1]))
        .unwrap();
    let done = |view: &Value| torrent(view, hash)["downloaded"].as_u64().unwrap_or(0);
    engine.wait("a third of it", EVENTUALLY, |view| {
        done(view) > PIECE as u64 * 13
    });
    engine.act(on("pause", hash)).unwrap();
    let paused = engine.wait_phase(hash, "paused");
    let before = done(&paused);
    assert_eq!(engine.stop(), None);

    let mut engine = Engine::start(&home, &folder);
    let restored = engine.wait_phase(hash, "paused");
    let after = done(&restored);
    assert!(
        after >= before && after < PIECE as u64 * 40,
        "{before} became {after}"
    );
    engine.act(on("resume", hash)).unwrap();
    engine.wait_phase(hash, "seeding");
    assert_eq!(fs::read(folder.join("one.bin")).unwrap(), sample.files[0].1);
    assert_eq!(engine.stop(), None);
    assert_eq!(seeder.stop(), None);
}

#[test]
fn saved_torrents_are_listed_while_they_are_reopened() {
    let place = Place::new();
    let tracker = start_tracker();
    let folder = place.folder("downloads");
    let torrents = place.folder("torrents");
    let home = place.folder("home");
    let mut engine = Engine::start(&home, &folder);
    let samples: Vec<_> = (1..=6)
        .map(|size| {
            let name = format!("sample-{size}.bin");
            sample(&name, &[(name.as_str(), size * 50_000)], &tracker, "")
        })
        .collect();
    for sample in &samples {
        sample.write_payload(&folder);
        engine
            .act(add_file(&sample.save(&torrents), &folder, None, &[]))
            .unwrap();
        engine.wait_phase(&sample.hash, "seeding");
    }
    assert_eq!(engine.stop(), None);

    let mut engine = Engine::start(&home, &folder);
    let view = engine.wait("a launch in progress", SOON, |view| {
        view["restoring"].is_array()
    });
    let listed = view["torrents"].as_array().unwrap();
    assert_eq!(listed.len(), 6, "all of them, from the start");
    let waiting: Vec<_> = listed
        .iter()
        .filter(|one| one["phase"] == "checking")
        .collect();
    let [.., last] = &waiting[..] else {
        panic!("nothing is waiting: {view:#}");
    };
    assert!(last["size"].as_u64() >= Some(50_000), "{last}");
    assert!(last["location"].is_string(), "{last}");

    // A torrent that waits its turn takes commands like any other.
    let hash = last["hash"].as_str().unwrap();
    engine
        .act(json!({ "type": "remove", "hash": hash, "deleteFiles": true }))
        .unwrap();
    let view = engine.wait("the end of the launch", SOON, |view| {
        view["restoring"].is_null() && view["torrents"].as_array().unwrap().len() == 5
    });
    assert_eq!(torrent(&view, hash), &Value::Null);
    assert_eq!(
        all_files(&folder).len(),
        5,
        "its file is gone, the others stay"
    );
    for one in view["torrents"].as_array().unwrap() {
        engine.wait_phase(one["hash"].as_str().unwrap(), "seeding");
    }
    assert_eq!(engine.stop(), None);
}

#[test]
fn deleted_files_are_noticed_and_can_be_fetched_again() {
    let place = Place::new();
    let files = [("one.bin", 90_000), ("two.bin", 90_000)];
    let sample = sample("Sample Duo", &files, &start_tracker(), "");
    let hash = &sample.hash;
    let _seeder = start_seeder(&place, &sample);
    let folder = place.folder("downloads");
    let root = folder.join("Sample Duo");
    sample.write_payload(&root);
    let home = place.folder("home");
    let mut engine = Engine::start(&home, &folder);
    let torrent_file = sample.save(&place.folder("torrents"));
    engine
        .act(add_file(&torrent_file, &folder, Some("Sample Duo"), &[]))
        .unwrap();
    engine.wait_phase(hash, "seeding");

    // Past the check that follows a download, so a later one has to notice.
    std::thread::sleep(Duration::from_secs(8));
    fs::remove_dir_all(&root).unwrap();
    engine.wait_phase(hash, "missing");
    engine.act(on("resume", hash)).unwrap();
    engine.wait_phase(hash, "seeding");
    assert_eq!(fs::read(root.join("two.bin")).unwrap(), sample.files[1].1);
    assert_eq!(engine.view()["torrents"].as_array().unwrap().len(), 1);
    assert_eq!(engine.stop(), None);

    // The disk is not connected at the next launch.
    fs::remove_dir_all(&folder).unwrap();
    let mut engine = Engine::start(&home, &place.folder("cwd"));
    engine.wait_phase(hash, "missing");
    let error = engine.act(on("resume", hash)).unwrap_err();
    assert!(error.ends_with("does not exist."), "{error}");
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(torrent(&engine.view(), hash)["phase"], "missing");
    assert!(!folder.exists(), "nothing was created in its place");
    fs::create_dir(&folder).unwrap();
    engine.act(on("resume", hash)).unwrap();
    engine.wait_phase(hash, "seeding");
    assert_eq!(fs::read(root.join("one.bin")).unwrap(), sample.files[0].1);
}

#[test]
fn a_disk_that_refuses_writes_is_reported() {
    let place = Place::new();
    let sample = sample(
        "sample-delta.bin",
        &[("sample-delta.bin", 400_000)],
        &start_tracker(),
        "",
    );
    let hash = &sample.hash;
    let _seeder = start_seeder(&place, &sample);
    let folder = place.folder("downloads");
    let landing = folder.join("sample-delta.bin");
    let writable = |yes: bool| {
        let mut permissions = fs::metadata(&landing).unwrap().permissions();
        permissions.set_readonly(!yes);
        fs::set_permissions(&landing, permissions).unwrap();
    };
    fs::write(&landing, "").unwrap();
    writable(false);
    let mut engine = Engine::start(&place.folder("home"), &folder);
    engine
        .act(add_file(
            &sample.save(&place.folder("torrents")),
            &folder,
            None,
            &[],
        ))
        .unwrap();
    let view = engine.wait("the error", EVENTUALLY, |view| view["error"].is_string());
    let error = view["error"].as_str().unwrap();
    assert!(
        error.starts_with("Cannot write \"sample-delta.bin\""),
        "{error}"
    );
    engine.act(json!({ "type": "dismissError" })).unwrap();
    assert_eq!(engine.view()["error"], Value::Null);

    writable(true);
    if torrent(&engine.view(), hash)["phase"] == "paused" {
        engine.act(on("resume", hash)).unwrap();
    }
    engine.wait_phase(hash, "seeding");
    assert_eq!(fs::read(&landing).unwrap(), sample.files[0].1);
    assert_eq!(engine.view()["error"], Value::Null);
}

#[test]
fn settings_folders_and_priorities_are_checked() {
    let place = Place::new();
    let home = place.folder("home");
    let folder = place.folder("downloads");
    let other = place.folder("other");
    let mut engine = Engine::start(&home, &folder);
    let first = engine.wait("settings", SOON, |view| {
        view["settings"]["port"].as_u64() > Some(0)
    });
    assert_eq!(
        first["settings"]["downloadFolder"],
        json!(folder),
        "the fallback"
    );
    assert_eq!(first["settings"]["downloadLimit"], 0);
    assert_eq!(first["settings"]["interface"], Value::Null);
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();

    let update = |patch: Value| json!({ "type": "updateSettings", "patch": patch });
    engine
        .act(update(json!({
            "downloadFolder": other,
            "downloadLimit": 1_000_000,
            "uploadLimit": 50_000,
            "port": port,
        })))
        .unwrap();
    let expected = json!({
        "downloadFolder": other,
        "downloadLimit": 1_000_000,
        "uploadLimit": 50_000,
        "port": port,
        "interface": null,
    });
    assert_eq!(engine.view()["settings"], expected);
    engine.wait("the new port", SOON, |view| view["network"]["port"] == port);

    // Taken ports are refused, and the old one stays.
    let taken = TcpListener::bind("0.0.0.0:0").unwrap();
    let error = engine
        .act(update(
            json!({ "port": taken.local_addr().unwrap().port() }),
        ))
        .unwrap_err();
    assert!(error.contains("previous port was kept"), "{error}");
    assert_eq!(engine.view()["settings"], expected);
    assert_eq!(engine.view()["error"], Value::Null, "a reply is enough");
    engine.wait("networking again", SOON, |view| {
        view["network"]["blocked"].is_null() && view["network"]["port"] == port
    });
    assert!(engine.act(update(json!({ "port": 0 }))).is_err());
    let error = engine
        .act(update(json!({ "interface": "nothing9" })))
        .unwrap_err();
    assert_eq!(error, "The network connection nothing9 is not available.");

    let missing = place.folder("other").join("gone");
    let error = engine
        .act(update(json!({ "downloadFolder": missing })))
        .unwrap_err();
    assert!(error.ends_with("does not exist."), "{error}");
    let locked = place.folder("locked");
    let mut permissions = fs::metadata(&locked).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&locked, permissions).unwrap();
    let sample = sample(
        "Sample Trio",
        &[("a", 40_000), ("b", 40_000), ("c", 40_000)],
        "",
        "",
    );
    let hash = &sample.hash;
    let torrent_file = sample.save(&place.folder("torrents"));
    let error = engine
        .act(add_file(&torrent_file, &locked, None, &[]))
        .unwrap_err();
    assert!(error.contains("no permission"), "{error}");
    let error = engine
        .act(add_file(&torrent_file, &missing, None, &[]))
        .unwrap_err();
    assert!(error.ends_with("does not exist."), "{error}");
    for name in ["../up", "a/b", ".."] {
        engine
            .act(add_file(&torrent_file, &folder, Some(name), &[]))
            .unwrap_err();
    }
    let error = engine
        .act(add_file(&torrent_file, &folder, None, &[0, 1, 2]))
        .unwrap_err();
    assert_eq!(error, "Choose at least one file.");
    assert_eq!(engine.view()["torrents"], json!([]));

    // Several files change in one go.
    engine
        .act(add_file(&torrent_file, &folder, None, &[]))
        .unwrap();
    engine.act(on("focus", hash)).unwrap();
    engine.wait_phase(hash, "downloading");
    let set = |files: Value, priority: &str| json!({ "type": "setPriority", "hash": hash, "files": files, "priority": priority });
    engine.act(set(json!([0, 2]), "skip")).unwrap();
    engine.act(set(json!([1]), "high")).unwrap();
    let view = engine.view();
    let priorities: Vec<_> = (0..3)
        .map(|i| &view["focus"]["files"][i]["priority"])
        .collect();
    assert_eq!(priorities, ["skip", "high", "skip"]);
    assert_eq!(torrent(&view, hash)["size"], 40_000);
    assert_eq!(
        engine.act(set(json!([7]), "skip")).unwrap_err(),
        "This torrent has no file number 7."
    );
    // Loose files in a shared folder: the folder is all there is to show.
    assert_eq!(torrent(&view, hash)["location"], json!(folder));

    let interfaces = engine.act(json!({ "type": "listInterfaces" })).unwrap();
    assert_eq!(interfaces["type"], "interfaces");
    assert!(interfaces["value"].is_array());
    assert_eq!(engine.stop(), None);

    let engine = Engine::start(&home, &folder);
    let view = engine.wait("settings", SOON, |view| {
        view["settings"]["port"].as_u64() > Some(0)
    });
    assert_eq!(view["settings"], expected);
}

#[test]
fn everything_stays_inside_home() {
    let place = Place::new();
    let folder = place.folder("downloads");
    let user = place.folder("user");
    let shared = place.folder("shared-config");
    // Each of these would lead the terminal client somewhere else.
    fs::create_dir_all(folder.join("superseedr-config")).unwrap();
    let elsewhere = place.folder("elsewhere");
    let home = place.folder("home");
    write_settings(&home, "");
    let env: &[(&str, &Path)] = &[
        ("HOME", &user),
        ("XDG_CONFIG_HOME", &elsewhere),
        ("XDG_DATA_HOME", &elsewhere),
        ("XDG_STATE_HOME", &elsewhere),
        ("SUPERSEEDR_SHARED_CONFIG_DIR", &shared),
        ("SUPERSEEDR_WATCH_PATH_1", &elsewhere),
        ("SUPERSEEDR_DEFAULT_DOWNLOAD_FOLDER", &elsewhere),
        ("SUPERSEEDR_CLIENT_PORT", Path::new("1")),
    ];
    let sample = sample(
        "sample-gamma.bin",
        &[("sample-gamma.bin", 50_000)],
        &start_tracker(),
        "",
    );
    sample.write_payload(&folder);
    let torrent_file = sample.save(&place.folder("torrents"));
    let mut engine = Engine::start_as_is(&home, &folder, env);
    engine
        .act(add_file(&torrent_file, &folder, None, &[]))
        .unwrap();
    let view = engine.wait_phase(&sample.hash, "seeding");
    assert_ne!(view["settings"]["port"], 1);
    assert_eq!(view["settings"]["downloadFolder"], json!(folder));

    let second = Engine::start_as_is(&home, &folder, env);
    let error = second.end.recv_timeout(SOON).unwrap();
    assert_eq!(error, "Another copy is already running.");
    assert_eq!(torrent(&engine.view(), &sample.hash)["phase"], "seeding");
    assert_eq!(engine.stop(), None);

    for untouched in [&user, &elsewhere, &shared] {
        assert_eq!(fs::read_dir(untouched).unwrap().count(), 0, "{untouched:?}");
    }
    assert_eq!(
        fs::read_dir(folder.join("superseedr-config"))
            .unwrap()
            .count(),
        0
    );
    assert_eq!(all_files(&folder), [folder.join("sample-gamma.bin")]);
    let top: Vec<_> = fs::read_dir(&home)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(top.len(), 3, "config, data and state: {top:?}");
    assert!(home.join("state/backups").exists());
}

#[test]
fn unsafe_and_private_torrents_are_refused() {
    let place = Place::new();
    let folder = place.folder("downloads");
    let torrents = place.folder("torrents");
    let mut engine = Engine::start(&place.folder("home"), &folder);
    let escaping = [("../../outside.bin", 10), ("inside.bin", 10)];
    let cases = [
        sample("Sample Escape", &escaping, "", ""),
        sample("/tmp/sample.bin", &[("x", 10)], "", ""),
        sample("sample-private.bin", &[("x", 10)], "", "7:privatei1e"),
    ];
    for case in &cases {
        let path = case.save(&torrents);
        for command in [
            json!({ "type": "previewFile", "path": path }),
            add_file(&path, &folder, None, &[]),
        ] {
            engine.act(command).unwrap_err();
        }
    }
    let junk = torrents.join("junk.torrent");
    fs::write(&junk, "not a torrent").unwrap();
    let error = engine
        .act(json!({ "type": "previewFile", "path": junk }))
        .unwrap_err();
    assert!(error.ends_with("is not a valid torrent file."), "{error}");
    let error = engine
        .act(json!({ "type": "previewMagnet", "link": "https://example.org" }))
        .unwrap_err();
    assert_eq!(error, "This is not a valid magnet link.");
    assert_eq!(engine.view()["torrents"], json!([]));
    assert_eq!(engine.view()["error"], Value::Null);
    assert_eq!(all_files(&folder), Vec::<PathBuf>::new());
}

#[test]
fn unsafe_metadata_from_a_magnet_is_refused() {
    let place = Place::new();
    let folder = place.folder("downloads/inner");
    let tracker = start_tracker();
    let safe = sample("Sample Safe", &[("a.bin", 9), ("b.bin", 9)], &tracker, "");
    let escaping = [("../../outside.bin", 10), ("inside.bin", 10)];
    let escape = sample("Sample Escape", &escaping, &tracker, "");
    let private = sample("sample-private.bin", &[("x", 10)], &tracker, "7:privatei1e");
    let mut engine = Engine::start(&place.folder("home"), &folder);
    // The stranger is good enough to deliver a harmless torrent.
    start_metadata_peer(&safe);
    engine
        .act(json!({ "type": "previewMagnet", "link": safe.magnet() }))
        .unwrap();
    engine.wait("the file list", SOON, |view| {
        view["preview"]["ready"] == true
    });

    for refused in [&escape, &private] {
        start_metadata_peer(refused);
        let preview = json!({ "type": "previewMagnet", "link": refused.magnet() });
        let add = json!({
            "type": "add", "source": { "magnet": refused.magnet() }, "folder": folder
        });
        for command in [preview, add] {
            engine.act(command).unwrap();
            let view = engine.wait("a refusal", SOON, |view| view["error"].is_string());
            assert!(view["error"]
                .as_str()
                .unwrap()
                .contains("private or not safe"));
            assert_eq!(view["preview"], Value::Null);
            assert_eq!(view["torrents"], json!([]));
            engine.act(json!({ "type": "dismissError" })).unwrap();
        }
    }
    assert_eq!(all_files(&place.folder("downloads")), Vec::<PathBuf>::new());
}
