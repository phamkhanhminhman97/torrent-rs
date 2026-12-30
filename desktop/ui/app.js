import { invoke, listen, act } from "./bridge.js";
import { $, h, icon, setIcon, text } from "./dom.js";
import { count, percent, speed, duration } from "./format.js";
import { t, setLanguage } from "./i18n.js";
import { kindOf } from "./kinds.js";
import { Liquid } from "./liquid.js";
import { openAdd, onView as addOnView } from "./add.js";
import { showDetail, onLanguage as detailOnLanguage, mainAction, confirmRemove, revealSelected } from "./detail.js";
import { openSettings, limitLines, onView as settingsOnView } from "./settings.js";

export const state = { view: null, prefs: null, selected: null, query: "" };
export const field = new Liquid($("#field"));

export const isComplete = (torrent) => ["seeding", "done"].includes(torrent.phase);
export const isStopped = (torrent) => ["paused", "done"].includes(torrent.phase);
export const selected = () => state.view?.torrents.find((one) => one.hash === state.selected);

const narrow = matchMedia("(max-width: 719px)");
const darkSystem = matchMedia("(prefers-color-scheme: dark)");
const stillness = matchMedia("(prefers-reduced-motion: reduce)");
const list = $("#torrents");
const main = $("main");
let stopped = null;

/* Messages */

let toastTimer;
export function toast(message, action) {
  const node = $("#toast");
  text($("p", node), message);
  const button = $("button", node);
  button.hidden = !action;
  if (action) {
    text(button, action.label);
    button.onclick = () => {
      node.hidden = true;
      action.run();
    };
  }
  node.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (node.hidden = true), action ? 8000 : 5000);
}

/// Runs an engine command and tells the user when it fails.
export async function attempt(type, fields) {
  try {
    return await act(type, fields);
  } catch (error) {
    toast(t.engineError(String(error)));
    return null;
  }
}

function showBanner() {
  const { network, error, settings } = state.view ?? {};
  const banner = $("#banner");
  const message = stopped != null ? t.engineStopped(stopped)
    : network?.blocked ? (settings.interface ? t.blockedInterface(settings.interface) : t.blocked(network.blocked))
    : error ? t.engineError(error) : "";
  banner.hidden = !message;
  if (!message) return;
  text($("p", banner), message);
  const button = $("button", banner);
  button.hidden = stopped != null;
  text(button, network?.blocked ? t.settings : t.dismiss);
  button.onclick = () => (network?.blocked ? openSettings() : attempt("dismissError"));
}

/* List */

const GROUPS = ["attention", "active", "paused", "complete"];
const groupOf = (torrent) => (torrent.phase === "missing" ? "attention" : isComplete(torrent) ? "complete" : isStopped(torrent) ? "paused" : "active");
const rows = new Map();
const groups = Object.fromEntries(GROUPS.map((name) => {
  const title = h("h2");
  const all = h("button", { type: "button", class: "quiet", hidden: true });
  const items = h("ul");
  const box = h("section", { hidden: true }, h("header", {}, title, all), items);
  list.append(box);
  return [name, { box, title, all, items }];
}));

function rowText(torrent) {
  const { phase } = torrent;
  if (phase === "downloading") {
    if (!torrent.peers) return t.rowSearching;
    if (!torrent.downloadSpeed) return t.rowWaiting;
    return torrent.eta != null ? t.left(duration(torrent.eta)) : t.phase.downloading;
  }
  if (phase === "seeding" && torrent.uploadSpeed) return t.rowSeeding(speed(torrent.uploadSpeed));
  return t.phase[phase];
}

const hidesProgress = (torrent) => ["fetchingInfo", "missing"].includes(torrent.phase);

function makeRow(hash) {
  const kind = icon("drop");
  const jar = h("span", { class: "jar" }, kind);
  const name = h("strong");
  const status = h("span");
  const amount = h("b");
  const button = h("button", { type: "button", class: "row", onclick: () => select(hash, true) },
    jar, h("span", { class: "row-text" }, name, h("span", { class: "row-line" }, status, amount)));
  return {
    item: h("li", {}, button), button,
    update(torrent) {
      setIcon(kind, kindOf(torrent.largest ?? torrent.name));
      const level = hidesProgress(torrent) ? 0 : torrent.progress;
      jar.style.setProperty("--level", level.toFixed(3));
      jar.classList.toggle("deep", level > 0.5);
      text(name, torrent.name);
      name.title = torrent.name;
      text(status, rowText(torrent));
      text(amount, isComplete(torrent) || hidesProgress(torrent) ? "" : percent(torrent.progress));
      const current = hash === state.selected;
      button.setAttribute("aria-current", current);
      button.tabIndex = current ? 0 : -1;
      button.classList.toggle("bad", torrent.phase === "missing");
    },
  };
}

