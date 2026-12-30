import { invoke } from "./bridge.js";
import { $, h, select, text, openDialog } from "./dom.js";
import { speed } from "./format.js";
import { t } from "./i18n.js";
import { state, attempt, applyPrefs } from "./app.js";

const dialog = $("#settings-dialog");
const LIMITS = [0, 500e3, 1e6, 2e6, 5e6, 10e6, 20e6, 50e6];
let reach = null; // the line that says whether others can connect

const saveSetting = (patch) => attempt("updateSettings", { patch });
const savePrefs = async (patch) => applyPrefs(await invoke("set_prefs", { patch }));

const line = (label, control, note) => h("label", { class: "line" }, h("span", {}, label, note && h("small", {}, note)), control);

/// The two speed limits, for the settings and for the panel under the speed.
export const limitLines = () => [["downloadLimit", t.downloadLimit], ["uploadLimit", t.uploadLimit]].map(([name, label]) => {
  const now = state.view.settings[name];
  const values = LIMITS.includes(now) ? LIMITS : [...LIMITS, now].sort((a, b) => a - b);
  // The dot keeps the keys in this order. Whole numbers would be sorted.
  const options = Object.fromEntries(values.map((value) => [value + ".", value ? speed(value) : t.unlimited]));
  return line(label, select({ "data-limit": name, onchange: (event) => saveSetting({ [name]: parseInt(event.target.value) }) }, options, now + "."));
});

const toggle = (label, key, note) =>
  line(label, h("input", { type: "checkbox", role: "switch", class: "switch", checked: state.prefs[key], onchange: (event) => savePrefs({ [key]: event.target.checked }) }), note);

const choice = (options, value, onchange) => select({ onchange: (event) => onchange(event.target.value) }, options, value);

const group = (title, ...lines) => h("section", { role: "group", "aria-label": title }, h("h3", {}, title), h("div", { class: "box" }, ...lines));

function interfaceChoice() {
  const now = state.view.settings.interface ?? "";
  const picker = choice({ "": t.setInterfaceAny, ...(now && { [now]: now }) }, now, (value) => saveSetting({ interface: value }));
  const node = picker.firstChild;
  attempt("listInterfaces").then((reply) => {
    if (!reply) return;
    const found = reply.value.map((one) => h("option", { value: one.id }, `${one.name || one.id}, ${one.addresses[0] ?? one.id}`));
    const gone = now && !reply.value.some((one) => one.id === now);
    node.replaceChildren(node.firstChild, ...found, ...(gone ? [h("option", { value: now }, t.setInterfaceGone(now))] : []));
    node.value = now;
  });
  return picker;
}

function portLine() {
  const problem = h("small", { class: "problem", role: "alert" });
  const input = h("input", { type: "number", min: 1024, max: 65535, value: String(state.view.settings.port), onchange: () => {
    const port = Number(input.value);
    const good = Number.isInteger(port) && port >= 1024 && port <= 65535;
    text(problem, good ? "" : t.setPortBad);
    if (good) saveSetting({ port });
  } });
  reach = h("small");
  onView(state.view);
  return h("label", { class: "line" }, h("span", {}, t.setPort, reach, problem), input);
}

export function onView(view) {
  if (reach) text(reach, view.network.reachable ? t.setPortOpen : t.setPortUnknown);
}

export function openSettings() {
  if (!state.view) return;
  const { settings } = state.view;
  const folder = h("small", { class: "path", title: settings.downloadFolder }, "\u200e" + (settings.downloadFolder ?? ""));
  dialog.replaceChildren(
    // The title takes the first focus, so no control looks chosen before the user acts.
    h("div", { class: "dialog-head" }, h("h2", { id: "settings-title", tabindex: "-1", autofocus: true }, t.settings)),
    h("div", { class: "dialog-body settings" },
      group(t.setFolder,
        h("div", { class: "line" }, h("span", {}, t.setFolderLine, folder), h("button", { type: "button", onclick: async () => {
          const picked = await invoke("pick_folder", { current: settings.downloadFolder });
          if (picked && (await saveSetting({ downloadFolder: picked }))) {
            text(folder, "\u200e" + picked);
            folder.title = picked;
          }
        } }, t.setFolderPick)),
        toggle(t.setAsk, "askEveryTime")),
      group(t.setSpeed, ...limitLines()),
      group(t.setAfter, toggle(t.setShare, "keepSharing", t.setShareNote), toggle(t.setNotify, "notifyDone"), toggle(t.setAwake, "keepAwake")),
      group(t.setNetwork, line(t.setInterface, interfaceChoice(), t.setInterfaceNote), portLine()),
      group(t.setLook,
        line(t.setTheme, choice(t.themes, state.prefs.theme, (theme) => savePrefs({ theme }))),
        line(t.setLanguage, choice(t.languages, state.prefs.language, async (language) => {
          await savePrefs({ language });
          openSettings();
        })))),
    h("div", { class: "dialog-foot" }, h("button", { type: "button", class: "primary", onclick: () => dialog.close() }, t.close)));
  openDialog(dialog);
}
dialog.addEventListener("close", () => (reach = null));
