# Settings Window Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** An egui settings window (`arc-overlay.exe --settings`, separate process) for everything the tray switches plus recording the map key, synced with the overlay through `config.toml` and a named event.

**Architecture:** Library gains `SharedConfig` (reload-if-changed + guarded save) and a shared map-marker loader; `ipc.rs` wraps the Win32 named event / mutex / window focus; the overlay polls `config.toml` and the update event and spawns the settings process from the tray; `src/settings/` is the eframe app.

**Tech Stack:** Rust 2024, MSRV 1.92, windows 0.62, tray-icon 0.28, eframe/egui (new).

**Spec:** `docs/superpowers/specs/2026-12-11-settings-window-design.md`

## Global Constraints

- MSRV 1.92 (`rust-version` in Cargo.toml and CI): every new dependency must build on it.
- Windows-only project; no Overwolf, no injection, no game-memory reading.
- `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test` must pass.
- Build with `CARGO_TARGET_DIR=target/verify` (never the default target dir; the user's installed exe may be running).
- Never kill processes you did not start; kill test instances by PID only.
- UI text in English. Window title exactly `ARC Overlay Settings`.
- Named objects exactly: event `Local\ArcOverlay.UpdateData`, mutex `Local\ArcOverlay.Settings`.
- Only `show` and `map_keys` are applied live by the overlay; other config fields need a restart.
- Debug is NOT in the window. Esc cancels key recording and cannot be recorded.

---

### Task 1: SharedConfig and the shared map loader

**Files:**
- Modify: `src/config.rs` (add `SharedConfig`, tests)
- Modify: `src/maps.rs` (add `load_map`, `load_all_markers`, tests) — move `load_map` out of `src/app.rs`
- Modify: `src/app.rs` (use `maps::load_map`; move its test `load_map_rejects_meta_reference_size_mismatch` to `maps.rs`)

**Interfaces:**
- Produces:
  - `config::SharedConfig { pub cfg: Config, .. }` with `pub fn load(path: &Path) -> anyhow::Result<SharedConfig>`, `pub fn refresh(&mut self) -> bool`, `pub fn save(&mut self) -> anyhow::Result<()>`, `pub fn path(&self) -> &Path`.
  - `maps::load_map(root: &Path, id: &str) -> anyhow::Result<(Vec<markers::Marker>, CoordMap)>` (identical behaviour to today's `app.rs::load_map`).
  - `maps::load_all_markers(root: &Path) -> Vec<(&'static str, Vec<markers::Marker>)>` — every map in `MAPS` whose `load_map` succeeds, in `MAPS` order; failures logged at `debug` and skipped.

- [ ] **Step 1: tests for SharedConfig** (in `config.rs` tests module)

```rust
    fn tmp_cfg(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("arcov-shared-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("config.toml")
    }
    #[test]
    fn shared_config_ignores_own_save_and_sees_external_write() {
        let p = tmp_cfg("echo");
        let mut a = SharedConfig::load(&p).unwrap();
        assert!(!a.refresh(), "fresh load: nothing changed");
        a.cfg.map_keys = vec!["Mouse4".into()];
        a.save().unwrap();
        assert!(!a.refresh(), "own save must not echo back");
        // another process edits the file
        let mut b = SharedConfig::load(&p).unwrap();
        assert_eq!(b.cfg.map_keys, vec!["Mouse4".to_string()]);
        b.cfg.map_keys = vec!["M".into(), "Mouse5".into()];
        b.save().unwrap();
        assert!(a.refresh());
        assert_eq!(a.cfg.map_keys, vec!["M".to_string(), "Mouse5".to_string()]);
        assert!(!a.refresh());
    }
    #[test]
    fn shared_config_does_not_overwrite_a_broken_file() {
        let p = tmp_cfg("broken");
        let mut a = SharedConfig::load(&p).unwrap();
        std::fs::write(&p, "map_keys = [ broken").unwrap();
        assert!(!a.refresh(), "unparsable file is not applied");
        assert!(a.save().is_err(), "must not clobber a hand edit");
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "map_keys = [ broken");
        std::fs::write(&p, "map_keys = [\"Mouse5\"]\n").unwrap();
        assert!(a.refresh());
        assert_eq!(a.cfg.map_keys, vec!["Mouse5".to_string()]);
        a.save().unwrap();
    }
```

Note: mtime granularity — if a test is flaky because two writes land on an identical (mtime, len), the stamp must also differ by length; the test data above changes length on every write. Do not add sleeps.

- [ ] **Step 2: run, expect compile failure** — `CARGO_TARGET_DIR=target/verify cargo test --lib config::`

- [ ] **Step 3: implement**

```rust
/// `config.toml` shared by the overlay and the settings window (separate processes).
/// Rule for both: call `refresh()` before applying a user edit, then edit `cfg`, then `save()`.
pub struct SharedConfig {
    pub cfg: Config,
    path: std::path::PathBuf,
    /// (mtime, length) of the file as last read or written by us.
    stamp: Option<(std::time::SystemTime, u64)>,
    /// The file on disk does not parse: never save over it until it does again.
    broken: bool,
}

impl SharedConfig {
    pub fn load(path: &Path) -> anyhow::Result<SharedConfig> {
        let cfg = Config::load_or_create(path)?;
        Ok(SharedConfig { cfg, path: path.to_path_buf(), stamp: stamp_of(path), broken: false })
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    /// Re-reads the file if it changed on disk since we last read or wrote it.
    /// Returns true when `cfg` was replaced by a different value.
    pub fn refresh(&mut self) -> bool {
        let now = stamp_of(&self.path);
        if now == self.stamp {
            return false;
        }
        self.stamp = now;
        let parsed = std::fs::read_to_string(&self.path)
            .map_err(anyhow::Error::from)
            .and_then(|t| toml::from_str::<Config>(&t).map_err(anyhow::Error::from));
        match parsed {
            Ok(c) => {
                self.broken = false;
                if c != self.cfg {
                    self.cfg = c;
                    return true;
                }
                false
            }
            Err(e) => {
                if !self.broken {
                    log::warn!("{} changed but does not parse ({e:#}); keeping the previous settings", self.path.display());
                }
                self.broken = true;
                false
            }
        }
    }
    pub fn save(&mut self) -> anyhow::Result<()> {
        anyhow::ensure!(
            !self.broken,
            "{} does not parse; not overwriting it (fix or delete it)",
            self.path.display()
        );
        self.cfg.save(&self.path)?;
        self.stamp = stamp_of(&self.path);
        Ok(())
    }
}

fn stamp_of(path: &Path) -> Option<(std::time::SystemTime, u64)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}
```

- [ ] **Step 4: move `load_map`** from `src/app.rs` to `src/maps.rs` as `pub fn load_map` (same body; imports `crate::fetch::{map_dir, MapMeta}` or wherever `MapMeta` lives, `crate::markers`, `anyhow::Context`). Add:

```rust
/// Markers of every map that has complete data under `root`, in `MAPS` order.
pub fn load_all_markers(root: &Path) -> Vec<(&'static str, Vec<crate::markers::Marker>)> {
    MAPS.iter()
        .filter_map(|m| match load_map(root, m.id) {
            Ok((ms, _)) => Some((m.id, ms)),
            Err(e) => {
                log::debug!("{}: {e:#}", m.id);
                None
            }
        })
        .collect()
}
```

(Use the real field name of the map id in `MapDef`.) Update `app.rs` to call `maps::load_map`. Move the existing `load_map_rejects_meta_reference_size_mismatch` test to `maps.rs`, and add a test `load_all_markers_skips_missing_maps`: an empty temp dir → empty vec.

- [ ] **Step 5: run all tests, fmt, clippy** — all pass.
- [ ] **Step 6: commit** `feat: SharedConfig and shared map loader`

---

### Task 2: Overlay side — live config reload, update event, tray "Settings…"

**Files:**
- Create: `src/ipc.rs` (+ `pub mod ipc;` in `src/lib.rs`)
- Modify: `Cargo.toml` (windows features `Win32_System_Threading`, `Win32_Security` if needed)
- Modify: `src/tray.rs` (`TrayAction::OpenSettings`, "Settings…" item first in the menu, double-click)
- Modify: `src/app.rs` (use `SharedConfig`, poll it, poll the update event, spawn settings)

**Interfaces:**
- Consumes: `config::SharedConfig` (Task 1).
- Produces (`src/ipc.rs`):
  - `pub const UPDATE_EVENT: &str = "Local\\ArcOverlay.UpdateData";`
  - `pub const SETTINGS_MUTEX: &str = "Local\\ArcOverlay.Settings";`
  - `pub const SETTINGS_TITLE: &str = "ARC Overlay Settings";`
  - `pub struct NamedEvent` — `pub fn create(name: &str) -> anyhow::Result<NamedEvent>` (auto-reset, initially unsignalled, `CreateEventW`), `pub fn take(&self) -> bool` (`WaitForSingleObject(h, 0) == WAIT_OBJECT_0`), handle closed on Drop.
  - `pub fn signal(name: &str) -> anyhow::Result<bool>` — `OpenEventW(EVENT_MODIFY_STATE)` + `SetEvent`; `Ok(false)` when the event does not exist (nobody listening).
  - `pub struct InstanceLock` — `pub fn acquire(name: &str) -> anyhow::Result<Option<InstanceLock>>` (`CreateMutexW`; `None` when `GetLastError() == ERROR_ALREADY_EXISTS`, closing the duplicate handle), handle closed on Drop.
  - `pub fn focus_window(title: &str) -> bool` — `FindWindowW(None, title)`; if found `ShowWindow(SW_RESTORE)` + `SetForegroundWindow`, true.
  - `pub fn spawn_settings(base: &Path) -> anyhow::Result<()>` — `Command::new(current_exe()?).arg("--settings").current_dir(base).spawn()`.
  - `TrayAction::OpenSettings`, menu id `"settings"`.

- [ ] **Step 1: ipc tests** (use per-test unique names, e.g. `format!("Local\\ArcOverlayTest.{}.{tag}", std::process::id())`):
  - `signal` on a name nobody created → `Ok(false)`.
  - `create` → `take()` false → `signal` → `Ok(true)` → `take()` true → `take()` false (auto-reset).
  - `InstanceLock::acquire` twice in the same process → first `Some`, second `None`; after dropping the first, acquiring again → `Some`.
  - tray: `parse_menu_id("settings", false) == Some(TrayAction::OpenSettings)` and `menu_id` round-trip (extend the existing round-trip test).
- [ ] **Step 2: run, expect failure.**
- [ ] **Step 3: implement `ipc.rs`** with the signatures above (unsafe Win32 calls via `windows` 0.62; strings via `HSTRING`/`PCWSTR`).
- [ ] **Step 4: tray.** Add "Settings…" (`MenuItem`, id `settings`) as the first menu item, followed by a separator. Replace the drop-all `TrayIconEvent::set_event_handler` with one that, on `TrayIconEvent::DoubleClick { .. }`, sets a `static SETTINGS_REQUESTED: AtomicBool`; `Tray::poll` pushes `TrayAction::OpenSettings` when it swaps true→false. Other events are still dropped.
- [ ] **Step 5: app.rs.**
  - Replace `cfg`/`cfg_path` with `let mut shared = SharedConfig::load(&exe_dir.join("config.toml"))?;` (use `shared.cfg` where `cfg` was used).
  - Create `ipc::NamedEvent::create(ipc::UPDATE_EVENT)` at startup; on failure warn and continue with `None`.
  - Helper `fn apply_external_config(..)`: called (a) at the top of every loop iteration when ≥500 ms passed since the last check, and (b) unconditionally right before processing a non-empty batch of tray/hotkey actions. It runs `shared.refresh()`; when true: `sel = Selection::new(&shared.cfg.show, &legend)`, if `map_keys` differ from the previous value → `log::info!("map keys: {:?}", ..)` + `apply_map_keys(&overlay, .., false)`, `tray.sync(..)`, `dirty = true`, `next = Instant::now()`, and `log::info!("config.toml changed on disk; applied show + map_keys")`.
  - Every place that saved uses `shared.save()` (warn on error, as today).
  - Loop: `if update_event.as_ref().is_some_and(|e| e.take())` → same code path as `TrayAction::UpdateData` (extract it into a small closure/fn so it is not duplicated; log `"settings window: updating map data"`).
  - `TrayAction::OpenSettings` → `changed = false;` `ipc::spawn_settings(exe_dir)`; on error warn + `tray.set_tooltip("arc-overlay — cannot open settings")`.
  - `OpenSettings` is not produced by hotkeys; `From<Action>` unchanged.
- [ ] **Step 6: full test/fmt/clippy; commit** `feat: overlay follows config.toml, update event, tray Settings item`

Note: until Task 3, `--settings` starts a second overlay; that is expected mid-branch and fixed by Task 3. Do not run it.

---

### Task 3: Settings process — eframe window, map key recording, top panel

**Files:**
- Modify: `Cargo.toml` (add `eframe`, minimal features for Windows: no accesskit/wayland/x11; e.g. `default-features = false, features = ["default_fonts", "glow"]` — verify it builds and opens a window on MSRV 1.92; pick the newest eframe version that does)
- Create: `src/settings/mod.rs`, `src/settings/keys.rs`, `src/settings/app.rs` (+ `pub mod settings;` in `lib.rs`)
- Modify: `src/bin/arc-overlay.rs` (`--settings` mode)

**Interfaces:**
- Consumes: `SharedConfig`, `maps::load_all_markers` (Task 1); `ipc::{InstanceLock, SETTINGS_MUTEX, SETTINGS_TITLE, focus_window, signal, UPDATE_EVENT}` (Task 2); `mapkeys::{parse_key, toggle_key, has_key}`; `catalog::{Catalog, Legend}`; `selection::Selection`.
- Produces:
  - `settings::run(base: &Path) -> anyhow::Result<()>`.
  - `settings::keys::key_name(k: egui::Key) -> Option<&'static str>`; `settings::keys::button_name(b: egui::PointerButton) -> Option<&'static str>`.
  - `settings::app::SettingsApp` (the `eframe::App`), with fields at least: `shared: SharedConfig`, `legend: Legend`, `sel: Selection`, `recording: bool`, `status: String`, `base: PathBuf`, `last_check: Instant`. Task 4 adds the marker panel to it.

- [ ] **Step 1: keys tests.** `key_name`: `Key::A`→`"A"`, `Key::Z`→`"Z"`, `Key::Num0`→`"0"`, `Key::Num9`→`"9"`, `Key::F1`→`"F1"`, `Key::F24`→`"F24"`, `Key::Tab`→`"Tab"`, `Key::Space`→`"Space"`, `Key::Escape`→`None`, `Key::F25`→`None`, `Key::ArrowUp`→`None`. `button_name`: `Extra1`→`"Mouse4"`, `Extra2`→`"Mouse5"`, `Primary`/`Secondary`/`Middle`→`None`. Round-trip: for every `egui::Key::ALL` with `Some(n) = key_name(k)`, `mapkeys::parse_key(n).is_some()`; same for both buttons.
- [ ] **Step 2: implement keys.rs** (match on the variants; letters/digits/F-keys may use `Key::name()`/`symbol_or_name()` only if the output is exactly the expected names — explicit matches are fine).
- [ ] **Step 3: `--settings` in the bin.** `main` checks `std::env::args().any(|a| a == "--settings")`. In settings mode the log file is `arc-overlay-settings.log` (rotated to `arc-overlay-settings.log.prev`), the startup line says `arc-overlay settings {version} starting in {base}`, and `catch_unwind(|| arc_overlay::settings::run(&base))` replaces `app::run`; the same `fatal`. Factor the log setup so the two modes do not duplicate it (pass the log file stem). Add `*.log.prev` is already ignored.
- [ ] **Step 4: `settings::run`.**
  - `match ipc::InstanceLock::acquire(ipc::SETTINGS_MUTEX)?` — `None` → `ipc::focus_window(ipc::SETTINGS_TITLE)`, log, return `Ok(())`.
  - `SharedConfig::load(&base.join("config.toml"))?`; `Legend::build(&Catalog::embedded(), load_all_markers(&base.join("data")).iter().flat_map(|(_, ms)| ms.iter()))`; `Selection::new(&shared.cfg.show, &legend)`.
  - `eframe::run_native(ipc::SETTINGS_TITLE, NativeOptions { viewport: ViewportBuilder::default().with_title(SETTINGS_TITLE).with_inner_size([560.0, 760.0]).with_min_inner_size([420.0, 400.0]) .. }, Box::new(|cc| { cc.egui_ctx.set_visuals(egui::Visuals::dark()); Ok(Box::new(SettingsApp::new(..))) }))`; map its error into anyhow. Keep the lock alive until `run_native` returns.
- [ ] **Step 5: `SettingsApp::update`.**
  - Every 500 ms (`ctx.request_repaint_after(Duration::from_millis(500))`): `if shared.refresh() { sel = Selection::new(&shared.cfg.show, &legend) }`.
  - `fn edit(&mut self, f: impl FnOnce(&mut Config, &mut Selection))`: `refresh()` (rebuild `sel` if changed) → `f` → `shared.cfg.show = sel.to_show()` → `shared.save()`; on error put `format!("Cannot save: {e:#}")` in `status`. This is the only way edits are applied.
  - Recording: when `recording`, before drawing widgets, scan `ctx.input(|i| i.events.clone())`: `Event::Key { key: Escape, pressed: true, .. }` → stop recording; `Event::Key { key, pressed: true, repeat: false, .. }` with `Some(n) = key_name(key)` → `edit(|c, _| c.map_keys = toggle_key(&c.map_keys, n, true))`, stop; `Event::PointerButton { button, pressed: true, .. }` with `Some(n) = button_name(button)` → same. While recording, consume Tab so egui focus navigation does not eat it (`ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab))` after reading the events is acceptable).
  - Top panel (`TopBottomPanel::top`):
    - checkbox `Show overlay` bound to `sel.overlay()` → `edit(|_, s| s.set_overlay(v))`.
    - row `Map key:` + one small button per entry of `shared.cfg.map_keys` labelled `"{name} ✕"` (click → `edit(|c,_| c.map_keys = toggle_key(&c.map_keys, &name, false))`), then `+ Add…` (sets `recording`), or while recording a highlighted label `Press a key or mouse button… (Esc cancels)` and a `Cancel` button. Empty list shows `(none — map detection only by screen)`.
    - row: `Update map data` → `match ipc::signal(ipc::UPDATE_EVENT)` → `Ok(true)` status `Update requested — progress is in the tray tooltip`, `Ok(false)` `Overlay is not running`, `Err(e)` `Cannot reach the overlay: {e:#}`; `Open data folder` → `explorer <base/data>`.
    - status line (weak text).
  - Central panel: placeholder label `Markers` for now (Task 4 fills it).
- [ ] **Step 6: verify.** tests/fmt/clippy. Then build release-like binary (`CARGO_TARGET_DIR=target/verify cargo build`) and launch `target/verify/debug/arc-overlay.exe --settings` from the repo root (it uses the repo's `config.toml`/`data` via `pick_base`): confirm via the log that it started and via `tasklist`/window title (`ARC Overlay Settings`) that the window exists; launch a second time and confirm it exits and the log says it focused the existing window. Kill the test instance by PID. Do not touch `%LOCALAPPDATA%\Programs\arc-overlay`.
- [ ] **Step 7: commit** `feat: settings window (--settings) with map key recording`

---

### Task 4: Settings window — marker panel

**Files:**
- Modify: `src/settings/app.rs` (marker panel, icons, search)
- Modify: `src/sprites.rs` (factor out `load_icon`)
- Possibly create: `src/settings/filter.rs` (pure search/filter helper + tests)

**Interfaces:**
- Consumes: `SettingsApp` from Task 3 (`edit`, `sel`, `legend`); `catalog::{MENU_ORDER, Legend::entries_of}`; `selection::Selection::{category_on, toggle_category, entry_on, set_entry, set_all}`; `Entry { category, key, name, icon, style }`.
- Produces: `pub fn matches(name: &str, query: &str) -> bool` (case-insensitive substring after trimming the query; empty query matches everything).

- [ ] **Step 1: filter tests** — `matches("Weapon Case", "")`, `matches("Weapon Case", "  case ")`, `matches("Weapon Case", "WEAP")` true; `matches("Weapon Case", "ammo")` false; non-ASCII: `matches("Ящик", "ящ")` true (use `to_lowercase`).
- [ ] **Step 2: implement `matches`.**
- [ ] **Step 3: icons — the same sprites the overlay draws.** In `src/sprites.rs` factor the per-entry icon loading out of `Sprites::build` into `pub fn load_icon(icons_dir: &Path, e: &Entry) -> Option<RgbaImage>` (same behaviour: missing file → `None`, decode error → warn + `None`) and use it from `Sprites::build`. In the settings window, on first `update`, for every legend entry build `build_sprite(&e.style, load_icon(..).as_ref(), &e.category, 40.0)` (the overlay's own marker look: coloured badge + icon; with no icon it is still a coloured badge), convert the premultiplied `Pixmap` with `egui::ColorImage::from_rgba_premultiplied([w, h], pix.data())`, `ctx.load_texture(..)`, keep `Vec<TextureHandle>` indexed by `EntryId`, and draw it at 20×20. Log once `settings: {n} icons loaded, {m} missing`.
- [ ] **Step 4: panel.** `CentralPanel` → search `TextEdit::singleline` with hint `Search markers` → `ScrollArea::vertical`. If `legend.entries` is empty: label `No map data yet — press Update map data`. Otherwise for each category key in `MENU_ORDER` that has entries matching the query: a header row: checkbox bound to `sel.category_on(cat)` (→ `edit(|_, s| s.toggle_category(cat))`), the category's display name from `legend.categories`, small `All`/`None` buttons (→ `set_all`), and a collapsing body (default open while a search query is non-empty, otherwise default open as well — use `CollapsingState`/`CollapsingHeader` with an id per category) with the matching entries in a `Grid` with `columns = max(1, (available_width / 260.0) as usize)`; each cell: 20×20 icon, checkbox with the entry name bound to `sel.entry_on(id)` (→ `edit(|_, s| s.set_entry(id, v))`). When the category master switch is off, render the body with `ui.add_enabled_ui(false, ..)` (still visible, greyed).
- [ ] **Step 5: verify** tests/fmt/clippy; launch `--settings` from the repo root as in Task 3, check the log for errors and the icons line, kill by PID.
- [ ] **Step 6: commit** `feat: marker list with icons and search in the settings window`

---

### Task 5: Docs

**Files:** `README.md` (settings window, how to open it), `CHANGELOG.md` (`## Unreleased`: settings window, map key recording, live config reload).

- [ ] Write the docs, commit `docs: settings window`.