let order = "";
function showList() {
  const { torrents } = state.view;
  const alive = new Set(torrents.map((one) => one.hash));
  for (const [hash, row] of rows) {
    if (alive.has(hash)) continue;
    row.item.remove();
    rows.delete(hash);
  }
  // Newest on top within each group.
  const shown = torrents.filter((one) => one.name.toLocaleLowerCase().includes(state.query)).reverse();
  const next = shown.map((one) => groupOf(one) + one.hash).join();
  const moved = next !== order;
  order = next;
  const before = new Map();
  if (moved) for (const [hash, row] of rows) if (row.item.isConnected) before.set(hash, row.item.getBoundingClientRect().top);

  for (const name of GROUPS) {
    const { box, title, items } = groups[name];
    const members = shown.filter((one) => groupOf(one) === name);
    box.hidden = !members.length;
    text(title, t.groups[name]);
    if (moved) {
      items.replaceChildren(...members.map((one) => {
        if (!rows.has(one.hash)) rows.set(one.hash, makeRow(one.hash));
        return rows.get(one.hash).item;
      }));
    }
    for (const one of members) rows.get(one.hash).update(one);
  }
  if (moved && !stillness.matches) {
    for (const [hash, top] of before) {
      const { item } = rows.get(hash) ?? {};
      const shift = item?.isConnected ? top - item.getBoundingClientRect().top : 0;
      if (shift) item.animate([{ translate: `0 ${shift}px` }, { translate: "0 0" }], { duration: 420, easing: "cubic-bezier(.2, .9, .25, 1)" });
    }
  }
  if (shown.length && !shown.some((one) => one.hash === state.selected)) list.querySelector(".row").tabIndex = 0;

  const empty = $("#no-match");
  empty.hidden = shown.length > 0;
  text(empty, t.noMatch($("#search").value.trim()));

  for (const [name, type, label] of [["active", "pause", t.pauseAll], ["paused", "resume", t.resumeAll]]) {
    const { all } = groups[name];
    const members = torrents.filter((one) => groupOf(one) === name);
    all.hidden = members.length < 2;
    text(all, label);
    all.onclick = () => members.forEach((one) => attempt(type, { hash: one.hash }));
  }
}

export function select(hash, openPane = false) {
  if (hash !== state.selected) {
    state.selected = hash;
    act("focus", { hash }).catch(() => {});
  }
  if (openPane) main.dataset.pane = "detail";
  if (state.view) draw();
}

list.addEventListener("keydown", (event) => {
  const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
  if (!step || !document.activeElement.matches(".row")) return;
  event.preventDefault();
  const buttons = [...list.querySelectorAll(".row")];
  const next = buttons[buttons.indexOf(document.activeElement) + step];
  if (!next) return;
  next.focus();
  if (!narrow.matches) next.click();
});

/* The whole page */

/// An arrow of drops, pointing where a file should land. x and y count drops from the middle.
const ARROW = {
  key: "empty",
  side: 19,
  shape: (x, y) => {
    y += 5;
    if ((x / 19) ** 2 + ((y - 13.5) / 6.2) ** 2 < 1) return null; // the words go here
    const shaft = Math.max(Math.abs(x) - 2, Math.abs(y + 3) - 4);
    const head = Math.max((Math.abs(x) + y - 7) * 0.72, -y);
    return Math.min(1, Math.max(0, 1 - Math.min(shaft, head) * 1.8));
  },
};

