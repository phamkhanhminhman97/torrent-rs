import { invoke } from "./bridge.js";
import { $, h, icon, setIcon, select, text, openDialog } from "./dom.js";
import { bits } from "./liquid.js";
import { bytes, count, date, duration, percent, speed } from "./format.js";
import { t } from "./i18n.js";
import { kindOf } from "./kinds.js";
import { state, field, selected, isComplete, isStopped, attempt, toast } from "./app.js";

const FIRST_FILES = 400;
// A finished torrent needs no map, so its liquid draws up and leaves the room to the files.
// style.css has the same number.
const COMPACT = 0.34;
const tip = $("#field-tip");
const tabs = ["files", "peers", "info"];
let tab = "files";
let fileRows = null; // { hash, total, nodes }
let shown = null; // decoded pieces of the torrent on screen

const tally = (bitfield, pieces) => {
  let total = 0;
  for (let i = 0; i < pieces; i++) total += (bitfield[i >> 3] >> (7 - (i & 7))) & 1;
  return total;
};

/* What is happening, in one sentence */

function explain(torrent, unavailable) {
  const { phase, peers, eta } = torrent;
  if (phase === "missing") return t.whyMissing;
  if (phase === "checking") return t.whyChecking;
  if (phase === "removing") return t.phase.removing;
  if (phase === "fetchingInfo") return t.whyInfo(peers);
  if (phase === "paused") return t.whyPaused(bytes(Math.max(0, torrent.size - torrent.downloaded)));
  if (phase === "done") return t.doneSize(bytes(torrent.size));
  if (phase === "seeding") return t.doneSize(bytes(torrent.size)) + " " + t.sharing(peers, speed(torrent.uploadSpeed));
  if (!peers) return t.whyNoPeers;
  if (!torrent.downloadSpeed) return unavailable ? t.whyUnavailable(count(unavailable)) : t.whyWaiting(peers);
  const limit = state.view.settings.downloadLimit;
  const parts = [speed(torrent.downloadSpeed)];
  if (eta != null) parts.push(t.left(duration(eta)));
  parts.push(t.helping(peers));
  if (limit && state.view.downloadSpeed > limit * 0.9) parts.push(t.whyLimit(speed(limit)));
  return parts.join(", ");
}

/* Actions */

const actions = {
  pause: { icon: "pause", label: () => t.pause, run: (hash) => attempt("pause", { hash }) },
  resume: { icon: "resume", label: () => t.resume, run: (hash) => attempt("resume", { hash }) },
  stop: { icon: "stop", label: () => t.stopSharing, run: (hash) => attempt("pause", { hash }) },
  share: { icon: "share", label: () => t.share, run: (hash) => attempt("resume", { hash }) },
  retry: { icon: "retry", label: () => t.retry, run: (hash) => attempt("resume", { hash }) },
  reveal: { icon: "reveal", label: () => t.reveal, run: () => revealSelected() },
};
const actionButtons = [$("#main-action"), $("#second-action")].map((node) => {
  node.append(icon("pause"), h("span"));
  return node;
});

function actionsFor(torrent) {
  if (isComplete(torrent)) return ["reveal", torrent.phase === "done" ? "share" : "stop"];
  if (torrent.phase === "missing") return ["retry"];
  return [isStopped(torrent) ? "resume" : "pause", torrent.location ? "reveal" : null];
}

function showActions(torrent) {
  const names = actionsFor(torrent);
  actionButtons.forEach((node, i) => {
    const action = actions[names[i]];
    node.hidden = !action;
    node.disabled = torrent.phase === "removing";
    if (!action) return;
    setIcon(node.firstChild, action.icon);
    text(node.lastChild, action.label());
    // Pausing is a side step. Only what moves the user forward gets the strong button.
    node.classList.toggle("primary", i === 0 && names[0] !== "pause");
    node.onclick = () => action.run(torrent.hash);
  });
  $("#remove").disabled = torrent.phase === "removing";
}

