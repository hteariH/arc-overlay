# ARC Raiders map overlay — design

Date: 2026-12-09
Status: draft, awaiting user review

## Goal

When the player opens the in-game map in ARC Raiders, show MetaForge map markers (loot
containers, locked rooms, quest points, everything else MetaForge has) drawn directly on top of
the in-game map, at the right places, following the map as it is panned and zoomed.

Non-goals (v1): live player position, item scanner, underground map layers (Spaceport / Blue
Gate underground), marker names on hover (the overlay is click-through), consoles, Overwolf.

## Constraints

- Windows 11, single 3840×2160 monitor, AMD RX 6800. Game runs in **borderless windowed** mode.
- Must not touch the game process: no injection, no memory reads, no input hooks into the game.
  Only screen capture (same mechanism as OBS/Discord) and a separate top-most window. This is the
  safest option with the game's anti-cheat, but not a guarantee.
- Low resource use is a hard requirement (the user rejected Overwolf for this reason).
- Language: **Rust**, single `.exe`, no runtime, no OpenCV dependency.
- Data from MetaForge's public API must be credited: the overlay shows a small
  "data: metaforge.app" label while markers are visible. Free tier is 20 req/min, so data is
  fetched on demand and cached on disk, never per frame.

## Verified facts (spike, 2026-12-09)

- Markers: `GET https://metaforge.app/api/game-map-data?tableID=arc_map_data&mapID=<id>` returns
  `{ "allData": [ { id, lat, lng, mapID, category, subcategory, instanceName,
  behindLockedDoor, lootAreas, eventConditionMask, ... } ] }`. Dam has 8673 markers. Map ids:
  `dam, spaceport, buried-city, blue-gate, stella-montis, riven-tides, pendola-pass`.
  Categories seen: `containers, locations, quests, arc, nature, events`.
- Base map tiles: `https://static.metaforge.app/arc-raiders/maps/<map>/<version>/{z}/{x}/{y}.webp`,
  512×512 px tiles, zoom 0–5 (Dam version `20260112-q85`; Stella Montis uses `{x}_{y}` naming).
  The tile URL template per map comes from MetaForge's site config (JS bundle), so the fetch tool
  keeps a small hard-coded table of tile templates that is updated when MetaForge changes them.
- The MetaForge base map **is the same imagery as the in-game map**. SIFT matching of three 4K
  (downscaled) screenshots against stitched zoom-3 tiles: 35 / 153 / 217 RANSAC inliers, rotation
  0.00°, i.e. a pure scale + translation.
- Marker coordinates map to zoom-3 tile pixels by `px = lng·k, py = lat·k` with k ≈ 0.4612 for
  Dam (no axis flip, offset ≈ 0). This matches `tileExtent/worldExtent ≈ 0.923` from the site
  config × 0.5. The exact per-map affine is computed from the config and checked against known
  icons (extractions, hatches).

## Architecture

One process, `arc-overlay.exe`, plus a separate CLI `arc-overlay-data` for fetching data.

```
capture ──frames──▶ detect ──MapView{map, scale, tx, ty, quality}──▶ overlay (render)
                       ▲                                                  ▲
                    data (reference features, markers, config) ───────────┘
```

### `capture`
- Windows Graphics Capture of the primary monitor (crate `windows-capture`), BGRA frames.
- The overlay window sets `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` so our own markers
  never appear in captured frames (side effect: they also don't appear in the user's OBS/screenshots).
- Rate: ~2 fps while the map is closed, ~30 fps while it is open (configurable).

### `detect`
Pure functions over a frame (testable on screenshots without the game):

1. **Map open?** Normalised cross-correlation of the top tab bar region against a stored template
   of the highlighted `MAP` tab (cut from a 4K screenshot). Cheap, runs every frame.
2. **Where is the map?** Work on the map viewport region at reduced resolution, with the quest
   panel (left) and legend panel (right) masked out (regions defined in config as fractions of
   the screen).
   - *Acquire*: AKAZE features (pure-Rust crate `akaze`, rust-cv) on the frame, matched against
     precomputed features of each map's reference image (ratio test), RANSAC fit of a
     3-parameter transform: uniform scale + translation (rotation is always 0). The best map by inlier
     count wins, which also answers "which location is this" — no OCR or title templates needed.
     The last map is tried first.
   - *Track*: while the map is open, estimate the inter-frame shift with phase correlation
     (`rustfft`) and update translation; if the correlation peak drops (zoom changed, big jump)
     or every N frames, re-acquire.
   - Output `MapView { map_id, scale, tx, ty, quality }`; `quality` = inlier count / peak ratio.
