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
2. Download the map data (a few minutes; repeat to refresh markers, maps fetched in the last 24 h are skipped):
   ```powershell
   cd <extracted folder>
   .\arc-overlay-data.exe fetch --all
   ```
   This creates `data\` next to the exe; marker icons are downloaded into `data\icons\` too (`--all`
   and `--map` include them; `fetch --icons` refreshes only the icons). Syntax:
   `arc-overlay-data fetch (--map <id> | --all | --icons) [--force] [--out <dir>]`.
3. Run the game in **borderless windowed** mode on the **primary monitor**, then start `arc-overlay.exe`.
   Startup takes about 10 seconds (map data is loaded and indexed) with nothing visible; there is no
   tray icon, so press `Ctrl+F12` once it has started to confirm it is running (debug text appears).
4. Open the in-game map (`M`).

## Hotkeys

Edit `config.toml` (created next to the exe on first run) to change them.

| Key | Action | Default |
|---|---|---|
| `Ctrl+F5` | overlay on/off | on |
| `Ctrl+F6` | Loot | on |
| `Ctrl+F7` | Locked | on |
| `Ctrl+F8` | Quests | on |
| `Ctrl+F9` | Locations | on |
| `Ctrl+F10` | ARC | off |
| `Ctrl+F11` | Nature | off |
| — | Events | off |
| `Ctrl+F12` | debug line | off |

Exit via Task Manager → `arc-overlay` (or `taskkill /im arc-overlay.exe`).

## Files

Base directory: if the exe's folder contains `data/`, that folder is used; otherwise the **current
working directory** is used (whether or not it has `data/`). The base directory holds `data/`,
`config.toml` and the log `arc-overlay.log` (overwritten on each start). If startup fails, an error
box shows the reason and the log path.

## Build from source

Requires Rust 1.89+ on Windows.

```powershell
cargo build --release
target\release\arc-overlay-data.exe fetch --all --out target\release\data
target\release\arc-overlay.exe
```

Tests: `cargo test --release`. The detection tests need the Dam reference map
(`cargo run --release --bin arc-overlay-data -- fetch --map dam`) and are skipped without it.

## How it works

The app captures the primary monitor a few times a second. When the highlighted MAP tab is on
screen, it matches FAST/BRIEF features of the map area against a multi-scale pyramid of each
map's reference image (stitched from MetaForge tiles) to find which map is open and its
pan/zoom. MetaForge marker coordinates are then projected onto the screen and drawn in a
top-most, click-through layered window excluded from capture. Design notes:
[`docs/superpowers/specs`](docs/superpowers/specs/2026-12-09-arc-map-overlay-design.md).

## Limitations

- Primary monitor only: the game must run on it.
- 16:9 resolutions only: the screen regions (map tab, viewport, panels) are stored as 16:9 screen fractions, so ultrawide or 16:10 layouts won't be detected.
- The game must be in borderless windowed mode (exclusive fullscreen hides the overlay).
- Underground layers (e.g. Spaceport, Blue Gate) are not supported; the overlay shows "map not recognised" there.

## License

[MIT](LICENSE).