/// Pause or resume, whichever makes sense for the selected torrent.
export function mainAction() {
  const torrent = selected();
  if (torrent) attempt(isStopped(torrent) || torrent.phase === "missing" ? "resume" : "pause", { hash: torrent.hash });
}

async function onDisk(command, path) {
  try {
    await invoke(command, { path });
  } catch (error) {
    toast(t.engineError(String(error)));
  }
}

export function revealSelected() {
  const path = selected()?.location;
  if (path) onDisk("reveal", path);
}

export function confirmRemove() {
  const torrent = selected();
  if (!torrent || torrent.phase === "removing") return;
  const dialog = $("#remove-dialog");
  const note = h("p", {}, t.removeText);
  const go = h("button", { type: "submit", class: "primary" }, t.removeGo);
  const files = h("input", { type: "checkbox", onchange: () => {
    text(note, files.checked ? t.removeFilesText : t.removeText);
    text(go, files.checked ? t.removeGoFiles : t.removeGo);
    go.classList.toggle("destroy", files.checked);
  } });
  const form = h("form", { method: "dialog", onsubmit: async () => {
    if (await attempt("remove", { hash: torrent.hash, deleteFiles: files.checked })) toast(t.removed(torrent.name));
  } },
    h("div", { class: "dialog-head" }, h("h2", { id: "remove-title" }, t.removeTitle(torrent.name)), note),
    torrent.downloaded > 0 && h("div", { class: "dialog-body" }, h("label", { class: "check" }, files, h("span", {}, t.removeFiles(bytes(torrent.downloaded))))),
    h("div", { class: "dialog-foot" }, h("button", { type: "button", autofocus: true, onclick: () => dialog.close() }, t.removeKeep), go),
  );
  dialog.replaceChildren(form);
  openDialog(dialog);
}
$("#remove").onclick = confirmRemove;

/* Files */

const piecesOf = (file, pieceLength) => {
  if (!file.size || !pieceLength) return null;
  return [Math.floor(file.offset / pieceLength), Math.floor((file.offset + file.size - 1) / pieceLength) + 1];
};

function makeFile(hash, file) {
  const cut = file.path.lastIndexOf("/") + 1;
  const name = file.path.slice(cut);
  const amount = h("span", { class: "file-state" });
  const picker = select({
    "aria-label": t.priority(name),
    onchange: () => attempt("setPriority", { hash, files: [file.index], priority: priority.value }),
  }, t.priorities, file.priority);
  const priority = picker.firstChild;
  const open = h("button", { type: "button", class: "round small", "aria-label": t.openFile(name), title: t.open }, icon("open"));
  const node = h("div", { class: "file" }, icon(kindOf(name)),
    h("div", { class: "file-name", title: file.path }, h("span", {}, name), cut > 0 && h("small", {}, file.path.slice(0, cut - 1))),
    amount, picker, open);
  let latest = file;
  const mark = () => field.highlight(piecesOf(latest, shown?.pieceLength));
  node.onpointerenter = mark;
  node.onpointerleave = () => field.highlight(null);
  node.addEventListener("focusin", mark);
  node.addEventListener("focusout", () => field.highlight(null));
  open.onclick = () => onDisk("open_path", latest.location);
  return {
    node,
    update(next, missing) {
      latest = next;
      const skipped = next.priority === "skip";
      const whole = !missing && next.done != null && next.done >= next.size;
      text(amount, skipped ? t.fileSkipped : next.done && !whole && !missing ? `${percent(next.done / next.size)}, ${bytes(next.size)}` : bytes(next.size));
      node.classList.toggle("skipped", skipped);
      node.classList.toggle("whole", whole && !skipped);
      if (document.activeElement !== priority) priority.value = next.priority;
      open.style.visibility = whole && !skipped && next.location ? "" : "hidden";
    },
  };
}

