import { invoke, act } from "./bridge.js";
import { $, h, icon, text, openDialog } from "./dom.js";
import { bytes, count } from "./format.js";
import { t } from "./i18n.js";
import { kindOf } from "./kinds.js";
import { state, select, attempt, toast, magnetIn, chooseFiles } from "./app.js";

const dialog = $("#add-dialog");
const waitingLine = []; // sources that arrived while the dialog was busy
let session = null; // { source, preview, folder, subfolder, chosen }

/// source: { file: path } or { magnet: link }. Without one, the dialog asks for it.
export async function openAdd(source) {
  if (source && !state.prefs.askEveryTime) return addNow(source);
  if (session?.source) return source && waitingLine.push(source);
  session = { source: null };
  if (source) await read(source);
  else showAsk();
}

dialog.addEventListener("close", () => {
  if (session?.source && !session.added) act("cancelPreview").catch(() => {});
  session = null;
  dialog.replaceChildren();
  if (waitingLine.length) openAdd(waitingLine.shift());
});

/* Step one: where from */

function showAsk(problem = "", value = "") {
  const field = h("input", { type: "text", id: "magnet", value, placeholder: t.addLinkHint, autocomplete: "off", spellcheck: "false", "aria-describedby": "magnet-problem", autofocus: true });
  const note = h("p", { id: "magnet-problem", class: "problem", role: "alert" }, problem);
  const go = () => {
    const link = magnetIn(field.value);
    if (link) read({ magnet: link });
    else text(note, t.addBadLink);
  };
  field.onpaste = () => setTimeout(() => magnetIn(field.value) && go());
  dialog.replaceChildren(h("form", { onsubmit: (event) => (event.preventDefault(), go()) },
    h("div", { class: "dialog-head" }, h("h2", { id: "add-title" }, t.addTitle)),
    h("div", { class: "dialog-body" },
      h("div", { class: "field" },
        h("label", { for: "magnet" }, t.addLink),
        h("div", { class: "inline" }, field, h("button", { type: "submit" }, t.addRead)),
        note)),
    h("div", { class: "dialog-foot" },
      h("button", { type: "button", onclick: () => dialog.close() }, t.cancel),
      h("button", { type: "button", class: "primary", onclick: () => {
        dialog.close();
        chooseFiles();
      } }, t.chooseFile)),
  ));
  openDialog(dialog);
  field.focus();
}

/* Step two: read the file list */

const preview = (source) =>
  source.file ? act("previewFile", { path: source.file }) : act("previewMagnet", { link: source.magnet });

async function read(source) {
  session = { source };
  const mine = session;
  let reply;
  try {
    reply = await preview(source);
  } catch (error) {
    if (session !== mine) return;
    if (source.magnet) {
      session = { source: null };
      return showAsk(String(error), source.magnet);
    }
    session = null;
    dialog.close();
    return toast(t.engineError(String(error)));
  }
  if (session !== mine) return;
  mine.folder = state.view.settings.downloadFolder ?? "";
  show(reply.value);
}

function show(found) {
  const first = !session.preview?.ready && found.ready;
  session.preview = found;
  if (found.duplicate) return showDuplicate();
  if (!found.ready) return showWaiting();
  if (first) {
    session.chosen = new Set(found.files.map((file) => file.index));
    session.subfolder = found.files.length > 1;
    showFiles();
  }
}

export function onView(view) {
  if (view.preview?.ready) waiting?.(view.preview);
  if (session?.source?.magnet && session.preview && !session.preview.ready && view.preview?.hash === session.preview.hash) show(view.preview);
}

function showDuplicate() {
  const { hash, name } = session.preview;
  dialog.replaceChildren(
    h("div", { class: "dialog-head" }, h("h2", { id: "add-title" }, name), h("p", {}, t.addDuplicate)),
    h("div", { class: "dialog-foot" },
      h("button", { type: "button", onclick: () => dialog.close() }, t.close),
      h("button", { type: "button", class: "primary", autofocus: true, onclick: () => {
        dialog.close();
        select(hash, true);
      } }, t.addShow)));
  openDialog(dialog);
}

function showWaiting() {
  const { name, peers } = session.preview;
  const headline = peers ? t.addAsking(peers) : t.addFinding;
  if (session.waiting) {
    pour(peers);
    return text(session.waiting, headline);
  }
  session.waiting = h("strong", { role: "status" }, headline);
  session.drops = h("div", { class: "drops", "aria-hidden": "true" }, Array.from({ length: DROPS }, () => h("i")));
  dialog.replaceChildren(
    h("div", { class: "dialog-head" }, h("h2", { id: "add-title" }, name || t.addTitle)),
    h("div", { class: "dialog-body waiting" }, session.drops, h("div", {}, session.waiting, h("p", { class: "note" }, t.addFindingNote))),
    h("div", { class: "dialog-foot" },
      h("button", { type: "button", onclick: () => dialog.close() }, t.cancel),
      h("button", { type: "button", onclick: () => add(session.source, session.folder, nameFor(session.preview), []) }, t.addWithoutList)));
  openDialog(dialog);
  pour(peers);
}

const DROPS = 14;

/// One full drop for every person asked.
function pour(peers) {
  [...session.drops.children].forEach((drop, i) => drop.classList.toggle("full", i < peers));
}

