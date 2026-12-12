# Tray menu and MetaForge icons — design

Date: 2026-12-09. Status: approved in chat ("дизайн подходит").

## Goal

1. arc-overlay lives in the system tray. The tray menu chooses which marker types are shown,
   organised like MetaForge's filter panel, and has Exit.
2. Markers look like MetaForge's: the same icon images on the same coloured pin/square
   backgrounds, instead of our coloured circles/squares/diamonds/triangles.

## Source of truth: the MetaForge catalogue

`assets/metaforge_catalog.json` (committed) holds MetaForge's category config, extracted from
their map page on 2026-12-09: 6 categories (Locations, Containers, ARC, Nature, Events, Quests),
104 subcategories. Per category: `key`, `name`, `variant` (`pin` | `square` | `none`), `bg`,
optional `tint`, optional `icon`. Per subcategory: `key`, `name`, `on` (MetaForge's default
visibility), `icon` (path under `https://static.metaforge.app/arc-raiders/`), optional
`variant`/`bg`/`tint` overriding the category's.

It is embedded with `include_str!` and parsed once at startup. Updating it is a manual
re-extraction (documented in the file's `_source`).

Marker → entry: by `marker.category` and `marker.subcategory`. Subcategory keys are compared
trimmed (MetaForge has `"hornet "`). A subcategory present in the data but missing from the
catalogue becomes a dynamic entry of its category: name = key title-cased (`back-on-top` →
`Back On Top`), category style and category icon (or the category's first subcategory icon if
the category has none), default off — except in Quests, where every quest is a dynamic entry
with the quest icon and default **on** (MetaForge shows quests by default). Markers of unknown
categories are ignored and logged once per category.

## Selection (what is shown)

State, persisted in `config.toml`:

```toml
[show]
overlay = true
[show.categories]          # master switch per category (hotkeys toggle these)
containers = true
locations = true
...
[show.subcategories]       # explicitly enabled subcategory keys per category
containers = ["hurricane_cache", "combat_supplies"]
quests = ["*"]             # "*" = all present
...
```

A marker is drawn when overlay is on, its category switch is on, and its subcategory is
enabled. First run (no `[show]`): category switches all on, subcategories = catalogue `on`
defaults, quests `["*"]`. The old `[[group]]` tables are ignored (config fields get serde
defaults, so an old config.toml still loads; the review's "no defaults" minor is fixed here).

Changes are saved immediately with an atomic write (`config.toml.tmp` + rename).

## Tray

Crate `tray-icon` (+ its `muda` menus), same family as `global-hotkey`; runs on the overlay's
thread, events read from `MenuEvent::receiver()` in the main loop. Tray icon: a 32×32 map-pin
drawn with tiny-skia at startup (no asset). Tooltip: `arc-overlay` + current map or "map closed".

Menu:

```
✔ Overlay                Ctrl+F5
─────────
Containers ▸   ✔ Show Containers   Ctrl+F6
               All / None
               ─────────
               ✔ Hurricane Cache   (subcategories present in the loaded data,
                 Weapon Case        catalogue order, dynamic ones after, A→Z)
               …
Locations ▸    (same; Ctrl+F7)
Quests ▸       (Ctrl+F8)
ARC ▸          (Ctrl+F9)
Nature ▸       (Ctrl+F10)
Events ▸       (Ctrl+F11)
─────────
  Debug info             Ctrl+F12
  Open data folder
  Exit
```

Only subcategories that occur in at least one loaded map appear. Hotkeys and menu stay in sync:
a hotkey updates the check mark, a menu click updates state and redraws. "Exit" saves and ends
the loop (overlay and capture are dropped normally). `taskkill` still works.

Hotkeys: `Ctrl+F5` overlay, `Ctrl+F6`–`F11` category switches in the order above, `Ctrl+F12`
debug; configurable in `[hotkeys]` (`toggle_overlay`, `debug`, `categories.<key>`).

## Icons

Download: `arc-overlay-data fetch` (with `--map`/`--all`) also downloads every catalogue icon
(unique paths, ~100 small PNG/WebP files, ~1 MB) to `data/icons/<path>`; `fetch --icons` does
only that. Existing files are skipped unless `--force`; a failed icon is a warning, not an error.
Same politeness as tiles (sequential, retry on transient errors). Icons are not committed or
shipped in releases (same as map data).

Sprites: at startup, for every catalogue/dynamic entry present in the data, build one
premultiplied tiny-skia `Pixmap` sprite at the marker size and cache it:

- size: `marker_size_px` in config (default 30) at 2160 px screen height, scaled by
  `screen_h / 2160`.
- `pin`: teardrop — circle of diameter `size` with a point below it (total height ≈ 1.3·size),
  filled `bg`, 1.5 px dark outline; anchor = the tip (marker position).
- `square`: rounded square `size`, filled `bg`, dark outline; anchor = centre.
- `none`: icon only, `size`×`size`; anchor = centre.
- icon: decoded with `image`, resized (Lanczos3) to 64 % of `size` (100 % for `none`),
  tinted when `tint` is set (rgb := tint, alpha kept — MetaForge icons are white glyphs),
  centred in the circle/square.
- missing icon file: the shape with the old built-in glyph for that category in white
  (so the app works before icons are fetched; log one hint "run arc-overlay-data fetch --icons").

Render: `render::draw` blits the cached sprite per visible marker (`draw_pixmap` at
anchor-adjusted position) instead of drawing glyph paths. Credit, hint and debug text unchanged.
Panels/viewport clipping in `project::visible` unchanged; it now returns the entry id instead of
a group index.

## Map-open detection: key trigger and blind matching (added 2026-12-10)

The "MAP" tab template (`assets/map_tab.png`) is English-only and tied to 16:9 / SDR. To stop
depending on it:

- **Map found = map open, but blind matching only when it is cheap to justify.** Measured: a
  blind detect on a closed-map 4K frame costs 0.1-0.3 s on 8 threads, so it must not run
  periodically during gameplay. Blind detect (feature matching although the tab template does
  not match) runs only (a) during a key burst and (b) while a map is shown (tracking, ~33 ms).
  Otherwise a tab mismatch is `Closed` exactly as before. Blind `Found` → open; nothing found →
  `Closed` (no "not recognised" hint — that hint is only shown when the tab matched).
- **Self-calibrating tab template.** When a blind detect finds a map (tab did not match), the
  current tab patch is saved as `data/map_tab_learned.png` (96x48 gray, atomic write) and used
  in addition to the embedded template from then on. So after the first M press on a
  non-English UI / other aspect ratio / HDR, the cheap tab check works, including opening the
  map without the key. Learn at most once per 10 s; only from a `Found` with the tab region
  inside the screen.
- **Cadence:** `detect_interval_ms_closed` stays 500 ms (cheap tab check only). `blind_detect:
  bool` (default `true`); `false` disables blind detect and learning entirely.
- **Key trigger:** `map_keys: Vec<String>` (default `["M"]`; empty disables). The overlay window
  registers for keyboard Raw Input with `RIDEV_INPUTSINK` (passive: never consumes or blocks
  keys; the game still gets them). A key-down transition (auto-repeat ignored) of any listed
  key starts a burst: detect now and every `max(detect_interval_ms_open, 150)` ms for 2 s, so
  the map is caught as soon as it is drawn. Key names: `A`–`Z`, `0`–`9`, `F1`–`F24`, `Tab`,
  `Escape`, `Space` (case-insensitive); unknown names are logged and ignored.
- Raw Input registration failure → `warn!`, detection works without the trigger.

## Mouse buttons as map keys; data download from the tray (added 2026-12-10)

- **Mouse map keys.** `map_keys` also accepts `Mouse4` (alias `MouseBack`, `XButton1`, VK 0x05)
  and `Mouse5` (alias `MouseForward`, `XButton2`, VK 0x06). When any configured key is a mouse
  button the overlay window also registers Raw Input for the mouse (usage page 1, usage 2,
  `RIDEV_INPUTSINK`, read-only; never registered when no mouse key is configured).
  `RI_MOUSE_BUTTON_4_DOWN` / `RI_MOUSE_BUTTON_5_DOWN` count as key-down of VK 0x05 / 0x06 (no
  auto-repeat for mouse buttons). Default `map_keys` stays `["M"]`.
- **Tray "Update map data".** A menu item (above "Open data folder") runs the same work as
  `arc-overlay-data fetch --all` (all maps, then icons, no `--force`: maps fetched < 24 h ago
  are skipped) on a background thread, sharing one library function with the CLI. While it
  runs the item is disabled and reads "Updating map data…"; the tray tooltip shows progress
  ("arc-overlay — downloading <map> (i/n)"). Overlay and detection keep running. When it
  finishes:
  - something new was written (any map or icon downloaded) → save config and relaunch the app
    (spawn `current_exe()` after the overlay, tray and hotkeys are dropped, then exit) so the
    new data is loaded;
  - nothing new → tooltip "arc-overlay — map data is up to date" and the item is enabled again;
  - every map failed → tooltip "arc-overlay — data update failed (see log)", item enabled.
- **First run without data.** If `data/` has no loaded maps the app starts anyway (empty
  detector: always `Closed`, nothing drawn), logs a warning and starts the download
  automatically; after it, the relaunch loads the data. If the download fails the app keeps
  running and the tray item can retry.
- **Data location.** The base directory is the exe's directory. Only when that has no `data/`
  and the current directory does (development via `cargo run`) is the current directory used.
  (Previously an installed exe without `data/` used the current directory.)

## Map key choice in the tray (added 2026-12-10)

- Tray submenu **Map key** (placed after the category submenus, before "Update map data") with
  check items **M**, **Mouse back (Mouse4)**, **Mouse forward (Mouse5)**. Each toggles that key's
  membership in `map_keys`; several may be on; none on = key trigger off. Keys in `map_keys` that
  are not among the presets are kept untouched (not shown).
- Membership is compared by virtual-key code (so `mouseback` in config counts as Mouse4); when
  adding, the canonical name is written (`M`, `Mouse4`, `Mouse5`).
- Applied live: the raw-input VK set is replaced and devices re-registered — mouse registered
  only while a mouse VK is configured, keyboard only while a keyboard VK is (removal via
  `RIDEV_REMOVE`); config saved; menu checks synced. Registration failure → `warn!`, the config
  change is still saved.

## Components

| Unit | Responsibility | Depends on |
|---|---|---|
| `catalog.rs` (new) | parse embedded catalogue; resolve marker → `EntryId`; build entry list incl. dynamic ones from loaded markers | serde, markers |
| `selection.rs` (new) | show-state (overlay, category switches, enabled subcats), defaults, `is_shown(EntryId)`, toggles, (de)serialisation into config | catalog |
| `sprites.rs` (new) | build/caches sprites per entry from icon files + style | tiny-skia, image, catalog |
| `tray.rs` (new) | create tray icon + menu from entries; map menu ids ↔ actions; update check marks | tray-icon, selection |
| `config.rs` | drop groups/glyph config; `[show]`, `marker_size_px`, `hotkeys.categories`; serde defaults; atomic save | — |
| `hotkeys.rs` | actions `ToggleOverlay`, `ToggleDebug`, `ToggleCategory(key)` | config |
| `project.rs` / `render.rs` | entry ids and sprite blits | catalog, sprites |
| `fetch.rs` + data CLI | icon download, `--icons` | catalog |
| `app.rs` | wire tray + hotkeys + selection; save on change; Exit | all |

## Error handling

- No icons: fallback sprites + one log hint; tray still lists everything.
- Tray creation fails (e.g. Explorer not running): log a warning and keep running with hotkeys
  only.
- Config write fails: log warning, keep running with in-memory state.

## Testing

- catalog: parses; 6 categories / 104 subcategories; trimmed key match (`"hornet "`); dynamic
  quest and unknown-subcategory entries; unknown category ignored.
- selection: first-run defaults equal catalogue `on`; quests `*`; toggles; TOML round-trip;
  old config with `[[group]]` loads.
- sprites: dimensions and anchors per variant; tint makes a white icon pixel the tint colour;
  missing icon falls back without panicking.
- fetch: icons downloaded to the right paths with a fake source; existing skipped; failure warns.
- tray: the pure menu model (entries → items, ids → actions) is unit-tested; the live tray is
  checked manually (smoke run + user in-game test).
- render fixture example updated: `target/render_mid.png` shows MetaForge-style pins.

## Out of scope

Hover/labels, per-marker info, search, underground layers, auto-update of the catalogue.
