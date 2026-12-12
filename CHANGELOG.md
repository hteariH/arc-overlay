# Changelog

## Unreleased

- Settings window (`arc-overlay.exe --settings`, opened from the tray **Settings…** item or a double
  click on the tray icon): show overlay, map keys, update map data, open data folder, marker
  categories with icons, All / None and search. Only one window at a time.
- Map keys can be recorded in the settings window (**+ Add…** takes the next key or mouse side
  button; Esc cancels) and removed from their chips.
- `show`, `map_keys`, `detect_interval_ms_closed`, `detect_interval_ms_open` and `blind_detect` in
  `config.toml` are reloaded live, including hand edits; regions, hotkeys and marker size still
  need a restart. The settings window logs to `arc-overlay-settings.log` (rotated past 1 MiB). A `config.toml` that does not parse is never overwritten.
- Tray submenu **Map key**: choose M, Mouse back (Mouse4) and/or Mouse forward (Mouse5) as the
  map-key trigger. Applied live (Raw Input re-registered, mouse only listened to while a mouse
  button is selected) and saved in `config.toml`; other `map_keys` entries are kept.

## 0.2.0 — release candidate (v0.2.0-rc.2, 2026-12-10)

- `map_keys` accepts the mouse side buttons: `Mouse4` (`MouseBack`, `XButton1`) and `Mouse5`
  (`MouseForward`, `XButton2`). The mouse is only listened to (Raw Input, read-only) when such a
  key is configured.
- Tray item **Update map data**: downloads maps and icons in the background (progress in the
  tray tooltip) and restarts the app when something new was written.
- First run without map data: the app starts, downloads the data automatically and restarts.
- Changed: the base directory is the exe's folder; the current directory is only used when the
  exe's folder has no `data/` and the current one does.
- Tray icon with a MetaForge-style menu: per-category submenus with per-subcategory filters
  (All / None), overlay and debug toggles, open data folder, exit.
- Markers are drawn with MetaForge icons; `arc-overlay-data fetch --icons` downloads them.
- Category hotkeys `Ctrl+F6`-`Ctrl+F11`.
- The selection is saved in `config.toml`.
- The map no longer depends on the English "MAP" tab: pressing the map key (`map_keys`, default
  `M`; passive Raw Input, nothing is blocked) makes detection run immediately for 2 s with
  tab-independent feature matching (`blind_detect`, default on; also used while a map is
  shown). When that finds a map the tab look is saved as `data/map_tab_learned.png`, so the
  cheap tab check then works without the key too.
- Changed: minimum supported Rust is now 1.92 (required by `tray-icon` 0.28).
- Changed: `Ctrl+F7` now toggles Locations (was the Locked highlight); category hotkeys are
  `Ctrl+F6`-`Ctrl+F11`.
- Removed: custom `[[group]]` tables (colours, glyphs, patterns, hotkeys) are ignored and
  dropped from `config.toml` on the first save. The "Locked" highlight (`behindLockedDoor`) is gone.

## 0.1.0 — 2026-12-09 (pre-release v0.1.0-rc.1)

First version.

- Detects the open in-game map from screen capture and follows pan and zoom. Maps: Dam,
  Spaceport, Buried City, Blue Gate, Stella Montis, Riven Tides, Pendola Pass (only Dam is
  verified against real screenshots so far).
- Draws MetaForge markers in a click-through, capture-excluded overlay; groups toggled with
  `Ctrl+F5`–`Ctrl+F12`.
- `arc-overlay-data` downloads map tiles and markers from MetaForge.
