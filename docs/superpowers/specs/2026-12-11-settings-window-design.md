# Settings window — design

Date: 2026-12-11. Status: approved in chat, pending written-spec review.

## Goal

The tray menu is awkward for dozens of marker types and for the map key. Add a settings window
where everything the tray switches can be changed comfortably, plus recording any key or mouse
side button as the map key.

## Decisions (from the conversation)

- Contents: everything from the tray — overlay on/off, marker categories and entries, map keys,
  "Update map data", "Open data folder". The tray stays as-is for quick actions and gains
  "Settings…".
- Technology: egui via `eframe`, in the same exe.
- Architecture: a **separate process** — `arc-overlay.exe --settings`. The overlay and the
  window communicate only through `config.toml` and one named event. A crash or hang of the
  window never touches the overlay, and winit's one-event-loop-per-process rule does not
  collide with the overlay's Win32 loop.
- Map key recording: "+ Add…" waits for the next key/mouse button press.

## Rulings made while writing this spec

- **Debug is not in the window.** It is a runtime-only developer switch (not in `config.toml`);
  the tray item and `ctrl+F12` remain. Putting it in the window would need a second IPC
  channel for no user value.
- **Esc cancels recording**; Esc cannot be recorded from the window (it can still be written
  in `config.toml` by hand). No extra dropdown.
- **UI language: English**, consistent with the tray menu.
- **Applied live** when the overlay sees `config.toml` change: `show`, `map_keys`,
  `detect_interval_ms_closed`, `detect_interval_ms_open`, `blind_detect`. Regions, hotkeys and
  marker size still need a restart, as today.

## Components

### `src/settings/` (new module, compiled into the library)

- `keys.rs` — pure: `fn key_name(key: egui::Key) -> Option<&'static str>` mapping egui keys
  to names `mapkeys::parse_key` accepts (A–Z, 0–9, F1–F24, Tab, Space; Escape → `None`
  because it cancels), and `fn button_name(b: egui::PointerButton) -> Option<&'static str>`
  (`Extra1` → `"Mouse4"`, `Extra2` → `"Mouse5"`, others `None`). Unit-tested; every produced
  name must round-trip through `parse_key`.
- `app.rs` — the `eframe::App`: state = `Config`, `Legend`, `Selection`, icon textures,
  search string, recording flag, status line. Draws the UI (below), applies edits.
- `mod.rs` — `pub fn run(base: &Path) -> anyhow::Result<()>`: single-instance check, load data,
  open the window.

### Config watching — `src/config.rs`

`ConfigWatch { path, last: Option<(SystemTime, u64)> }` with
`fn changed(&mut self) -> bool` (compares mtime + length with the last seen value) and
`fn mark_own_write(&mut self)` (records the current stamp after our own save, so our write
does not echo back). Unit-tested with a temp file.

Both processes follow the same rule: **before applying any user edit, check the watcher; if the
file changed, reload it first**, then apply the edit, save, and `mark_own_write`. This bounds
the lost-update window to the time between the check and the save (milliseconds) instead of
the poll interval.

If the reload fails to parse (half-edited by hand), keep the current in-memory config, log a
warning, and do not save over the file until it parses again — a hand edit is never clobbered.

### Overlay side — `src/app.rs`

- Every 500 ms (and before processing tray/hotkey actions) poll `ConfigWatch`. On change:
  reload, rebuild `Selection::new(&cfg.show, &legend)`, `apply_map_keys` if `map_keys`
  differ, `tray.sync(..)`, mark dirty.
- Named auto-reset event `Local\ArcOverlay.UpdateData` created at startup; each loop
  `WaitForSingleObject(h, 0)`; signalled → same path as the tray's "Update map data".
- Tray: new "Settings…" item at the top and double-click on the tray icon → spawn
  `current_exe() --settings` (failure logged and shown in the tray tooltip).

### Settings process

- `src/bin/arc-overlay.rs`: `--settings` → logs to `arc-overlay-settings.log` (rotated to
  `.prev` like the main log), then `settings::run(&base)`; same `pick_base`, same fatal
  message box.
- Single instance: named mutex `Local\ArcOverlay.Settings`. If it already exists, find the
  window by title `ARC Overlay Settings`, restore and `SetForegroundWindow` it, exit 0.
- Data: `Legend::build(&Catalog::embedded(), markers of every map in data/maps)` — the same
  legend the overlay builds. Marker loading is factored out of `app.rs::load_map` into a
  shared helper so both use the same code. Icons from `data/icons` loaded once into egui
  textures; a missing icon shows a coloured dot in the entry's style colour.
- No maps → the marker area says "No map data yet — press Update map data".
- "Update map data": `OpenEventW` + `SetEvent`. If the event does not exist, the status line
  says "Overlay is not running". Otherwise "Update requested — progress is in the tray
  tooltip". The overlay relaunches itself after a successful update; the window keeps working
  (it re-reads `config.toml` on change; the legend refreshes on the window's next start).
- The window polls `ConfigWatch` every 500 ms (`ctx.request_repaint_after`) so tray changes
  show up in the window.

## Window layout

Title `ARC Overlay Settings`, 560×760, resizable, dark theme.

- **Top panel**
  - `[✓] Show overlay`
  - `Map key:` chips for each key, `[Mouse4 ✕] [M ✕]`, then `[+ Add…]`. While recording the
    button reads `Press a key or mouse button… (Esc cancels)`. A duplicate key is ignored.
    Removing the last key is allowed (the trigger is then off, like `map_keys = []`).
  - `[Update map data]  [Open data folder]` and a one-line status.
- **Central scroll area**
  - Search field (case-insensitive substring over entry names; categories with no match are
    hidden; empty search shows all).
  - Per category in `MENU_ORDER`: a collapsing header with the category's master checkbox,
    its name and `All` / `None` buttons; inside, entries in a grid (2–3 columns depending on
    width): icon 20 px, checkbox, name. Disabled-looking (greyed) when the master switch is
    off.

Every click applies immediately (reload-if-changed → edit → save). There is no Save button.

## Error handling

- Window can't start (GPU/GL failure) → fatal message box from the settings process; the
  overlay is unaffected.
- Spawning the settings process fails → warning in the log and tray tooltip.
- Save fails → status line shows the error; in-memory state is kept.

## Testing

- Unit: `keys.rs` mappings and round-trip through `parse_key`; `ConfigWatch` (unchanged →
  false, external write → true, own write after `mark_own_write` → false); the shared marker
  loader on a temp data dir.
- Build/CI: `eframe` must build on MSRV 1.92; clippy and fmt clean.
- Manual (user): open from the tray and by double-click; second open focuses the existing
  window; toggling markers changes the overlay live; tray changes appear in the window;
  recording Mouse4/Mouse5/a letter works; Update map data from the window starts the
  download.

## Out of scope

Editing hotkeys, regions, intervals, marker size; localisation; settings while the overlay is
not running beyond editing `config.toml`.
