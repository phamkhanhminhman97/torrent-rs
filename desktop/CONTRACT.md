# Three parts, one contract

| Part | Where | Owns |
|---|---|---|
| Engine bridge | `src/desktop/` in the superseedr crate, feature `desktop` | `run(options, requests, view, shutdown)`, types in `model.rs` |
| Shell | `desktop/app/` (Tauri 2, own Cargo workspace) | window, menus, Finder, notifications, preferences |
| Interface | `desktop/ui/` (plain HTML, CSS, ES modules, no build step) | everything drawn in the window |

`src/desktop/model.rs` is the source of truth for every JSON shape. Do not change it without telling the other two.

## Shell to interface

Tauri commands. All reject with a plain string.

| Command | Arguments | Returns |
|---|---|---|
| `act` | `{ command: Command }` | `Reply` |
| `view` | none | latest `View`, or null before the first one |
| `prefs` | none | `Prefs` |
| `set_prefs` | `{ patch: Partial<Prefs> }` | `Prefs` |
| `pick_torrents` | none | `string[]`, empty when cancelled |
| `pick_folder` | `{ current: string or null }` | `string or null` |
| `reveal` | `{ path: string }` | nothing. Shows the item in Finder |
| `open_path` | `{ path: string }` | nothing. Opens it with its default app |
| `take_intake` | none | `Intake[]` queued before the interface was ready |

Events sent to the window:

| Event | Payload |
|---|---|
| `view` | `View`, once per second and after every command, none while the window is hidden |
| `intake` | `Intake`: `{ kind: "file", path }` or `{ kind: "magnet", link }` from Finder, a browser or a drop |
| `drag` | `{ over: boolean }` while files are dragged across the window |
| `menu` | `"add"`, `"paste"`, `"settings"`, `"find"`, `"toggle"`, `"remove"`, `"reveal"` |
| `engine-stopped` | string, why the engine stopped unexpectedly |

`Prefs` (saved by the shell in `prefs.json`):

```ts
{
  theme: "system" | "light" | "dark",
  language: "system" | "vi" | "en",
  askEveryTime: boolean,     // show the add sheet, default true
  keepSharing: boolean,      // false: pause a torrent once it completes. Default true
  notifyDone: boolean,       // default true
  keepAwake: boolean,        // no idle sleep while downloading. Default true
  resolvedLanguage: "vi" | "en"   // read only
}
```
