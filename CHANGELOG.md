# Changelog

## Unreleased

- Tray icon with a MetaForge-style menu: per-category submenus with per-subcategory filters
  (All / None), overlay and debug toggles, open data folder, exit.
- Markers are drawn with MetaForge icons; `arc-overlay-data fetch --icons` downloads them.
- Category hotkeys `Ctrl+F6`-`Ctrl+F11`.
- The selection is saved in `config.toml`.
- The map is now recognised without the English "MAP" tab (`blind_detect`, default on), and
  pressing the map key (`map_keys`, default `M`; passive Raw Input, nothing is blocked) makes
  detection run immediately for 2 s.
- Changed: `detect_interval_ms_closed` default is now 1000 ms. A `config.toml` saved earlier
  keeps its stored value (500); delete the line to get the new default.
- Changed: minimum supported Rust is now 1.92 (required by `tray-icon` 0.28).
- Changed: `Ctrl+F7` now toggles Locations (was the Locked highlight); category hotkeys are
  `Ctrl+F6`-`Ctrl+F11`.
- Removed: custom `[[group]]` tables (colours, glyphs, patterns, hotkeys) are ignored and
  dropped from `config.toml` on the first save. The "Locked" highlight (`behindLockedDoor`) is gone.

## 0.1.0 — unreleased

First version.

- Detects the open in-game map from screen capture and follows pan and zoom. Maps: Dam,
  Spaceport, Buried City, Blue Gate, Stella Montis, Riven Tides, Pendola Pass (only Dam is
  verified against real screenshots so far).
- Draws MetaForge markers in a click-through, capture-excluded overlay; groups toggled with
  `Ctrl+F5`–`Ctrl+F12`.
- `arc-overlay-data` downloads map tiles and markers from MetaForge.
