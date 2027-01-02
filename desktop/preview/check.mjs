// Clicks through the whole interface in headless Chrome, against mock.js.
//
//   node desktop/preview/check.mjs            run every check
//   node desktop/preview/check.mjs --shots    also save screenshots to desktop/preview/shots

import { spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const root = dirname(here);
const chromePath = process.env.CHROME ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".woff2": "font/woff2" };
const wait = (ms) => new Promise((done) => setTimeout(done, ms));

const server = createServer(async (request, response) => {
  try {
    const path = normalize(join(root, new URL(request.url, "http://x").pathname));
    if (!path.startsWith(root)) throw 0;
    const body = await readFile(path);
    response.writeHead(200, { "content-type": TYPES[extname(path)] ?? "application/octet-stream" }).end(body);
  } catch {
    response.writeHead(404).end();
  }
});
await new Promise((done) => server.listen(0, "127.0.0.1", done));
const address = `http://127.0.0.1:${server.address().port}/ui/index.html`;

const profile = mkdtempSync(join(tmpdir(), "torrent-rust-check-"));
const chrome = spawn(chromePath, ["--headless=new", "--remote-debugging-port=0", `--user-data-dir=${profile}`, "--no-first-run", "--force-device-scale-factor=2", "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
const endpoint = await new Promise((done) => {
  let log = "";
  chrome.stderr.on("data", (chunk) => {
    log += chunk;
    const found = log.match(/ws:\/\/[^\s]+/);
    if (found) done(found[0]);
  });
});

const socket = new WebSocket(endpoint);
await new Promise((done) => (socket.onopen = done));
let nextId = 0;
const pending = new Map();
const problems = [];
let session;
socket.onmessage = ({ data }) => {
  const message = JSON.parse(data);
  if (message.id) {
    const { resolve, reject } = pending.get(message.id);
    pending.delete(message.id);
    message.error ? reject(new Error(message.error.message)) : resolve(message.result);
  } else if (message.method === "Runtime.exceptionThrown") problems.push(message.params.exceptionDetails.exception?.description ?? message.params.exceptionDetails.text);
  else if (message.method === "Log.entryAdded" && message.params.entry.level === "error") problems.push(message.params.entry.text + " " + (message.params.entry.url ?? ""));
};
const send = (method, params = {}) =>
  new Promise((resolve, reject) => {
    const id = ++nextId;
    pending.set(id, { resolve, reject });
    socket.send(JSON.stringify({ id, method, params, sessionId: session }));
  });
const { targetId } = await send("Target.createTarget", { url: "about:blank" });
session = (await send("Target.attachToTarget", { targetId, flatten: true })).sessionId;
for (const domain of ["Page", "Runtime", "Log"]) await send(domain + ".enable");

async function run(expression) {
  const { result, exceptionDetails } = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
  if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
  return result.value;
}
const size = (width, height) => send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 2, mobile: false });
async function open(query, width = 1120, height = 740) {
  await size(width, height);
  await send("Page.navigate", { url: address + query });
  for (let i = 0; i < 100; i++) {
    await wait(50);
    if (await run("!!document.documentElement.dataset.theme && document.readyState === 'complete'")) break;
  }
  await run(`window.calls = []; const info = console.info; console.info = (...all) => { calls.push(all.join(" ")); info(...all); }; 0`);
  await wait(250);
}
const at = (selector) => run(`(() => { const node = [...document.querySelectorAll(${JSON.stringify(selector)})].find((one) => one.checkVisibility()); if (!node) return null; node.scrollIntoView({ block: "nearest" }); const box = node.getBoundingClientRect(); return [box.x + box.width / 2, box.y + box.height / 2]; })()`);
/// Asks again until the answer is good, for at most three seconds.
async function until(ask, good) {
  for (let i = 0; ; i++) {
    const value = await ask();
    if (good(value) || i === 60) return value;
    await wait(50);
  }
}
async function click(selector) {
  const point = await until(() => at(selector), Boolean);
  if (!point) throw new Error("nothing visible at " + selector);
  const [x, y] = point;
  await send("Input.dispatchMouseEvent", { type: "mouseMoved", x, y });
  for (const type of ["mousePressed", "mouseReleased"]) await send("Input.dispatchMouseEvent", { type, x, y, button: "left", clickCount: 1 });
  await wait(120);
}
async function hover(selector) {
  const [x, y] = await until(() => at(selector), Boolean);
  await send("Input.dispatchMouseEvent", { type: "mouseMoved", x, y });
  await wait(80);
}
const CODES = { Enter: 13, Escape: 27, Tab: 9, ArrowDown: 40, ArrowUp: 38, ArrowRight: 39, ArrowLeft: 37 };
async function key(name) {
  const event = { key: name, code: name, windowsVirtualKeyCode: CODES[name], text: name === "Enter" ? "\r" : undefined };
  await send("Input.dispatchKeyEvent", { type: "keyDown", ...event });
  await send("Input.dispatchKeyEvent", { type: "keyUp", ...event });
  await wait(100);
}
const type = (value) => send("Input.insertText", { text: value }).then(() => wait(60));
const pick = (selector, value) => run(`(() => { const node = document.querySelector(${JSON.stringify(selector)}); node.value = ${JSON.stringify(value)}; node.dispatchEvent(new Event("change", { bubbles: true })); })()`).then(() => wait(120));
const seen = (selector) => run(`[...document.querySelectorAll(${JSON.stringify(selector)})].find((one) => one.checkVisibility())?.innerText ?? null`);
const called = (words) => run(`calls.some((one) => one.includes(${JSON.stringify(words)}))`);

