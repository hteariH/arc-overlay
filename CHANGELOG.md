# Changelog

## Unreleased

- Tray icon with a MetaForge-style menu: per-category submenus with per-subcategory filters
  (All / None), overlay and debug toggles, open data folder, exit.
- Markers are drawn with MetaForge icons; `arc-overlay-data fetch --icons` downloads them.
- Category hotkeys `Ctrl+F6`-`Ctrl+F11`.
- The selection is saved in `config.toml`.

## 0.1.0 — unreleased

First version.

- Detects the open in-game map from screen capture and follows pan and zoom. Maps: Dam,
  Spaceport, Buried City, Blue Gate, Stella Montis, Riven Tides, Pendola Pass (only Dam is
  verified against real screenshots so far).
- Draws MetaForge markers in a click-through, capture-excluded overlay; groups toggled with
  `Ctrl+F5`–`Ctrl+F12`.
- `arc-overlay-data` downloads map tiles and markers from MetaForge.
