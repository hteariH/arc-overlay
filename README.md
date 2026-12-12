# arc-overlay

[![CI](https://github.com/hteariH/arc-overlay/actions/workflows/ci.yml/badge.svg)](https://github.com/hteariH/arc-overlay/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/hteariH/arc-overlay?include_prereleases)](https://github.com/hteariH/arc-overlay/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

Draws [MetaForge](https://metaforge.app/arc-raiders) map markers (loot, locked rooms, quests, locations, …)
on top of the ARC Raiders in-game map. Open the map and the markers appear; pan and zoom and they follow.

A small native Windows app (Rust). No game injection, no memory reading: it only looks at the
screen (Windows Graphics Capture) and draws into its own click-through window, which is hidden
from screenshots and streams.

> Not affiliated with Embark Studios or MetaForge. Marker data © MetaForge, used under their
> API terms (credited on screen). Use at your own risk.

## Install

1. Download `arc-overlay-<version>-windows-x64.zip` from [Releases](https://github.com/hteariH/arc-overlay/releases)
   and extract it anywhere.
2. Map data: **the first start downloads it automatically** (a few minutes; the tray tooltip shows
   progress and the app restarts itself when done). To refresh it later use the tray item
   **Update map data**, or run the downloader by hand (maps fetched in the last 24 h are skipped):
   ```powershell
   cd <extracted folder>
   .\arc-overlay-data.exe fetch --all
   ```
   This creates `data\` next to the exe; marker icons are downloaded into `data\icons\` too (`--all`
   and `--map` include them; `fetch --icons` refreshes only the icons). Syntax:
   `arc-overlay-data fetch (--map <id> | --all | --icons) [--force] [--out <dir>]`.
3. Run the game in **borderless windowed** mode on the **primary monitor**, then start `arc-overlay.exe`.
   Startup takes about 10 seconds (map data is loaded and indexed); then an orange pin icon appears in
   the system tray (check the hidden-icons arrow) - that is how you know it is running.
4. Open the in-game map (`M`).

## Tray menu and hotkeys

Right-click the tray icon for a MetaForge-style menu: **Settings…** (first item; double-clicking the
tray icon does the same), **Overlay** on/off; one submenu per category
(Containers, Locations, Quests, ARC, Nature, Events) with a **Show <category>** master switch, **All** /
**None**, and a check mark per subcategory; **Map key** (check **M**, **Mouse back (Mouse4)** and/or
**Mouse forward (Mouse5)**; applied immediately and saved as `map_keys`; other keys set in
`config.toml` are kept); **Debug info**; **Update map data** (downloads in the background, then restarts the app if
anything new arrived); **Open data folder**; **Exit**. Your
choices are saved in `config.toml` and restored on the next start. Hotkeys (change them in
`config.toml`) are shown next to the menu entries:

| Key | Action |
|---|---|
| `Ctrl+F5` | overlay on/off |
| `Ctrl+F6` | Containers on/off |
| `Ctrl+F7` | Locations on/off |
| `Ctrl+F8` | Quests on/off |
| `Ctrl+F9` | ARC on/off |
| `Ctrl+F10` | Nature on/off |
| `Ctrl+F11` | Events on/off |
| `Ctrl+F12` | debug line |

Exit via tray menu -> Exit.

## Settings window

Open it with the tray item **Settings…** or a double click on the tray icon. It runs as a separate
process (`arc-overlay.exe --settings`), has its own log (`arc-overlay-settings.log`), and only one
window exists at a time (starting it again focuses the open one). It contains:

- **Show overlay** on/off.
- **Map key**: a chip per key. Click a chip to remove it; **+ Add…** records the next key or mouse
  side button (`A`-`Z`, `0`-`9`, `F1`-`F24`, `Tab`, `Space`, `Mouse4`, `Mouse5`; `Esc` cancels).
- **Update map data** (progress is shown in the tray tooltip) and **Open data folder**.
- Marker categories with their icons, **All** / **None** per category and a search box.

Changes apply immediately: the overlay picks up `show`, `map_keys`, `detect_interval_ms_closed`,
`detect_interval_ms_open` and `blind_detect` from `config.toml` on the fly, including hand edits.
Regions, hotkeys and marker size still need a restart. A `config.toml` that does not parse is never
overwritten.

## Files

Base directory: the exe's folder. Only if that has no `data/` and the current working directory
does (development via `cargo run`) is the working directory used. The base directory holds `data/`,
`config.toml`, the log `arc-overlay.log` (overwritten on each start) and the settings window's log
`arc-overlay-settings.log` (appended; renamed to `arc-overlay-settings.log.prev` at start once it
exceeds 1 MiB). If startup fails, an error
box shows the reason and the log path.

## Build from source

Requires Rust 1.92+ on Windows.

```powershell
cargo build --release
target\release\arc-overlay-data.exe fetch --all --out target\release\data
target\release\arc-overlay.exe
```

Tests: `cargo test --release`. The detection tests need the Dam reference map
(`cargo run --release --bin arc-overlay-data -- fetch --map dam`) and are skipped without it.

## How it works

The app captures the primary monitor about twice a second. When the highlighted MAP tab is on
screen, it matches FAST/BRIEF features of the map area against a multi-scale pyramid of each
map's reference image (stitched from MetaForge tiles) to find which map is open and its
pan/zoom. Pressing the map key (default `M`, `map_keys` in `config.toml`; read passively via
Raw Input, never blocked or altered) starts a 2 s burst of fast detection that also works
without the tab template (other languages, resolutions, HDR); when it finds the map it saves
what the tab looks like to `data/map_tab_learned.png`, so later the tab check alone is enough.
`blind_detect = false` turns the tab-independent matching and the learning off.
MetaForge marker coordinates are then projected onto the screen and drawn in a
top-most, click-through layered window excluded from capture. Design notes:
[`docs/superpowers/specs`](docs/superpowers/specs/2026-12-09-arc-map-overlay-design.md).

## Settings

Selected `config.toml` fields (next to the exe):

| Field | Default | Meaning |
|---|---|---|
| `blind_detect` | `true` | Allow matching without the MAP tab during a key burst and while a map is shown, and learn the tab look |
| `map_keys` | `["M"]` | Keys that trigger immediate detection (`A`-`Z`, `0`-`9`, `F1`-`F24`, `Tab`, `Escape`, `Space`, or the mouse side buttons `Mouse4` / `MouseBack` / `XButton1` and `Mouse5` / `MouseForward` / `XButton2`); `[]` disables |
| `detect_interval_ms_closed` | `500` | Milliseconds between (cheap, tab-only) checks while no map is shown |
| `detect_interval_ms_open` | `50` | Milliseconds between attempts while tracking an open map |

## Limitations

- Primary monitor only: the game must run on it.
- 16:9 resolutions only: the screen regions (map tab, viewport, panels) are stored as 16:9 screen fractions, so ultrawide or 16:10 layouts won't be detected.
- The game must be in borderless windowed mode (exclusive fullscreen hides the overlay).
- Underground layers (e.g. Spaceport, Blue Gate) are not supported; the overlay shows "map not recognised" there.

## License

[MIT](LICENSE).
