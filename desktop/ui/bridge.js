// The only file that knows whether a real app or the browser preview is behind the page.

const tauri = window.__TAURI__;
const mock = tauri ? null : await import("../preview/mock.js");

export const invoke = tauri ? tauri.core.invoke : mock.invoke;
export const listen = tauri
  ? (name, handler) => tauri.event.listen(name, (event) => handler(event.payload))
  : mock.listen;

export const act = (type, fields = {}) => invoke("act", { command: { type, ...fields } });
