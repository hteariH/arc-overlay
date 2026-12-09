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
3. Run the game in **borderless windowed** mode and start `target\release\arc-overlay.exe`.
4. Open the in-game map (`M`). Default hotkeys (edit `config.toml` next to the exe to customize):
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
5. Logs are written to `arc-overlay.log` next to the exe (or the current working directory if `data/` is there). The overlay window is excluded from screen capture (OBS, screenshots) by design.
6. Exit via Task Manager → `arc-overlay` (or `taskkill /im arc-overlay.exe`).