/* Step three: choose files and a place */

/// The folder every file sits in, with its slash. It says nothing about any one file.
function sharedFolder(files) {
  const root = files[0].path.slice(0, files[0].path.indexOf("/") + 1);
  return files.every((file) => file.path.startsWith(root)) ? root : "";
}

function folderLine(path) {
  // The end of a path says more than its start, so that is what stays visible.
  return h("span", { class: "path", title: path }, "\u200e" + path);
}

function showFiles() {
  const { preview: found, chosen } = session;
  const several = found.files.length > 1;
  const root = sharedFolder(found.files);
  const heading = h("span");
  const start = h("button", { type: "submit", class: "primary" });
  const all = h("button", { type: "button", class: "quiet" });
  const boxes = [];
  const update = () => {
    const size = found.files.reduce((sum, file) => sum + (chosen.has(file.index) ? file.size : 0), 0);
    text(heading, t.addFiles(count(chosen.size), count(found.files.length)));
    text(all, chosen.size === found.files.length ? t.addNone : t.addAll);
    text(start, chosen.size ? t.addStart(bytes(size)) : t.addNothing);
    start.disabled = !chosen.size;
  };
  all.onclick = () => {
    const on = chosen.size < found.files.length;
    for (const [file, box] of boxes) {
      box.checked = on;
      on ? chosen.add(file.index) : chosen.delete(file.index);
    }
    update();
  };
  const place = h("div", { class: "inline" }, folderLine(session.folder), h("button", { type: "button", onclick: async () => {
    const picked = await invoke("pick_folder", { current: session.folder || null });
    if (!picked || !session) return;
    session.folder = picked;
    place.firstChild.replaceWith(folderLine(picked));
  } }, t.addChange));

  dialog.replaceChildren(h("form", { onsubmit: (event) => {
    event.preventDefault();
    const skip = found.files.filter((file) => !chosen.has(file.index)).map((file) => file.index);
    add(session.source, session.folder, session.subfolder ? nameFor(found) : null, skip);
  } },
    h("div", { class: "dialog-head" }, h("h2", { id: "add-title" }, found.name), h("p", {}, bytes(found.size))),
    h("div", { class: "dialog-body" },
      several && h("div", { class: "field" },
        h("div", { class: "inline" }, heading, all),
        h("div", { class: "pick" }, found.files.map((file) => {
          const box = h("input", { type: "checkbox", checked: true, onchange: () => {
            box.checked ? chosen.add(file.index) : chosen.delete(file.index);
            update();
          } });
          boxes.push([file, box]);
          return h("label", { title: file.path }, box, icon(kindOf(file.path)), h("span", {}, file.path.slice(root.length)), h("small", {}, bytes(file.size)));
        }))),
      h("div", { class: "field" }, h("span", {}, t.addTo), place),
      several && h("label", { class: "check" },
        h("input", { type: "checkbox", checked: true, onchange: (event) => (session.subfolder = event.target.checked) }),
        h("span", {}, t.addSubfolder(nameFor(found))))),
    h("div", { class: "dialog-foot" }, h("button", { type: "button", onclick: () => dialog.close() }, t.cancel), start)));
  update();
  openDialog(dialog);
  start.focus();
}

/* Adding */

/// A torrent's name made safe to use as a folder name.
function nameFor({ name, hash }) {
  const safe = name.replace(/[/:\\\0]/g, "-").replace(/^\.+/, "").trim().slice(0, 120);
  return safe || "Torrent " + hash.slice(0, 8);
}

async function add(source, folder, subfolder, skip) {
  const { name } = session.preview;
  const reply = await attempt("add", { source: source.file ? { file: source.file } : { magnet: source.magnet }, folder, subfolder, skip });
  if (!reply) return;
  if (session) session.added = true;
  dialog.close();
  done(reply, name);
}

function done(reply, name) {
  const { hash, duplicate } = reply.value;
  toast(duplicate ? t.addedAlready(name) : t.added(name));
  select(hash);
}

const PATIENCE = 20000;
let waiting = null; // takes the file list of a magnet that is added without asking
let line = Promise.resolve();

/// Adds everything to the usual folder without asking, one after the other.
const addNow = (source) => (line = line.then(() => addOne(source)));

async function addOne(source) {
  const reply = await attempt(source.file ? "previewFile" : "previewMagnet", source.file ? { path: source.file } : { link: source.magnet });
  if (!reply) return;
  let found = reply.value;
  if (found.duplicate) return done({ value: found }, found.name);
  if (!found.ready) {
    // The folder is named after the torrent, and only the file list tells its name.
    toast(t.addFinding);
    const list = await new Promise((resolve) => {
      waiting = (preview) => preview.hash === found.hash && resolve(preview);
      setTimeout(resolve, PATIENCE);
    });
    waiting = null;
    found = list ?? found;
  }
  const added = await attempt("add", {
    source: source.file ? { file: source.file } : { magnet: source.magnet },
    folder: state.view.settings.downloadFolder,
    // Files that are still unknown get a folder, to be safe.
    subfolder: !found.ready || found.files.length > 1 ? nameFor(found) : null,
    skip: [],
  });
  if (added) done(added, found.name);
}