function showFiles(focus, missing) {
  const box = $("#files");
  if (!focus?.files.length) {
    fileRows = null;
    if (box.firstChild?.className !== "note") box.replaceChildren(h("p", { class: "note" }));
    return text(box.firstChild, t.filesWaiting);
  }
  if (fileRows?.hash !== focus.hash || fileRows.total !== focus.files.length) {
    fileRows = { hash: focus.hash, total: focus.files.length, nodes: [] };
    box.replaceChildren();
    box.scrollTop = 0;
    growFiles(focus, FIRST_FILES);
  }
  fileRows.nodes.forEach((row, i) => row.update(focus.files[i], missing));
}

function growFiles(focus, until) {
  const box = $("#files");
  $(".rest", box)?.remove();
  for (let i = fileRows.nodes.length; i < Math.min(until, focus.files.length); i++) {
    const row = makeFile(focus.hash, focus.files[i]);
    row.update(focus.files[i]);
    fileRows.nodes.push(row);
    box.append(row.node);
  }
  const rest = focus.files.length - fileRows.nodes.length;
  if (rest) box.append(h("button", { type: "button", class: "quiet rest", onclick: () => growFiles(state.view.focus, Infinity) }, t.showRest(count(rest))));
}

/* Peers and facts */

function showPeers(torrent, focus) {
  const box = $("#peers");
  const peers = [...(focus?.peers ?? [])].sort((a, b) => b.downloadSpeed + b.uploadSpeed - (a.downloadSpeed + a.uploadSpeed) || b.downloaded - a.downloaded);
  if (!peers.length) return box.replaceChildren(h("p", { class: "note" }, isStopped(torrent) ? t.noPeersPaused : t.noPeersNow));
  box.replaceChildren(h("table", {},
    h("thead", {}, h("tr", {}, [t.peerApp, t.peerHas, t.peerDown, t.peerUp].map((label) => h("th", { scope: "col" }, label)))),
    h("tbody", {}, peers.map((peer) => h("tr", {},
      h("td", {}, peer.client || t.unknownApp, h("small", {}, peer.address)),
      h("td", {}, percent(peer.progress)),
      h("td", {}, peer.downloadSpeed ? speed(peer.downloadSpeed) : "", h("small", {}, bytes(peer.downloaded))),
      h("td", {}, peer.uploadSpeed ? speed(peer.uploadSpeed) : "", h("small", {}, bytes(peer.uploaded))))))));
}

function showInfo(torrent, focus) {
  const copy = h("button", { type: "button", class: "round small", "aria-label": t.copy, title: t.copy, onclick: () => navigator.clipboard.writeText(torrent.hash).then(() => toast(t.copied)) }, icon("copy"));
  const facts = [
    [t.infoFolder, torrent.location ?? ""],
    [t.infoSize, torrent.size ? bytes(torrent.size) : ""],
    [t.infoPieces, focus?.pieceCount ? t.infoPiecesValue(count(focus.pieceCount), bytes(focus.pieceLength)) : ""],
    [t.infoDown, bytes(torrent.downloaded)],
    [t.infoUp, [bytes(torrent.uploaded) + " ", h("small", {}, t.infoUpNote)]],
    [t.infoAdded, torrent.addedAt ? date(torrent.addedAt) : ""],
    [t.infoHash, [torrent.hash, copy]],
  ].filter(([, value]) => value.length);
  // Selecting text here should survive the next tick.
  const key = JSON.stringify([torrent.hash, document.documentElement.lang, torrent.location, torrent.downloaded, torrent.uploaded, focus?.pieceCount]);
  const box = $("#info");
  if (box.dataset.key === key || (box.dataset.hash === torrent.hash && String(getSelection()))) return;
  Object.assign(box.dataset, { key, hash: torrent.hash });
  box.replaceChildren(h("dl", { class: "facts" }, facts.map(([name, value]) => h("div", {}, h("dt", {}, name), h("dd", {}, value)))));
}

