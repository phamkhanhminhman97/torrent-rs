// Stands in for the app when the page is opened in a browser. Never bundled.
// ?scene=empty|restoring|blocked|error|many  &theme=dark  &lang=en  &ask=0

const query = new URLSearchParams(location.search);
const scene = query.get("scene");
const handlers = {};
const MB = 1e6;
const random = (() => {
  let seed = 7;
  return () => (seed = (seed * 16807) % 2147483647) / 2147483647;
})();
const hex = () => Array.from({ length: 40 }, () => Math.floor(random() * 16).toString(16)).join("");

const prefs = {
  theme: query.get("theme") ?? "system",
  language: query.get("lang") ?? "system",
  askEveryTime: query.get("ask") !== "0",
  keepSharing: true,
  notifyDone: true,
  keepAwake: true,
};
const withLanguage = () => ({ ...prefs, resolvedLanguage: prefs.language === "system" ? (navigator.language.startsWith("vi") ? "vi" : "en") : prefs.language });
const settings = { downloadFolder: "/Users/ban/Downloads", downloadLimit: 0, uploadLimit: 0, port: 6681, interface: scene === "blocked" ? "utun7" : null };

function make(name, files, progress, phase, extra = {}) {
  let offset = 0;
  const list = files.map(([path, size], index) => {
    const file = { index, path, size, offset, done: null, priority: "normal", location: `/Users/ban/Downloads/${path}` };
    offset += size;
    return file;
  });
  const pieceLength = Math.max(262144, 2 ** Math.ceil(Math.log2(offset / 1800)));
  const pieces = Math.ceil(offset / pieceLength);
  const have = new Set();
  // Mostly in order with scattered pieces ahead, like a real download.
  for (let i = 0; i < pieces * progress * 0.8; i++) have.add(i);
  while (have.size < Math.floor(pieces * progress)) have.add(Math.floor(random() * pieces));
  if (progress === 1) for (let i = 0; i < pieces; i++) have.add(i);
  return { hash: hex(), name, phase, files: list, size: offset, pieceLength, pieces, have, arriving: new Set(), lost: new Set(), uploaded: 0, rate: 0, peerCount: 0, addedAt: 1798500000, ...extra };
}

const torrents = scene === "empty" || scene === "restoring" ? [] : [
  make("Bản đồ địa hình tỷ lệ 1:50.000", [["ban-do/huong-dan.pdf", 4 * MB], ["ban-do/to-01-mien-bac.tif", 910 * MB], ["ban-do/to-02-mien-trung.tif", 1240 * MB], ["ban-do/to-03-mien-nam.tif", 870 * MB]], 1, "done", { uploaded: 310 * MB }),
  make("giao-trinh-dai-so-tuyen-tinh.zip", [["giao-trinh-dai-so-tuyen-tinh.zip", 184 * MB]], 0.31, "paused"),
  make("Ghi âm tiếng chim rừng", Array.from({ length: 24 }, (_, i) => [`ghi-am/${String(i + 1).padStart(2, "0")}-chim-rung.flac`, (28 + i) * MB]), 1, "seeding", { uploaded: 1420 * MB, peerCount: 3, up: 0.32 * MB }),
  make("so-lieu-thoi-tiet-1990-2025.tar", [["so-lieu-thoi-tiet-1990-2025.tar", 2300 * MB]], 0.88, "downloading", { peerCount: 2, stuck: true }),
  make("Ảnh vệ tinh đồng bằng, bản ghép không mây, độ phân giải đầy đủ", [["anh-ve-tinh/doc-truoc.txt", 0.02 * MB], ["anh-ve-tinh/dong-bang-01.tif", 1480 * MB], ["anh-ve-tinh/dong-bang-02.tif", 1510 * MB], ["anh-ve-tinh/dong-bang-03.tif", 1390 * MB], ["anh-ve-tinh/xem-nhanh.jpg", 12 * MB]], 0.58, "downloading", { peerCount: 14, rate: 6.4 * MB, up: 0.21 * MB }),
];
if (torrents.length) {
  for (let i = 0; i < 40; i++) torrents[3].lost.add(torrents[3].pieces - 60 + i);
  for (const piece of torrents[3].lost) torrents[3].have.delete(piece);
  torrents[4].files[4].priority = "skip";
}
if (scene === "many") {
  torrents.push(make("tap-tin-da-bi-doi-cho.iso", [["tap-tin-da-bi-doi-cho.iso", 700 * MB]], 1, "missing"));
  torrents.push(make("Kiểm tra lại dữ liệu cũ", [["du-lieu-cu.bin", 900 * MB]], 0.42, "checking"));
  torrents.push(make("8f3ac1 (chưa có tên)", [["x", MB]], 0, "fetchingInfo", { peerCount: 1 }));
  torrents.push(make("Nghìn file nhỏ", Array.from({ length: 1200 }, (_, i) => [`nghin-file/thu-muc-${i % 9}/muc-${i}.json`, 0.4 * MB]), 0.2, "downloading", { peerCount: 5, rate: 2 * MB }));
  for (let i = 0; i < 30; i++) torrents.push(make(`Bộ dữ liệu mẫu số ${i + 1}`, [[`mau-${i + 1}.bin`, (100 + i) * MB]], random(), "paused"));
}

