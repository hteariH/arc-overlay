# arc-overlay

Draws MetaForge map markers on top of the ARC Raiders in-game map. Data: https://metaforge.app/arc-raiders

## Setup & Usage

1. Build release binaries:
   ```powershell
   cargo build --release
   ```
2. Fetch map tiles and markers:
   ```powershell
   target\release\arc-overlay-data.exe fetch --all --out target\release\data
   ```
   General data CLI syntax:
   `arc-overlay-data fetch (--map <id> | --all) [--force] [--out <dir>]`
   (`--out` defaults to `data`; maps fetched less than 24 hours ago are skipped unless `--force` is passed.)
3. Run the game in **borderless windowed** mode on the **primary monitor** and start `target\release\arc-overlay.exe`.
   Startup takes about 10 seconds (map data is loaded and indexed) with nothing visible; there is no tray icon, so press `Ctrl+F12` once it has started to confirm it is running (debug text appears).
4. Open the in-game map (`M`). Default hotkeys (edit `config.toml` in the base directory, see step 5, to customize):
   - `Ctrl+F5`: overlay on/off
   - `Ctrl+F12`: debug view on/off
   - Marker groups (in `config.toml` matching order):
     - **Locked** (`Ctrl+F7`, on by default)
     - **Loot** (`Ctrl+F6`, on by default)
     - **Quests** (`Ctrl+F8`, on by default)
     - **Locations** (`Ctrl+F9`, on by default)
     - **ARC** (`Ctrl+F10`, off by default)
     - **Nature** (`Ctrl+F11`, off by default)
     - **Events** (no default hotkey, off by default)
5. Base directory: if the exe's folder contains `data/`, that folder is used; otherwise the **current working directory** is used (whether or not it has `data/`). The base directory holds `data/`, `config.toml` (created with defaults on first run) and the log `arc-overlay.log` (overwritten on each start). If startup fails, an error box shows the reason and the log path. The overlay window is excluded from screen capture (OBS, screenshots) by design.
6. Exit via Task Manager → `arc-overlay` (or `taskkill /im arc-overlay.exe`).

## Limitations

- Primary monitor only: the game must run on it.
- 16:9 resolutions only: the screen regions (map tab, viewport, panels) are stored as 16:9 screen fractions, so ultrawide or 16:10 layouts won't be detected.
- The game must be in borderless windowed mode (exclusive fullscreen hides the overlay).
- Underground layers (e.g. Spaceport, Blue Gate) are not supported; the overlay shows "map not recognised" there.