const shots = process.argv.includes("--shots");
if (shots) mkdirSync(join(here, "shots"), { recursive: true });
async function shot(name) {
  if (!shots) return;
  const { data } = await send("Page.captureScreenshot", { format: "png" });
  writeFileSync(join(here, "shots", name + ".png"), Buffer.from(data, "base64"));
}

let failed = 0;
function check(name, good, detail = "") {
  if (!good) failed++;
  console.log(`${good ? "ok  " : "FAIL"} ${name}${good ? "" : "  " + JSON.stringify(detail)}`);
}
const has = async (name, selector, words) => {
  const value = await until(() => seen(selector), (one) => one?.includes(words));
  check(name, value?.includes(words), value);
};
/// Dialogs and panels fade out, so they are gone a moment later.
const gone = async (name, selector) => check(name, (await until(() => seen(selector), (one) => one === null)) === null);

/// Text that is too faint, or sticks out of the window, in whatever is on screen now.
const audit = () => run(`(() => {
  const parse = (color) => color.match(/[0-9.]+/g).map(Number);
  const light = ([r, g, b]) => [r, g, b].map((c) => ((c /= 255) <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4)).reduce((sum, c, i) => sum + c * [0.2126, 0.7152, 0.0722][i], 0);
  // Every layer behind the text, blended. Glass counts as its tint over the page.
  const behind = (node) => {
    const layers = [];
    for (; node; node = node.parentElement) {
      const [r, g, b, a = 1] = parse(getComputedStyle(node).backgroundColor);
      if (a) layers.push([r, g, b, a]);
      if (a === 1) break;
    }
    return layers.reverse().reduce((under, [r, g, b, a]) => [r, g, b].map((c, i) => c * a + under[i] * (1 - a)), [255, 255, 255]);
  };
  const top = document.querySelector("dialog[open]") ?? document.body;
  const faint = [], outside = [], unnamed = [];
  for (const node of top.querySelectorAll("*")) {
    if (!node.checkVisibility({ visibilityProperty: true }) || node.closest(".hidden, [hidden]")) continue;
    const box = node.getBoundingClientRect();
    if (box.width && (box.right > innerWidth + 1 || box.left < -1)) outside.push(node.tagName + "." + node.className);
    if (node.matches("button, select, input") && !(node.innerText?.trim() || node.ariaLabel || node.labels?.length)) unnamed.push(node.outerHTML.slice(0, 90));
    if (![...node.childNodes].some((one) => one.nodeType === 3 && one.data.trim()) || node.matches(":disabled, option")) continue;
    const a = light(parse(getComputedStyle(node).color)), b = light(behind(node));
    const ratio = (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
    if (ratio < 4.5) faint.push(node.textContent.slice(0, 30) + " " + ratio.toFixed(2));
  }
  if (document.documentElement.scrollWidth > innerWidth) outside.push("page scrolls sideways");
  return { faint, outside, unnamed };
})()`);
async function sound(name) {
  const found = await audit();
  check(name + ": contrast, fit and names", !found.faint.length && !found.outside.length && !found.unnamed.length, found);
}