const pack = (set, pieces) => {
  const field = new Uint8Array(Math.ceil(pieces / 8));
  for (const i of set) field[i >> 3] |= 128 >> (i & 7);
  let raw = "";
  for (const byte of field) raw += String.fromCharCode(byte);
  return btoa(raw);
};
const CLIENTS = ["qBittorrent 5.1", "Transmission 4.1", "", "libtorrent 2.0", "Deluge 2.2"];

let focus = null;
let preview = null;
let error = scene === "error" ? "Could not write to the download folder: No space left on device" : null;

function look() {
  const seen = torrents.map((one) => {
    const progress = one.phase === "checking" ? 0.42 : one.have.size / one.pieces;
    const running = one.phase === "downloading" && one.rate;
    return {
      hash: one.hash, name: one.name, phase: one.phase, progress, size: one.size, downloaded: Math.min(one.size, one.have.size * one.pieceLength), uploaded: one.uploaded,
      downloadSpeed: running ? Math.round(one.rate * (0.9 + random() * 0.2)) : 0, uploadSpeed: one.up ?? 0,
      eta: running ? (one.size * (1 - progress)) / one.rate : null, peers: one.peerCount, fileCount: one.phase === "fetchingInfo" ? 0 : one.files.length,
      addedAt: one.addedAt, location: one.phase === "missing" ? null : "/Users/ban/Downloads/" + one.name,
      largest: one.phase === "fetchingInfo" ? null : one.files.reduce((a, b) => (b.size > a.size ? b : a)).path,
    };
  });
  const one = torrents.find((torrent) => torrent.hash === focus);
  return {
    restoring: scene === "restoring" ? [3, 12] : null,
    downloadSpeed: seen.reduce((sum, item) => sum + item.downloadSpeed, 0),
    uploadSpeed: seen.reduce((sum, item) => sum + item.uploadSpeed, 0),
    network: { blocked: scene === "blocked" ? "utun4 is not available" : null, reachable: false, port: settings.port },
    settings: { ...settings }, error, torrents: seen, preview,
    focus: one && one.phase !== "fetchingInfo" ? {
      hash: one.hash, pieceCount: one.pieces, pieceLength: one.pieceLength,
      have: pack(one.have, one.pieces), arriving: pack(one.arriving, one.pieces), unavailable: pack(one.lost, one.pieces),
      files: one.files.map((file) => {
        const from = Math.floor(file.offset / one.pieceLength), to = Math.ceil((file.offset + file.size) / one.pieceLength);
        let got = 0;
        for (let i = from; i < to; i++) got += one.have.has(i);
        return { ...file, done: Math.min(file.size, Math.round((got / (to - from)) * file.size)) };
      }),
      peers: Array.from({ length: one.peerCount }, (_, i) => ({
        address: `203.0.113.${i + 10}:${51000 + i}`, client: CLIENTS[i % CLIENTS.length], progress: one.phase === "seeding" ? 0.2 * i : 1 - i * 0.04,
        downloadSpeed: one.rate ? Math.round(one.rate / (i + 2)) : 0, uploadSpeed: Math.round((one.up ?? 0) / (i + 1)), downloaded: (14 - i) * 9 * MB, uploaded: i * 2 * MB,
      })),
    } : null,
  };
}

const send = (name, payload) => (handlers[name] ?? []).forEach((handler) => handler(payload));
const push = () => send("view", look());