3. Below a quality threshold → no view (show nothing rather than wrong markers).

Fallback if AKAZE quality/speed is insufficient: `opencv` crate (SIFT/ORB) via vcpkg. Decided by
the first milestone's tests, not up front.

### `overlay`
- Borderless, top-most, layered window covering the monitor; `WS_EX_LAYERED | WS_EX_TRANSPARENT
  | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE` (click-through, no taskbar entry, never takes focus).
- Rendering with `tiny-skia` into a BGRA buffer pushed by `UpdateLayeredWindow`; only redrawn
  when the view or filters change. Risk: 4K full-window updates at 30 fps may cost too much — the
  fallback is to size the window to the map viewport only, then to a `wgpu` transparent surface.
- Draws each enabled marker as a small coloured glyph (colour/shape per category group), only
  inside the visible map viewport and outside the masked UI panels. Draws the
  "data: metaforge.app" credit and, in debug mode, the detected map rectangle, quality and fps.
- Shows a small "no data for <map>" hint if a map is recognised as a map screen but no reference
  matches.

### `data`
- Directory next to the exe:
  ```
  data/
    maps/<map_id>/reference.png     stitched base map at a chosen zoom (e.g. z3)
    maps/<map_id>/features.bin      precomputed AKAZE keypoints + descriptors
    maps/<map_id>/markers.json      raw MetaForge markers
    maps/<map_id>/meta.json         tile version, coord→reference-pixel affine, fetched_at
    templates/map_tab_4k.png
  config.toml
  ```
- `arc-overlay-data fetch [--map <id>|--all]`: downloads tiles and markers, stitches the reference,
  computes features and the coordinate affine, writes the files above. Polite: sequential
  requests, user agent `arc-overlay`, respects the 20/min API limit, skips maps fetched within the
  last 24 h unless `--force`.

### `config.toml`
- Category groups → which `category`/`subcategory` values belong to them, colour, glyph, default
  on/off. Initial groups: **Loot** (`containers/*`), **Locked** (`locations/locked_room`,
  `locations/breach_room`, any marker with `behindLockedDoor=true`), **Quests** (`quests/*`),
  **Locations** (extraction, hatch, supply_station, field_depot, raider_camp, …), **ARC**
  (`arc/*`), **Nature** (`nature/*`), **Events** (`events/*`).
- Hotkeys (crate `global-hotkey`, `RegisterHotKey`): toggle overlay, toggle each group, debug view.
  Defaults: `Ctrl+F5` overlay on/off, `Ctrl+F6..F11` groups, `Ctrl+F12` debug. Modifiers avoid
  clashing with game binds.
- UI regions (map viewport, quest panel, legend panel, tab bar) as screen fractions, measured
  from the user's 4K screenshots; scaled for other 16:9 resolutions.

## Error handling

- Game not running / minimised / map closed → overlay is fully transparent, capture slows to 2 fps.
- Low match quality → nothing drawn (never draw misaligned markers).
- Missing data for a map → hint text, log line; app keeps running.
- MetaForge API/tile failure in the fetch tool → clear error, existing cached data is kept.
- All errors logged to `arc-overlay.log` next to the exe; no console window in release builds.

## Testing

- `detect` unit/integration tests on real screenshots in `tests/fixtures/` (full 4K PNGs taken
  by the user at several zooms, map closed / other tabs, at least two maps): asserts map-open
  detection, map id, and that projected positions of known markers (extractions, hatches) land
  within a few pixels of the in-game icons.
- Coordinate affine test: known MetaForge markers vs. their icons on the stitched reference.
- Performance test: acquire < 50 ms, track < 5 ms per frame on 4K input (release build).
- Manual in-game check by the user (only they can run the game).

## Open items

- Need ~10 full-resolution 4K screenshots (files, not pasted — pasting downscales to 2000 px):
  several zoom levels on Dam, at least one other map, plus map closed / inventory tab.
- Event-specific markers (`eventConditionMask`, e.g. snow piles, dig spots) are shown via their
  group toggle only in v1; filtering by the active event is a later feature.