const LINK = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567";
const row = (name) => `.row:has(strong[title*="${name}"])`;
try {
  for (const theme of ["light", "dark"]) {
    await open(`?lang=vi&theme=${theme}`);
    await sound("main " + theme);
    await shot("main-" + theme);
  }

  // List
  await open("?lang=vi&theme=light");
  await has("status line explains the download", "#status", "14 người đang góp");
  check("torrents are grouped by what they are doing", (await run("[...document.querySelectorAll('.groups section')].filter((one) => !one.hidden).map((one) => one.querySelector('h2').innerText + ' ' + one.querySelectorAll('.row').length).join()")) === "Đang tải 2,Tạm dừng 1,Đã xong 2", await run("document.querySelector('.groups').innerText"));
  check("the liquid is drawn", await run("(() => { const gl = document.querySelector('#field').getContext('webgl2'); return gl.getError() === 0 && !gl.isContextLost(); })()"));
  await click("#search");
  await type("CHIM");
  check("search ignores case", (await run("document.querySelectorAll('.row').length")) === 1);
  await type("zzz");
  await has("search without a match says so", "#no-match", "CHIMzzz");
  await run("document.querySelector('#search').value = ''; document.querySelector('#search').dispatchEvent(new Event('input'))");
  await click(row("Ảnh vệ tinh"));
  await key("ArrowDown");
  await has("arrow keys move the selection", "#name", "so-lieu-thoi-tiet");
  await has("a stuck download says what is missing", "#status", "40 mảnh");
  await has("the legend names unavailable pieces", "#legend", "Chưa ai có");
  await shot("stuck");
  await click(".groups section:nth-child(2) .quiet");
  check("pause all", (await called("act pause")) && (await seen(".groups section:nth-child(3) .quiet")) === "Tải tiếp hết");
  await click("#main-action");
  check("resume one", await called("act resume"));

  // Detail
  await click(row("Ảnh vệ tinh"));
  await click("#main-action");
  await hover(".file:nth-child(3)");
  await shot("file-highlight");
  await hover("#field-space");
  await has("a drop tells its piece and file", "#field-tip", "Mảnh");
  await shot("field-tip");
  await pick(".file:nth-child(3) select", "high");
  check("file priority", await called('"priority":"high"'));
  await click(".file:nth-child(1) button");
  check("open a finished file", await called("open "));
  await click("#second-action");
  check("show in Finder", await called("reveal "));
  await click("#tab-peers");
  await has("peers tab", "#peers", "qBittorrent 5.1");
  await sound("peers");
  await shot("peers");
  await key("ArrowRight");
  await has("arrow keys move between tabs", "#info", "Mã torrent");
  await sound("details");
  await shot("info");

  // Add
  await click("#open-add");
  await type("khong phai link");
  await key("Enter");
  await has("a bad link is explained", "#magnet-problem", "không phải link magnet");
  await sound("add");
  await shot("add");
  await key("Escape");
  await gone("Escape closes the dialog", "#add-dialog");
  await click("#open-add");
  await type(LINK);
  await key("Enter");
  await has("a magnet waits for its file list", "#add-dialog", "Thường mất vài giây");
  await sound("add waiting");
  await shot("add-waiting");
  await wait(6000);
  await has("the file list arrives", "#add-dialog", "bai-01-mo-dau.mp4");
  await click(".pick label:nth-child(2)");
  await has("skipping a file changes the size", "#add-dialog .primary", "276 MB");
  await click(".field .inline:not(:has(.quiet)) button");
  await has("another folder", ".path", "Phim va tai lieu");
  await sound("add files");
  await shot("add-files");
  await click("#add-dialog .primary");
  check("add sends what was chosen", (await called('"skip":[1]')) && (await called("Phim va tai lieu")), await run("calls"));
  await has("a toast confirms", "#toast", "Đã thêm");
  await run(`document.body.dispatchEvent(Object.assign(new Event("paste", { bubbles: true }), { clipboardData: { getData: () => "${LINK}dup" } }))`);
  await wait(200);
  await has("pasting a known magnet says so", "#add-dialog", "đã có trong danh sách");
  await click("#add-dialog .primary");
  await run("mockSend('intake', { kind: 'file', path: '/tmp/hong.torrent' })");
  await wait(200);
  await has("a broken file is explained", "#toast", "not a valid torrent");
  await run("mockSend('intake', { kind: 'file', path: '/tmp/mot.torrent' }); mockSend('intake', { kind: 'file', path: '/tmp/hai.torrent' })");
  await wait(200);
  await key("Escape");
  await wait(150);
  await has("a second file waits its turn", "#add-dialog", "bai-01-mo-dau.mp4");
  await key("Escape");
  await gone("and then leaves", "#add-dialog");

  // Remove
  const before = await run("document.querySelectorAll('.row').length");
  await click("#remove");
  await click("#remove-dialog .check");
  await has("deleting files is spelled out", "#remove-dialog", "không vào Thùng rác");
  await sound("remove");
  await shot("remove");
  await click("#remove-dialog [type=submit]");
  await wait(200);
  check("remove", (await called('"deleteFiles":true')) && (await run("document.querySelectorAll('.row').length")) === before - 1);

  // Speed and settings
  await click("#speed");
  await pick("#speed-panel [data-limit=downloadLimit]", "2000000.");
  check("speed limit", await called('"downloadLimit":2000000'));
  await shot("speed");
  await key("Escape");
  await gone("Escape closes the speed panel", "#speed-panel");
  check("the limit shows beside the speed", (await seen("#speed-down"))?.includes("/ 2 MB/s"), await seen("#speed-down"));
  await click("#open-settings");
  await sound("settings");
  await shot("settings");
  await pick("#settings-dialog input[type=number]", "80");
  await has("a bad port is explained", "#settings-dialog .problem", "1024");
  await click("#settings-dialog [role=switch]");
  check("a switch saves", (await run("document.querySelector('#settings-dialog [role=switch]').checked")) === false);
  await click("#settings-dialog [role=switch]");
  await pick("#settings-dialog input[type=number]", "7000");
  check("port", await called('"port":7000'));
  await run("document.querySelector('.settings').scrollTop = 9999");
  await shot("settings-end");
  await run("[...document.querySelectorAll('#settings-dialog select')].at(-1).value = 'en'; [...document.querySelectorAll('#settings-dialog select')].at(-1).dispatchEvent(new Event('change'))");
  await wait(200);
  await has("language changes at once", "#settings-title", "Settings");
  await sound("settings in English");
  await key("Escape");
  check("the page follows", (await run("document.querySelector('#open-add').ariaLabel")) === "Add torrent");

  // Other states
  for (const [scene, selector, words] of [["empty", "#empty", "⌘V"], ["restoring", "#empty", "3 trên 12"], ["blocked", "#banner", "utun7"], ["error", "#banner", "No space left"]]) {
    for (const theme of ["light", "dark"]) {
      await open(`?lang=vi&theme=${theme}&scene=${scene}`);
      await has(`${scene} ${theme}`, selector, words);
      await sound(`${scene} ${theme}`);
      await shot(`${scene}-${theme}`);
    }
  }
  await click("#banner button");
  await wait(150);
  await gone("an error can be dismissed", "#banner");
  await open("?lang=vi&theme=light");
  await run("mockSend('drag', { over: true })");
  await has("dragging a file shows where to drop", "#drop", "Thả file");
  await shot("drop");

  // Many torrents, many files
  await open("?lang=vi&theme=light&ask=0");
  await run(`mockSend("intake", { kind: "magnet", link: "${LINK}" }); mockSend("intake", { kind: "file", path: "/tmp/ba.torrent" })`);
  await wait(6500);
  const added = await until(() => run("calls.filter((one) => one.includes('act add'))"), (all) => all.length === 2);
  check("without asking, a magnet waits for its name and the next one for its turn", added.length === 2 && added.every((one) => one.includes('"subfolder":"Bản thảo hội thảo mùa thu"')), added);
  await open("?lang=vi&theme=light&scene=many");
  check("long list", (await run("document.querySelectorAll('.row').length")) === 39);
  for (const [name, words] of [["tap-tin-da-bi", "Đưa file về chỗ cũ"], ["Kiểm tra lại", "Đang đọc lại"], ["8f3ac1", "Đang hỏi 1 người"], ["Nghìn file", "5 người đang góp"]]) {
    await run(`[...document.querySelectorAll(".row")].find((one) => one.innerText.includes("${name}")).click()`);
    await wait(150);
    await has("state of " + name, "#status", words);
    await sound(name);
    await shot("many-" + name.slice(0, 4).trim());
  }
  await click("#tab-files");
  await click(".rest");
  check("all 1,200 files on request", (await run("document.querySelectorAll('.file').length")) === 1200);

  // Narrow window, the smallest the shell allows
  await open("?lang=vi&theme=light", 640, 480);
  await sound("narrow list");
  check("the add button is not covered", await run("(() => { const box = document.querySelector('#open-add').getBoundingClientRect(); return !!document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2)?.closest('#open-add'); })()"));
  await shot("narrow-list");
  await click(row("Ảnh vệ tinh"));
  await sound("narrow detail");
  await shot("narrow-detail");
  await click("#back");
  check("back to the list", (await seen(".list")) !== null);
  await click("#open-settings");
  await sound("narrow settings");

  // Keyboard only
  await open("?lang=vi&theme=light");
  const stops = [];
  for (let i = 0; i < 26; i++) {
    await key("Tab");
    stops.push(await run("(() => { const node = document.activeElement; return (node.id || node.dataset.filter || node.className || node.tagName) + (getComputedStyle(node).outlineStyle === 'none' ? ' NO RING' : ''); })()"));
  }
  // The page itself comes up once, when the focus wraps around.
  check("every Tab stop shows a focus ring", !stops.some((one) => one.includes("NO RING") && !one.startsWith("BODY")), stops);
  check("Tab reaches list, actions, tabs and tools", ["open-add", "search", "row", "main-action", "remove", "tab-files", "speed", "open-settings"].every((one) => stops.includes(one)), stops);
  check("no errors in the console", !problems.length, problems);
} finally {
  chrome.kill();
  server.close();
  await new Promise((done) => chrome.once("exit", done));
  rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
console.log(failed ? `\n${failed} failed` : "\nall good");
process.exit(failed ? 1 : 0);