setInterval(() => {
  for (const one of torrents) {
    if (one.phase !== "downloading" || !one.rate) continue;
    for (const piece of one.arriving) if (random() > 0.35) one.have.add(piece), one.arriving.delete(piece);
    for (let i = 0; i < one.pieces && one.arriving.size < 14; i++) if (!one.have.has(i) && random() > 0.7) one.arriving.add(i);
    if (one.have.size >= one.pieces) Object.assign(one, { phase: "seeding", rate: 0 });
  }
  if (preview && !preview.ready) {
    preview = { ...preview, peers: preview.peers + 1 };
    if (preview.peers > 4) preview = { ...preview, ready: true, name: "Bản thảo hội thảo mùa thu", size: 486 * MB, files: SAMPLE };
  }
  push();
}, 1000);

const SAMPLE = [["bai-01-mo-dau.mp4", 180], ["bai-02-thuc-hanh.mp4", 210], ["tai-lieu/slide.pdf", 14], ["tai-lieu/ghi-chu-rat-dai-de-thu-cat-chu-trong-danh-sach-file.docx", 2], ["phu-luc/anh-bia.png", 80]]
  .map(([path, size], index) => ({ index, path: "hoi-thao/" + path, size: size * MB }));

const find = (hash) => torrents.find((one) => one.hash === hash);
const commands = {
  previewFile: ({ path }) => {
    if (path.includes("hong")) throw "This file is not a valid torrent";
    preview = { hash: hex(), name: "Bản thảo hội thảo mùa thu", ready: true, duplicate: false, size: 486 * MB, peers: 0, files: SAMPLE };
    return { type: "preview", value: preview };
  },
  previewMagnet: ({ link }) => {
    preview = link.includes("dup") ? { ...look().torrents[0], ready: true, duplicate: true, files: [] } : { hash: hex(), name: "", ready: false, duplicate: false, size: 0, peers: 0, files: [] };
    return { type: "preview", value: preview };
  },
  cancelPreview: () => (preview = null),
  add: ({ skip }) => {
    const one = make(preview?.name || "Torrent mới", (preview?.files.length ? preview.files : SAMPLE).map((file) => [file.path, file.size]), 0, "downloading", { peerCount: 6, rate: 9 * MB, addedAt: Date.now() / 1000 });
    for (const index of skip) one.files[index].priority = "skip";
    torrents.push(one);
    preview = null;
    return { type: "added", value: { hash: one.hash, duplicate: false } };
  },
  pause: ({ hash }) => Object.assign(find(hash), { phase: find(hash).phase === "seeding" ? "done" : "paused", peerCount: 0 }).arriving.clear(),
  resume: ({ hash }) => Object.assign(find(hash), { phase: find(hash).phase === "done" ? "seeding" : "downloading", peerCount: 4, rate: find(hash).phase === "done" ? 0 : 3 * MB }),
  remove: ({ hash }) => torrents.splice(torrents.indexOf(find(hash)), 1),
  setPriority: ({ hash, files, priority }) => files.forEach((index) => (find(hash).files[index].priority = priority)),
  updateSettings: ({ patch }) => Object.assign(settings, patch),
  focus: ({ hash }) => (focus = hash),
  listInterfaces: () => ({ type: "interfaces", value: [{ id: "en0", name: "Wi-Fi", addresses: ["192.168.1.20"] }, { id: "utun4", name: "VPN", addresses: ["10.8.0.2"] }] }),
  dismissError: () => (error = null),
};

const answers = {
  view: look,
  prefs: withLanguage,
  set_prefs: ({ patch }) => (Object.assign(prefs, patch), withLanguage()),
  pick_torrents: () => ["/Users/ban/Downloads/hoi-thao.torrent"],
  pick_folder: () => "/Volumes/O cung ngoai/Phim va tai lieu",
  reveal: ({ path }) => console.info("reveal", path),
  open_path: ({ path }) => console.info("open", path),
  take_intake: () => [],
  act: ({ command: { type, ...fields } }) => {
    console.info("act", type, JSON.stringify(fields));
    const reply = commands[type](fields);
    setTimeout(push);
    return reply?.type ? reply : { type: "done" };
  },
};

export const invoke = async (name, args = {}) => structuredClone(await answers[name](args));
export const listen = async (name, handler) => (handlers[name] ??= []).push(handler);
window.mockSend = send;