function showTab() {
  const segments = $(".segments");
  segments.style.setProperty("--at", tabs.indexOf(tab));
  for (const name of tabs) {
    const button = $("#tab-" + name);
    button.setAttribute("aria-selected", name === tab);
    button.tabIndex = name === tab ? 0 : -1;
    $("#" + name).hidden = name !== tab;
  }
}
for (const name of tabs) {
  const button = $("#tab-" + name);
  button.onclick = () => {
    tab = name;
    showTab();
    showDetail(selected());
  };
  button.onkeydown = (event) => {
    const step = { ArrowRight: 1, ArrowLeft: -1 }[event.key];
    if (!step) return;
    const next = $("#tab-" + tabs[(tabs.indexOf(name) + step + tabs.length) % tabs.length]);
    next.focus();
    next.click();
  };
}
showTab();

/* The pieces */

function showField(torrent, focus, compact) {
  const depth = compact ? COMPACT : 1;
  // Without the files on disk nothing is really here, whatever was downloaded before.
  if (!focus?.pieceCount || torrent.phase === "missing") {
    shown = null;
    field.set({ key: torrent.hash, depth });
    field.canvas.setAttribute("aria-label", torrent.phase === "missing" ? t.phase.missing : t.fieldWaiting);
    return 0;
  }
  shown = {
    key: focus.hash,
    depth,
    pieces: focus.pieceCount,
    pieceLength: focus.pieceLength,
    have: bits(focus.have),
    arriving: bits(focus.arriving),
    unavailable: bits(focus.unavailable),
  };
  field.set(shown);
  const have = tally(shown.have, shown.pieces);
  field.canvas.setAttribute("aria-label", t.fieldLabel(percent(have / shown.pieces), count(have), count(shown.pieces)));
  return tally(shown.unavailable, shown.pieces);
}

// The top of the window is there to drag it, so the pointer is read wherever it is above the drops.
addEventListener("pointermove", (event) => {
  const over = event.target.closest?.("#field, #field-space, .grip");
  const pieces = shown && over ? field.piecesAt(event.clientX, event.clientY) : null;
  tip.hidden = !pieces;
  if (!pieces) return;
  const [from, to] = pieces;
  const first = from * shown.pieceLength, last = to * shown.pieceLength;
  const names = state.view.focus.files.filter((file) => file.size && file.offset < last && file.offset + file.size > first);
  const label = to - from > 1 ? t.tipPieces(count(from + 1), count(to)) : t.tipPiece(count(from + 1));
  text(tip, names.length ? `${label}, ${names[0].path.split("/").at(-1)}${names.length > 1 ? " +" + (names.length - 1) : ""}` : label);
  const x = Math.max(8, Math.min(event.clientX + 14, innerWidth - tip.offsetWidth - 10));
  tip.style.transform = `translate(${x}px, ${event.clientY + 20}px)`;
});
document.documentElement.addEventListener("pointerleave", () => (tip.hidden = true));

/* Everything on the right */

export function showDetail(torrent) {
  const box = $("#detail");
  box.hidden = !torrent;
  if (!torrent) return;
  const focus = state.view.focus?.hash === torrent.hash ? state.view.focus : null;
  const compact = isComplete(torrent) || torrent.phase === "missing";
  box.classList.toggle("compact", compact);
  const unavailable = showField(torrent, focus, compact);
  text($("#percent"), percent(torrent.progress));
  $("#percent").hidden = compact || torrent.phase === "fetchingInfo";
  text($("#name"), torrent.name);
  text($("#status"), explain(torrent, unavailable));

  const legend = $("#legend");
  const entries = [];
  if (shown && tally(shown.arriving, shown.pieces)) entries.push(["arriving", t.legendArriving]);
  if (unavailable) entries.push(["unavailable", t.legendUnavailable]);
  const key = entries.join();
  if (legend.dataset.key !== key) {
    legend.dataset.key = key;
    legend.replaceChildren(...entries.map(([name, label]) => h("li", { class: name }, label)));
  }

  showActions(torrent);
  text($("#tab-files"), t.files(torrent.fileCount ? torrent.fileCount : null));
  text($("#tab-peers"), t.peers(torrent.peers || null));
  if (tab === "files") showFiles(focus, torrent.phase === "missing");
  else if (tab === "peers") showPeers(torrent, focus);
  else showInfo(torrent, focus);
}

export function onLanguage() {
  fileRows = null;
}