function draw() {
  const { view } = state;
  const { torrents, restoring } = view;
  const empty = !torrents.length;
  document.body.classList.toggle("is-empty", empty);
  $("#empty").hidden = !empty;
  main.hidden = empty;
  if (empty) {
    text($("#empty h2"), restoring ? t.restoring(count(restoring[0]), count(restoring[1])) : t.emptyTitle);
    text($("#empty p"), restoring ? "" : t.emptyText);
    $("#empty div").hidden = !!restoring;
    field.set(ARROW);
    field.canvas.setAttribute("aria-label", "");
  } else {
    if (!selected()) {
      if (narrow.matches) main.dataset.pane = "list";
      const first = torrents.findLast((one) => groupOf(one) === "active") ?? torrents.at(-1);
      state.selected = first.hash;
      act("focus", { hash: first.hash }).catch(() => {});
    }
    showList();
    showDetail(selected());
  }

  const { downloadSpeed, uploadSpeed, settings } = view;
  const limited = (now, limit) => (limit ? `${speed(now)} / ${speed(limit)}` : speed(now));
  text($("#speed-down"), limited(downloadSpeed, settings.downloadLimit));
  text($("#speed-up"), limited(uploadSpeed, settings.uploadLimit));
  $("#speed").setAttribute("aria-label", t.speed(speed(downloadSpeed), speed(uploadSpeed)));
  showBanner();
}

function receive(view) {
  if (!view) return;
  state.view = view;
  draw();
  addOnView(view);
  settingsOnView(view);
}

export function applyPrefs(prefs) {
  const languageChanged = state.prefs?.resolvedLanguage !== prefs.resolvedLanguage;
  state.prefs = prefs;
  const theme = prefs.theme === "dark" || (prefs.theme === "system" && darkSystem.matches) ? "dark" : "light";
  if (document.documentElement.dataset.theme !== theme) {
    document.documentElement.dataset.theme = theme;
    field.tint();
  }
  if (languageChanged) {
    setLanguage(prefs.resolvedLanguage);
    detailOnLanguage();
  }
  if (state.view) draw();
}
darkSystem.addEventListener("change", () => applyPrefs(state.prefs));

$("#search").oninput = (event) => {
  state.query = event.target.value.trim().toLocaleLowerCase();
  draw();
};
$("#back").onclick = () => {
  main.dataset.pane = "list";
  rows.get(state.selected)?.button.focus();
};
$("#open-add").onclick = $("#empty-link").onclick = () => openAdd();
$("#open-settings").onclick = () => openSettings();

export async function chooseFiles() {
  for (const path of await invoke("pick_torrents")) openAdd({ file: path });
}
$("#empty-file").onclick = chooseFiles;

// The empty floor answers the pointer. With a torrent on it, detail.js reads the pointer instead.
addEventListener("pointermove", (event) => {
  if (document.body.classList.contains("is-empty") && !stillness.matches) field.touch(event.clientX, event.clientY);
});

const speedPanel = $("#speed-panel");
function showSpeedPanel(open) {
  if (open) speedPanel.replaceChildren(...limitLines());
  speedPanel.hidden = !open;
  $("#speed").setAttribute("aria-expanded", open);
}
$("#speed").onclick = () => showSpeedPanel(speedPanel.hidden);
addEventListener("pointerdown", (event) => !event.target.closest(".speed") && showSpeedPanel(false));
addEventListener("keydown", (event) => {
  if (event.key !== "Escape" || speedPanel.hidden) return;
  showSpeedPanel(false);
  $("#speed").focus();
});

export function magnetIn(value) {
  const line = value.trim();
  if (/^magnet:\?\S*xt=urn:bt(ih|mh):/i.test(line)) return line.split(/\s/)[0];
  if (/^[0-9a-f]{40}$/i.test(line)) return "magnet:?xt=urn:btih:" + line.toLowerCase();
  return null;
}
addEventListener("paste", (event) => {
  if (event.target.closest?.("input, dialog")) return;
  const link = magnetIn(event.clipboardData.getData("text"));
  if (link) openAdd({ magnet: link });
  else toast(t.addNotTorrent);
});
addEventListener("contextmenu", (event) => !event.target.closest("input") && event.preventDefault());

/* Start */

const take = (intake) => openAdd(intake.kind === "file" ? { file: intake.path } : { magnet: intake.link });
const menu = {
  add: () => openAdd(),
  settings: openSettings,
  find: () => {
    main.dataset.pane = "list";
    $("#search").focus();
  },
  toggle: () => mainAction(),
  remove: () => confirmRemove(),
  reveal: () => revealSelected(),
};

applyPrefs(await invoke("prefs"));
await Promise.all([
  listen("view", receive),
  listen("intake", take),
  listen("drag", ({ over }) => ($("#drop").hidden = !over)),
  listen("menu", (name) => !document.querySelector("dialog[open]") && menu[name]?.()),
  listen("engine-stopped", (why) => {
    stopped = why;
    showBanner();
  }),
]);
receive(await invoke("view"));
for (const intake of await invoke("take_intake")) take(intake);
