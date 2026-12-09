# ARC Raiders Map Overlay Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Rust Windows app that, when the ARC Raiders in-game map is open, draws MetaForge markers on top of it at the right places, following pan and zoom.

**Architecture:** One crate `arc-overlay` with a library (pure, testable logic) and two binaries: `arc-overlay-data` (downloads MetaForge tiles + markers once, builds a reference image per map) and `arc-overlay` (captures the screen, recognises the map with FAST+BRIEF features matched against the reference at many scales, renders markers into a click-through layered window). The transform between the reference image and the screen is a 3-parameter similarity (scale + translation; rotation is always 0).

**Tech Stack:** Rust stable (1.100), `image` 0.25, `imageproc` 0.27 (FAST corners, BRIEF descriptors), `serde`/`serde_json`/`toml`, `ureq` 3, `windows-capture` 2, `windows` 0.62, `global-hotkey` 0.11, `tiny-skia` 0.12, `fontdue` 0.9, `log` + `simplelog`, `anyhow`.

**Spec:** `docs/superpowers/specs/2026-12-09-arc-map-overlay-design.md`

### Deviations from the spec (decided while planning, backed by probes on 2026-12-09)

- **AKAZE → FAST+BRIEF.** The `akaze` crate (0.7) does not compile on stable Rust (its `bitarray 0.2.6` dependency needs nightly). A probe with `imageproc` FAST9 + BRIEF-256 + brute-force ratio test + translation voting per scale level found the correct scale on all three screenshots with 186 / 234 / 284 votes versus ≤ 6 at wrong scales. BRIEF is not rotation-invariant, which is fine because the map never rotates.
- **No `features.bin`, no phase correlation.** Reference features are built at startup (parallel, ~1–2 s). Tracking is the same matcher restricted to the previous scale level ±1, which is cheap enough (~3 levels × 1000 × 8000 Hamming distances) and avoids a second algorithm (`rustfft` dropped).
- **Map identification** is done by trying each map's reference (last-seen map first). No title templates.

## Global Constraints

- Windows 11 only; primary monitor 3840×2160; the game runs borderless windowed. All screen regions are stored as **fractions of the screen** so other 16:9 resolutions work.
- No game-process access: no injection, no memory reads, no input hooks. Screen capture + a separate top-most window only.
- Rust stable, single `.exe` per binary, **no OpenCV**, no runtime dependencies.
- Overlay window: `WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`, and `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` so captured frames never contain our own markers.
- While markers are visible the overlay shows the text `data: metaforge.app` (MetaForge API terms).
- MetaForge API: `https://metaforge.app/api/game-map-data?tableID=arc_map_data&mapID=<id>`; free tier 20 req/min → the data tool makes **one** marker request per map, sequentially, with User-Agent `arc-overlay`, and skips maps fetched < 24 h ago unless `--force`.
- Never draw markers when match quality is below threshold (show nothing rather than wrong markers).
- Default hotkeys: `ctrl+F5` overlay on/off, `ctrl+F6..ctrl+F11` group toggles, `ctrl+F12` debug view.
- Logs go to `arc-overlay.log` next to the exe; release build has no console window.

## File Structure

```
Cargo.toml
.gitignore                         target/, data/, *.log
src/lib.rs                         module declarations only
src/geom.rs                        Similarity, AxisMap, CoordMap, Rect  (pure math)
src/maps.rs                        static catalog of the 7 MetaForge maps (tile URL, extents, zoom)
src/markers.rs                     Marker (serde), load_markers()
src/config.rs                      Config, Group, Regions, defaults, TOML load, group matching
src/fetch.rs                       TileSource trait, HttpTileSource, stitch(), fetch_map()
src/features.rs                    test_pairs(), Features, extract(), hamming()
src/matcher.rs                     RefPyramid, Found, find() — multi-scale voting + LS refine
src/detector.rs                    Detector: map-open gate + per-map pyramids + tracking → MapView
src/mapopen.rs                     MAP-tab template check
src/project.rs                     MapView, project markers to screen, visibility filtering
src/render.rs                      draw glyphs/credit/debug into a tiny_skia::Pixmap
src/text.rs                        fontdue text blitting into a Pixmap
src/capture.rs                     windows-capture wrapper → latest BGRA frame on request
src/overlay.rs                     layered click-through window, present(Pixmap), pump()
src/hotkeys.rs                     global-hotkey registration → Action
src/app.rs                         main loop wiring
src/bin/arc-overlay.rs             entry point (logging, config, app::run)
src/bin/arc-overlay-data.rs        CLI: fetch [--map id | --all] [--force]
assets/map_tab.png                 MAP-tab template (96×48 gray), cut in Task 8
tests/fixtures/dam_far.png         user screenshot, whole map (2000×1125)
tests/fixtures/dam_mid.png         user screenshot, mid zoom
tests/fixtures/dam_near.png        user screenshot, max zoom
tests/detect_dam.rs                integration tests on fixtures (need data/maps/dam)
```

Ground truth for fixtures (measured with OpenCV SIFT in the spike; reference = Dam z3 stitched with 512-px tiles; screen px of the 2000×1125 screenshot = s·ref + t):

| fixture | s | tx | ty |
|---|---|---|---|
| dam_far | 0.313 | 426.7 | 165.4 |
| dam_mid | 0.939 | −363.4 | −411.3 |
| dam_near | 0.938 | −884.7 | 104.2 |

Known point: Raider Hatch at MetaForge `lng≈3095, lat≈1736` is the hatch icon at screen (976, 341) in `dam_mid`, i.e. reference px ≈ (1426, 801).

---

### Task 1: Crate scaffold + geometry

**Files:**
- Create: `Cargo.toml`, `.gitignore`, `src/lib.rs`, `src/geom.rs`

**Interfaces:**
- Produces:
  - `geom::Similarity { s: f64, tx: f64, ty: f64 }` with `apply(&self, (f64,f64)) -> (f64,f64)`, `inverse(&self) -> Similarity`, `then(&self, next: &Similarity) -> Similarity` (apply self, then next), `fit(pairs: &[((f64,f64),(f64,f64))]) -> Option<Similarity>` (least squares src→dst).
  - `geom::AxisMap { scale: f64, offset: f64 }` with `apply(f64) -> f64`.
  - `geom::CoordMap { x: AxisMap /*from lng*/, y: AxisMap /*from lat*/ }` with `from_extents(world: [f64;4], tile: [f64;4], tile_size: f64, zoom: u32, tile_px: f64) -> CoordMap` and `to_ref(lng: f64, lat: f64) -> (f64,f64)`. Extents are `[lat0, lng0, lat1, lng1]`.
  - `geom::Rect { x0: f64, y0: f64, x1: f64, y1: f64 }` with `contains((f64,f64)) -> bool`, `scaled(w: f64, h: f64) -> Rect` (fractions → pixels).

- [ ] **Step 1: Create the crate files**

`Cargo.toml`:
```toml
[package]
name = "arc-overlay"
version = "0.1.0"
edition = "2024"

[dependencies]
anyhow = "1"
image = { version = "0.25", default-features = false, features = ["png", "webp", "jpeg"] }
imageproc = "0.27"
serde = { version = "1", features = ["derive"] }
serde_json = "1"
toml = "1"
ureq = "3"
log = "0.4"
simplelog = "0.12"
tiny-skia = "0.12"
fontdue = "0.9"
global-hotkey = "0.11"
windows-capture = "2"
windows = { version = "0.62", features = [
  "Win32_Foundation", "Win32_Graphics_Gdi", "Win32_UI_WindowsAndMessaging",
  "Win32_System_LibraryLoader", "Win32_UI_HiDpi",
] }

[profile.release]
lto = "thin"
codegen-units = 1

[profile.test]
opt-level = 3   # detection tests on 4K-ish images are too slow unoptimised
```

`.gitignore`:
```
/target
/data
*.log
```

`src/lib.rs`:
```rust
pub mod geom;
```

- [ ] **Step 2: Write failing tests in `src/geom.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, eps: f64) -> bool { (a - b).abs() <= eps }

    #[test]
    fn similarity_apply_inverse_then() {
        let a = Similarity { s: 2.0, tx: 10.0, ty: -4.0 };
        let p = a.apply((3.0, 5.0));
        assert_eq!(p, (16.0, 6.0));
        let back = a.inverse().apply(p);
        assert!(close(back.0, 3.0, 1e-9) && close(back.1, 5.0, 1e-9));
        let b = Similarity { s: 0.5, tx: 1.0, ty: 1.0 };
        let c = a.then(&b);
        assert_eq!(c.apply((3.0, 5.0)), b.apply(a.apply((3.0, 5.0))));
    }

    #[test]
    fn similarity_fit_recovers_transform() {
        let t = Similarity { s: 0.47, tx: -120.0, ty: 33.0 };
        let pairs: Vec<_> = [(0.0, 0.0), (100.0, 0.0), (0.0, 80.0), (55.0, 21.0)]
            .iter().map(|&p| (p, t.apply(p))).collect();
        let f = Similarity::fit(&pairs).unwrap();
        assert!(close(f.s, 0.47, 1e-9) && close(f.tx, -120.0, 1e-6) && close(f.ty, 33.0, 1e-6));
        assert!(Similarity::fit(&pairs[..1]).is_none());
    }

    #[test]
    fn coordmap_dam_matches_spike_measurement() {
        // Dam config from MetaForge (tileExtent values are given as N/32 in the site config).
        let world = [1634.8691424096007, 5260.799310066582, 3292.914501442535, 2848.1510404315172];
        let tile = [1509.4971770749603 / 32.0, 4864.125 / 32.0, 3048.3572746351233 / 32.0, 2625.3233572578824 / 32.0];
        let m = CoordMap::from_extents(world, tile, 256.0, 3, 512.0);
        let (x, y) = m.to_ref(3095.0, 1736.0); // Raider Hatch
        assert!(close(x, 1426.0, 3.0), "x={x}");
        assert!(close(y, 801.0, 3.0), "y={y}");
        assert!(close(m.x.scale, 0.4640, 0.001));
    }

    #[test]
    fn rect_contains_and_scaled() {
        let r = Rect { x0: 0.25, y0: 0.5, x1: 0.75, y1: 1.0 }.scaled(200.0, 100.0);
        assert_eq!(r, Rect { x0: 50.0, y0: 50.0, x1: 150.0, y1: 100.0 });
        assert!(r.contains((50.0, 99.0)) && !r.contains((150.0, 60.0)));
    }
}
```

- [ ] **Step 3: Run and verify it fails**

Run: `cargo test --lib geom`
Expected: compile errors — `Similarity`, `CoordMap`, `Rect` not found.

- [ ] **Step 4: Implement `src/geom.rs` (above the tests)**

```rust
/// dst = s * src + (tx, ty). Rotation is always zero for this game's map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Similarity { pub s: f64, pub tx: f64, pub ty: f64 }

impl Similarity {
    pub fn apply(&self, p: (f64, f64)) -> (f64, f64) { (self.s * p.0 + self.tx, self.s * p.1 + self.ty) }
    pub fn inverse(&self) -> Similarity {
        Similarity { s: 1.0 / self.s, tx: -self.tx / self.s, ty: -self.ty / self.s }
    }
    /// Apply `self` first, then `next`.
    pub fn then(&self, next: &Similarity) -> Similarity {
        Similarity { s: next.s * self.s, tx: next.s * self.tx + next.tx, ty: next.s * self.ty + next.ty }
    }
    /// Least-squares fit of dst = s*src + t. Needs >= 2 distinct points.
    pub fn fit(pairs: &[((f64, f64), (f64, f64))]) -> Option<Similarity> {
        if pairs.len() < 2 { return None; }
        let n = pairs.len() as f64;
        let (mut sx, mut sy, mut dx, mut dy) = (0.0, 0.0, 0.0, 0.0);
        for &((a, b), (c, d)) in pairs { sx += a; sy += b; dx += c; dy += d; }
        let (sx, sy, dx, dy) = (sx / n, sy / n, dx / n, dy / n);
        let (mut num, mut den) = (0.0, 0.0);
        for &((a, b), (c, d)) in pairs {
            let (u, v) = (a - sx, b - sy);
            num += u * (c - dx) + v * (d - dy);
            den += u * u + v * v;
        }
        if den < 1e-9 { return None; }
        let s = num / den;
        Some(Similarity { s, tx: dx - s * sx, ty: dy - s * sy })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AxisMap { pub scale: f64, pub offset: f64 }
impl AxisMap { pub fn apply(&self, v: f64) -> f64 { self.scale * v + self.offset } }

/// MetaForge (lat, lng) → pixels of our stitched reference image.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoordMap { pub x: AxisMap, pub y: AxisMap }

impl CoordMap {
    /// `world`/`tile` are `[lat0, lng0, lat1, lng1]` from the MetaForge map config
    /// (tile extent in zoom-0 units of `tile_size`). `tile_px` is the real pixel size of the
    /// downloaded tiles at `zoom` (MetaForge serves 512-px tiles even when tileSize is 256).
    pub fn from_extents(world: [f64; 4], tile: [f64; 4], tile_size: f64, zoom: u32, tile_px: f64) -> CoordMap {
        let f = 2f64.powi(zoom as i32) * tile_px / tile_size;
        let axis = |w0: f64, w1: f64, t0: f64, t1: f64| {
            let k = (t1 - t0) / (w1 - w0);
            AxisMap { scale: k * f, offset: (t0 - k * w0) * f }
        };
        CoordMap { y: axis(world[0], world[2], tile[0], tile[2]), x: axis(world[1], world[3], tile[1], tile[3]) }
    }
    pub fn to_ref(&self, lng: f64, lat: f64) -> (f64, f64) { (self.x.apply(lng), self.y.apply(lat)) }
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Rect { pub x0: f64, pub y0: f64, pub x1: f64, pub y1: f64 }
impl Rect {
    pub fn contains(&self, p: (f64, f64)) -> bool { p.0 >= self.x0 && p.0 < self.x1 && p.1 >= self.y0 && p.1 < self.y1 }
    pub fn scaled(&self, w: f64, h: f64) -> Rect { Rect { x0: self.x0 * w, y0: self.y0 * h, x1: self.x1 * w, y1: self.y1 * h } }
}
```

- [ ] **Step 5: Run tests**

Run: `cargo test --lib geom`
Expected: 4 passed. (First build downloads all dependencies; that's fine.)

- [ ] **Step 6: Commit**

```bash
git add Cargo.toml Cargo.lock .gitignore src/
git commit -m "feat: crate scaffold and geometry (similarity, MetaForge coord map)"
```

---

### Task 2: Map catalog, markers model, config with category groups

**Files:**
- Create: `src/maps.rs`, `src/markers.rs`, `src/config.rs`
- Modify: `src/lib.rs`

**Interfaces:**
- Consumes: `geom::{CoordMap, Rect}`.
- Produces:
  - `maps::MapDef { id: &'static str, title: &'static str, tile_url: &'static str, tile_size: f64, zoom: u32, world: [f64;4], tile: [f64;4] }`, `maps::MAPS: [MapDef; 7]`, `maps::by_id(&str) -> Option<&'static MapDef>`, `MapDef::coord_map(&self, tile_px: f64) -> CoordMap`, `MapDef::tile_url_for(&self, x: u32, y: u32) -> String`.
  - `markers::Marker { id: String, lat: f64, lng: f64, category: String, subcategory: String, behind_locked_door: bool, instance_name: Option<String> }`, `markers::parse_markers(json: &str) -> anyhow::Result<Vec<Marker>>`, `markers::load_markers(path) -> anyhow::Result<Vec<Marker>>`.
  - `config::Config { groups: Vec<Group>, hotkeys: Hotkeys, regions: Regions, detect_interval_ms_closed: u64, detect_interval_ms_open: u64 }`, `config::Group { name, color: String /*#rrggbb*/, glyph: Glyph, on: bool, hotkey: String, patterns: Vec<String> }`, `config::Glyph { Circle, Square, Diamond, Triangle }`, `config::Hotkeys { toggle_overlay: String, debug: String }`, `config::Regions { tab: Rect, viewport: Rect, detect: Rect, panels: Vec<Rect> }`, `Config::default()`, `Config::load_or_create(path) -> anyhow::Result<Config>`, `Config::group_of(&self, m: &Marker) -> Option<usize>`.

- [ ] **Step 1: Write failing tests**

`src/maps.rs` tests:
```rust
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_has_seven_maps_and_urls() {
        assert_eq!(MAPS.len(), 7);
        let dam = by_id("dam").unwrap();
        assert_eq!(dam.tile_url_for(3, 2),
            "https://static.metaforge.app/arc-raiders/maps/dam/20260112-q85/3/3/2.webp");
        let sm = by_id("stella-montis").unwrap();
        assert_eq!(sm.tile_url_for(1, 4),
            "https://static.metaforge.app/arc-raiders/maps/stella-montis/v3/default/3/1_4.webp");
        assert!(by_id("nope").is_none());
    }
}
```

`src/markers.rs` tests:
```rust
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_metaforge_payload() {
        let json = r#"{"allData":[{"id":"a","lat":2040.55,"lng":3657.3,"zlayers":1,"mapID":"dam",
          "category":"containers","subcategory":"base_container","instanceName":"Generator",
          "behindLockedDoor":false,"lootAreas":null},
          {"id":"b","lat":1,"lng":2,"mapID":"dam","category":"locations","subcategory":"hatch",
          "instanceName":null,"behindLockedDoor":true}]}"#;
        let m = parse_markers(json).unwrap();
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].instance_name.as_deref(), Some("Generator"));
        assert!(m[1].behind_locked_door);
    }
}
```

`src/config.rs` tests:
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::markers::Marker;
    fn mk(cat: &str, sub: &str, locked: bool) -> Marker {
        Marker { id: "x".into(), lat: 0.0, lng: 0.0, category: cat.into(), subcategory: sub.into(),
                 behind_locked_door: locked, instance_name: None }
    }
    #[test]
    fn default_groups_classify_markers() {
        let c = Config::default();
        let name = |m: &Marker| c.group_of(m).map(|i| c.groups[i].name.as_str());
        assert_eq!(name(&mk("containers", "weapon_case", false)), Some("Loot"));
        assert_eq!(name(&mk("containers", "weapon_case", true)), Some("Locked"));
        assert_eq!(name(&mk("locations", "locked_room", false)), Some("Locked"));
        assert_eq!(name(&mk("quests", "espresso", false)), Some("Quests"));
        assert_eq!(name(&mk("locations", "extraction", false)), Some("Locations"));
        assert_eq!(name(&mk("arc", "wasp", false)), Some("ARC"));
        assert_eq!(name(&mk("nature", "moss", false)), Some("Nature"));
        assert_eq!(name(&mk("events", "dig_spot", false)), Some("Events"));
        assert_eq!(name(&mk("weird", "thing", false)), None);
    }
    #[test]
    fn toml_roundtrip_and_load_or_create() {
        let dir = std::env::temp_dir().join(format!("arcov-cfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.toml");
        let _ = std::fs::remove_file(&p);
        let a = Config::load_or_create(&p).unwrap();
        assert!(p.exists());
        let b = Config::load_or_create(&p).unwrap();
        assert_eq!(a, b);
    }
}
```

- [ ] **Step 2: Run and verify failure**

Run: `cargo test --lib`
Expected: compile errors for missing modules/items.

- [ ] **Step 3: Implement**

`src/lib.rs`:
```rust
pub mod config;
pub mod geom;
pub mod maps;
pub mod markers;
```

`src/maps.rs`:
```rust
use crate::geom::CoordMap;

/// One MetaForge map. Values copied from MetaForge's site config (2026-12-09).
/// `world`/`tile` are `[lat0, lng0, lat1, lng1]`; `tile` is in zoom-0 units of `tile_size`.
#[derive(Debug)]
pub struct MapDef {
    pub id: &'static str,
    pub title: &'static str,
    /// Path after the CDN host with `{z}`, `{x}`, `{y}` placeholders.
    pub tile_url: &'static str,
    pub tile_size: f64,
    pub zoom: u32,
    pub world: [f64; 4],
    pub tile: [f64; 4],
}

const CDN: &str = "https://static.metaforge.app";
const STD_WORLD: [f64; 4] = [0.0, 0.0, 16384.0, 16384.0];
const STD_TILE: [f64; 4] = [0.0, 0.0, 512.0, 512.0];

pub static MAPS: [MapDef; 7] = [
    MapDef { id: "dam", title: "DAM BATTLEGROUNDS", tile_url: "/arc-raiders/maps/dam/20260112-q85/{z}/{x}/{y}.webp",
        tile_size: 256.0, zoom: 3,
        world: [1634.8691424096007, 5260.799310066582, 3292.914501442535, 2848.1510404315172],
        tile: [1509.4971770749603 / 32.0, 4864.125 / 32.0, 3048.3572746351233 / 32.0, 2625.3233572578824 / 32.0] },
    MapDef { id: "spaceport", title: "SPACEPORT", tile_url: "/arc-raiders/maps/spaceport/20260114-q85/{z}/{x}/{y}.webp",
        tile_size: 512.0, zoom: 4,
        world: [1781.4843302764823, 2424.75, 3421.448788892414, 5104.75],
        tile: [3416.484711417113 / 32.0, 4478.25 / 32.0, 6437.712566726013 / 32.0, 9413.25 / 32.0] },
    MapDef { id: "buried-city", title: "BURIED CITY", tile_url: "/arc-raiders/maps/buried-city/20260112-q85/{z}/{x}/{y}.webp",
        tile_size: 512.0, zoom: 3, world: STD_WORLD, tile: STD_TILE },
    MapDef { id: "blue-gate", title: "THE BLUE GATE", tile_url: "/arc-raiders/maps/blue-gate/20260112-q85/{z}/{x}/{y}.webp",
        tile_size: 512.0, zoom: 3,
        world: [7416.0, 6553.450942288329, 3439.2663383876925, 9597.991683705897],
        tile: [7456.756734878541 / 32.0, 6538.616405632005 / 32.0, 3438.0041235046288 / 32.0, 9613.10436501387 / 32.0] },
    MapDef { id: "stella-montis", title: "STELLA MONTIS", tile_url: "/arc-raiders/maps/stella-montis/v3/default/{z}/{x}_{y}.webp",
        tile_size: 256.0, zoom: 3,
        world: [3412.0, 2206.0, 1362.0, 4874.0],
        tile: [3599.0 / 32.0, 2071.0 / 32.0, 1288.0 / 32.0, 5081.0 / 32.0] },
    MapDef { id: "riven-tides", title: "RIVEN TIDES", tile_url: "/arc-raiders/maps/riven-tides/20260428-q85/{z}/{x}/{y}.webp",
        tile_size: 512.0, zoom: 3, world: STD_WORLD, tile: STD_TILE },
    MapDef { id: "pendola-pass", title: "PENDOLA PASS", tile_url: "/arc-raiders/maps/pendola-pass/20261005b-satellite/{z}/{x}/{y}.webp",
        tile_size: 512.0, zoom: 3, world: STD_WORLD, tile: STD_TILE },
];

pub fn by_id(id: &str) -> Option<&'static MapDef> { MAPS.iter().find(|m| m.id == id) }

impl MapDef {
    pub fn coord_map(&self, tile_px: f64) -> CoordMap {
        CoordMap::from_extents(self.world, self.tile, self.tile_size, self.zoom, tile_px)
    }
    pub fn tile_url_for(&self, x: u32, y: u32) -> String {
        let path = self.tile_url
            .replace("{z}", &self.zoom.to_string())
            .replace("{x}", &x.to_string())
            .replace("{y}", &y.to_string());
        format!("{CDN}{path}")
    }
}
```
Note: `zoom` for spaceport is 4 because its tile extent is small; all zooms are tunable after the user's screenshots of each map (open item in the spec).

`src/markers.rs`:
```rust
use serde::Deserialize;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Marker {
    pub id: String,
    pub lat: f64,
    pub lng: f64,
    pub category: String,
    pub subcategory: String,
    #[serde(rename = "behindLockedDoor", default)]
    pub behind_locked_door: bool,
    #[serde(rename = "instanceName", default)]
    pub instance_name: Option<String>,
}

#[derive(Deserialize)]
struct Payload { #[serde(rename = "allData")] all_data: Vec<Marker> }

pub fn parse_markers(json: &str) -> anyhow::Result<Vec<Marker>> {
    Ok(serde_json::from_str::<Payload>(json)?.all_data)
}

pub fn load_markers(path: &Path) -> anyhow::Result<Vec<Marker>> {
    parse_markers(&std::fs::read_to_string(path)?)
}
```

`src/config.rs`:
```rust
use crate::{geom::Rect, markers::Marker};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Glyph { Circle, Square, Diamond, Triangle }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub name: String,
    pub color: String,
    pub glyph: Glyph,
    pub on: bool,
    pub hotkey: String,
    /// "category/subcategory", "category/*", or "locked" (behindLockedDoor == true).
    pub patterns: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hotkeys { pub toggle_overlay: String, pub debug: String }

/// All rects are fractions of the screen (0..1), measured on the 16:9 map screen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Regions {
    /// The highlighted "MAP" tab button in the top bar.
    pub tab: Rect,
    /// Where the map image is visible.
    pub viewport: Rect,
    /// Sub-area used for recognition (between the quest panel and the legend).
    pub detect: Rect,
    /// UI panels drawn over the map: no markers here.
    pub panels: Vec<Rect>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    pub detect_interval_ms_closed: u64,
    pub detect_interval_ms_open: u64,
    pub hotkeys: Hotkeys,
    pub regions: Regions,
    #[serde(rename = "group")]
    pub groups: Vec<Group>,
}

fn g(name: &str, color: &str, glyph: Glyph, on: bool, hotkey: &str, patterns: &[&str]) -> Group {
    Group { name: name.into(), color: color.into(), glyph, on, hotkey: hotkey.into(),
            patterns: patterns.iter().map(|s| s.to_string()).collect() }
}

impl Default for Config {
    fn default() -> Self {
        // Fractions measured on the user's map screenshots (2000×1125 downscale of 3840×2160).
        let r = |x0: f64, y0: f64, x1: f64, y1: f64| Rect { x0: x0 / 2000.0, y0: y0 / 1125.0, x1: x1 / 2000.0, y1: y1 / 1125.0 };
        Config {
            detect_interval_ms_closed: 500,
            detect_interval_ms_open: 50,
            hotkeys: Hotkeys { toggle_overlay: "ctrl+F5".into(), debug: "ctrl+F12".into() },
            regions: Regions {
                tab: r(975.0, 24.0, 1063.0, 68.0),
                viewport: r(50.0, 117.0, 1950.0, 1008.0),
                detect: r(540.0, 118.0, 1560.0, 1007.0),
                panels: vec![r(50.0, 117.0, 537.0, 1008.0), r(1568.0, 135.0, 1936.0, 878.0)],
            },
            groups: vec![
                g("Locked", "#ff3b3b", Glyph::Diamond, true, "ctrl+F7", &["locked", "locations/locked_room", "locations/breach_room"]),
                g("Loot", "#ffc800", Glyph::Circle, true, "ctrl+F6", &["containers/*"]),
                g("Quests", "#ff3cff", Glyph::Triangle, true, "ctrl+F8", &["quests/*"]),
                g("Locations", "#00e5ff", Glyph::Square, true, "ctrl+F9", &["locations/*"]),
                g("ARC", "#ff7a00", Glyph::Triangle, false, "ctrl+F10", &["arc/*"]),
                g("Nature", "#5cff5c", Glyph::Circle, false, "ctrl+F11", &["nature/*"]),
                g("Events", "#b0b0ff", Glyph::Square, false, "", &["events/*"]),
            ],
        }
    }
}

fn matches(p: &str, m: &Marker) -> bool {
    if p == "locked" { return m.behind_locked_door; }
    match p.split_once('/') {
        Some((c, "*")) => c == m.category,
        Some((c, s)) => c == m.category && s == m.subcategory.trim(),
        None => false,
    }
}

impl Config {
    /// First group (in config order) with a matching pattern.
    pub fn group_of(&self, m: &Marker) -> Option<usize> {
        self.groups.iter().position(|g| g.patterns.iter().any(|p| matches(p, m)))
    }
    pub fn load_or_create(path: &Path) -> anyhow::Result<Config> {
        if path.exists() {
            Ok(toml::from_str(&std::fs::read_to_string(path)?)?)
        } else {
            let c = Config::default();
            std::fs::write(path, toml::to_string_pretty(&c)?)?;
            Ok(c)
        }
    }
}
```
Note `.trim()` on subcategory: MetaForge data contains `"hornet "` with a trailing space.

- [ ] **Step 4: Run tests**

Run: `cargo test --lib`
Expected: all pass (geom 4, maps 1, markers 1, config 2).

- [ ] **Step 5: Commit**

```bash
git add src/
git commit -m "feat: map catalog, MetaForge marker model, config with category groups"
```

---

### Task 3: Data tool — download tiles, stitch reference, save markers

**Files:**
- Create: `src/fetch.rs`, `src/bin/arc-overlay-data.rs`
- Modify: `src/lib.rs` (add `pub mod fetch;`)

**Interfaces:**
- Consumes: `maps::{MapDef, MAPS, by_id}`, `markers::parse_markers`.
- Produces:
  - `fetch::TileSource` trait: `fn tile(&self, url: &str) -> anyhow::Result<Option<Vec<u8>>>` (`Ok(None)` = 404).
  - `fetch::HttpTileSource` (ureq).
  - `fetch::stitch(tiles: &[(u32, u32, image::RgbImage)]) -> (image::RgbImage, u32 /*tile_px*/)`.
  - `fetch::MapMeta { map_id: String, tile_px: f64, width: u32, height: u32, fetched_at_unix: u64 }` (serde JSON).
  - `fetch::fetch_map(def: &MapDef, src: &dyn TileSource, out_root: &Path, force: bool) -> anyhow::Result<()>` writing `out_root/maps/<id>/{reference.png, markers.json, meta.json}`.
  - `fetch::map_dir(root: &Path, id: &str) -> PathBuf`.

- [ ] **Step 1: Write failing tests in `src/fetch.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};
    use std::collections::HashMap;

    struct Fake { tiles: HashMap<String, Vec<u8>>, markers: String }
    impl TileSource for Fake {
        fn tile(&self, url: &str) -> anyhow::Result<Option<Vec<u8>>> {
            if url.contains("game-map-data") { return Ok(Some(self.markers.clone().into_bytes())); }
            Ok(self.tiles.get(url).cloned())
        }
    }
    fn png(color: [u8; 3]) -> Vec<u8> {
        let img = RgbImage::from_pixel(4, 4, Rgb(color));
        let mut buf = std::io::Cursor::new(Vec::new());
        img.write_to(&mut buf, image::ImageFormat::Png).unwrap();
        buf.into_inner()
    }

    #[test]
    fn stitch_places_tiles_by_index() {
        let t = |c| RgbImage::from_pixel(4, 4, Rgb(c));
        let (img, px) = stitch(&[(1, 0, t([255, 0, 0])), (0, 1, t([0, 255, 0]))]);
        assert_eq!((img.width(), img.height(), px), (8, 8, 4));
        assert_eq!(img.get_pixel(5, 1), &Rgb([255, 0, 0]));
        assert_eq!(img.get_pixel(1, 5), &Rgb([0, 255, 0]));
        assert_eq!(img.get_pixel(1, 1), &Rgb([0, 0, 0]));
    }

    #[test]
    fn fetch_map_writes_reference_markers_meta() {
        let def = crate::maps::by_id("buried-city").unwrap();
        let mut tiles = HashMap::new();
        tiles.insert(def.tile_url_for(0, 0), png([10, 20, 30]));
        tiles.insert(def.tile_url_for(2, 1), png([40, 50, 60]));
        let fake = Fake { tiles, markers: r#"{"allData":[]}"#.into() };
        let root = std::env::temp_dir().join(format!("arcov-fetch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        fetch_map(def, &fake, &root, false).unwrap();
        let dir = map_dir(&root, "buried-city");
        let img = image::open(dir.join("reference.png")).unwrap();
        assert_eq!((img.width(), img.height()), (12, 8));
        let meta: MapMeta = serde_json::from_str(&std::fs::read_to_string(dir.join("meta.json")).unwrap()).unwrap();
        assert_eq!(meta.tile_px, 4.0);
        assert!(dir.join("markers.json").exists());
    }
}
```

- [ ] **Step 2: Run and verify failure**

Run: `cargo test --lib fetch`
Expected: compile errors (module/items missing).

- [ ] **Step 3: Implement `src/fetch.rs`**

```rust
use crate::maps::MapDef;
use anyhow::Context;
use image::RgbImage;
use serde::{Deserialize, Serialize};
use std::{path::{Path, PathBuf}, time::{Duration, SystemTime, UNIX_EPOCH}};

pub trait TileSource {
    /// Ok(None) when the server says 404 (tile outside the map).
    fn tile(&self, url: &str) -> anyhow::Result<Option<Vec<u8>>>;
}

pub struct HttpTileSource { agent: ureq::Agent }
impl HttpTileSource {
    pub fn new() -> Self {
        let cfg = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .user_agent("arc-overlay")
            .build();
        HttpTileSource { agent: cfg.into() }
    }
}
impl TileSource for HttpTileSource {
    fn tile(&self, url: &str) -> anyhow::Result<Option<Vec<u8>>> {
        match self.agent.get(url).call() {
            Ok(mut r) => Ok(Some(r.body_mut().with_config().limit(64 << 20).read_to_vec()?)),
            Err(ureq::Error::StatusCode(404)) | Err(ureq::Error::StatusCode(403)) => Ok(None),
            Err(e) => Err(e).with_context(|| format!("GET {url}")),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct MapMeta { pub map_id: String, pub tile_px: f64, pub width: u32, pub height: u32, pub fetched_at_unix: u64 }

pub fn map_dir(root: &Path, id: &str) -> PathBuf { root.join("maps").join(id) }

/// Tiles are placed at (x*tile_px, y*tile_px); canvas covers the max index present.
pub fn stitch(tiles: &[(u32, u32, RgbImage)]) -> (RgbImage, u32) {
    let px = tiles.first().map(|t| t.2.width()).unwrap_or(0);
    let w = tiles.iter().map(|t| t.0 + 1).max().unwrap_or(0) * px;
    let h = tiles.iter().map(|t| t.1 + 1).max().unwrap_or(0) * px;
    let mut out = RgbImage::new(w, h);
    for (x, y, t) in tiles {
        image::imageops::replace(&mut out, t, (*x * px) as i64, (*y * px) as i64);
    }
    (out, px)
}

fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() }

pub fn fetch_map(def: &MapDef, src: &dyn TileSource, root: &Path, force: bool) -> anyhow::Result<()> {
    let dir = map_dir(root, def.id);
    let meta_path = dir.join("meta.json");
    if !force {
        if let Ok(s) = std::fs::read_to_string(&meta_path) {
            let m: MapMeta = serde_json::from_str(&s)?;
            if now().saturating_sub(m.fetched_at_unix) < 24 * 3600 {
                log::info!("{}: fetched < 24h ago, skipping (use --force)", def.id);
                return Ok(());
            }
        }
    }
    std::fs::create_dir_all(&dir)?;
    let n = 1u32 << def.zoom;
    let mut tiles = Vec::new();
    for x in 0..n {
        for y in 0..n {
            if let Some(bytes) = src.tile(&def.tile_url_for(x, y))? {
                let img = image::load_from_memory(&bytes).with_context(|| format!("decode tile {x},{y}"))?;
                tiles.push((x, y, img.to_rgb8()));
            }
        }
    }
    anyhow::ensure!(!tiles.is_empty(), "{}: no tiles found", def.id);
    let (reference, tile_px) = stitch(&tiles);
    reference.save(dir.join("reference.png"))?;

    let url = format!("https://metaforge.app/api/game-map-data?tableID=arc_map_data&mapID={}", def.id);
    let body = src.tile(&url)?.context("markers endpoint returned 404")?;
    let json = String::from_utf8(body)?;
    let count = crate::markers::parse_markers(&json)?.len(); // validate before saving
    std::fs::write(dir.join("markers.json"), &json)?;

    let meta = MapMeta { map_id: def.id.into(), tile_px: tile_px as f64, width: reference.width(),
                         height: reference.height(), fetched_at_unix: now() };
    std::fs::write(&meta_path, serde_json::to_string_pretty(&meta)?)?;
    log::info!("{}: {} tiles, {}x{} reference, {} markers", def.id, tiles.len(), meta.width, meta.height, count);
    Ok(())
}
```

`src/bin/arc-overlay-data.rs`:
```rust
use arc_overlay::{fetch, maps};
use std::path::PathBuf;

fn main() -> anyhow::Result<()> {
    simplelog::TermLogger::init(log::LevelFilter::Info, Default::default(),
        simplelog::TerminalMode::Mixed, simplelog::ColorChoice::Auto)?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    anyhow::ensure!(args.first().map(String::as_str) == Some("fetch"),
        "usage: arc-overlay-data fetch (--map <id> | --all) [--force] [--out <dir>]");
    let force = args.iter().any(|a| a == "--force");
    let out = args.iter().position(|a| a == "--out").and_then(|i| args.get(i + 1))
        .map(PathBuf::from).unwrap_or_else(|| PathBuf::from("data"));
    let ids: Vec<&str> = if args.iter().any(|a| a == "--all") {
        maps::MAPS.iter().map(|m| m.id).collect()
    } else {
        let i = args.iter().position(|a| a == "--map").ok_or_else(|| anyhow::anyhow!("--map <id> or --all"))?;
        vec![args.get(i + 1).ok_or_else(|| anyhow::anyhow!("--map needs an id"))?.as_str()]
    };
    let src = fetch::HttpTileSource::new();
    for id in ids {
        let def = maps::by_id(id).ok_or_else(|| anyhow::anyhow!("unknown map {id}"))?;
        if let Err(e) = fetch::fetch_map(def, &src, &out, force) {
            log::error!("{id}: {e:#} (existing data kept)");
        }
    }
    Ok(())
}
```

- [ ] **Step 4: Run tests**

Run: `cargo test --lib fetch`
Expected: 2 passed.

- [ ] **Step 5: Real fetch of Dam and sanity check**

Run: `cargo run --release --bin arc-overlay-data -- fetch --map dam`
Expected log: `dam: <N> tiles, <W>x<H> reference, 8673 markers` (marker count may have changed slightly). Open `data/maps/dam/reference.png` and confirm it shows the Dam map. Then also run `-- fetch --all` and confirm each map logs a reference size; note any map whose reference is smaller than ~1500 px on a side (zoom needs raising in `maps.rs`).

- [ ] **Step 6: Commit**

```bash
git add src/
git commit -m "feat: arc-overlay-data fetch tool (tiles, stitched reference, markers)"
```

---

### Task 4: Features — FAST corners + BRIEF descriptors

**Files:**
- Create: `src/features.rs`
- Modify: `src/lib.rs` (add `pub mod features;`)

**Interfaces:**
- Produces:
  - `features::Pairs` = `Vec<imageproc::binary_descriptors::brief::TestPair>`; `features::test_pairs() -> Pairs` (deterministic, seed fixed, 256 pairs).
  - `features::Features { pub pts: Vec<(f32, f32)>, pub desc: Vec<[u128; 2]> }`.
  - `features::extract(img: &image::GrayImage, max: usize, pairs: &Pairs) -> Features`.
  - `features::hamming(a: &[u128; 2], b: &[u128; 2]) -> u32`.

- [ ] **Step 1: Write failing tests**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use image::{GrayImage, Luma};

    fn checker() -> GrayImage {
        GrayImage::from_fn(200, 160, |x, y| Luma([if ((x / 13) + (y / 9)) % 2 == 0 { 30 } else { 220 }]))
    }

    #[test]
    fn pairs_are_deterministic_and_in_patch() {
        let a = test_pairs();
        assert_eq!(a, test_pairs());
        assert_eq!(a.len(), 256);
        assert!(a.iter().all(|p| p.p0.x <= 31 && p.p0.y <= 31 && p.p1.x <= 31 && p.p1.y <= 31));
    }

    #[test]
    fn extract_finds_corners_and_same_patch_matches_itself() {
        let pairs = test_pairs();
        let f = extract(&checker(), 500, &pairs);
        assert!(f.pts.len() > 20, "got {}", f.pts.len());
        assert_eq!(f.pts.len(), f.desc.len());
        assert_eq!(hamming(&f.desc[0], &f.desc[0]), 0);
        // shifted copy: descriptors of the same physical corner must be identical
        let img = checker();
        let shifted = image::imageops::crop_imm(&img, 26, 18, 174, 142).to_image();
        let g = extract(&shifted, 500, &pairs);
        let hit = f.pts.iter().zip(&f.desc).any(|(p, d)| {
            g.pts.iter().zip(&g.desc).any(|(q, e)| (p.0 - 26.0 - q.0).abs() < 0.5 && (p.1 - 18.0 - q.1).abs() < 0.5 && hamming(d, e) == 0)
        });
        assert!(hit);
    }
}
```

- [ ] **Step 2: Run and verify failure**

Run: `cargo test --lib features`
Expected: compile errors.

- [ ] **Step 3: Implement `src/features.rs`**

```rust
use image::GrayImage;
use imageproc::{binary_descriptors::brief::{brief, TestPair}, corners::corners_fast9, point::Point};
use std::collections::HashMap;

pub type Pairs = Vec<TestPair>;

const FAST_THRESHOLD: u8 = 20;
const CELL: u32 = 12;     // one corner per 12×12 cell (spreads features over the image)
const MARGIN: u32 = 20;   // BRIEF needs a 31×31 patch + smoothing radius

pub struct Features { pub pts: Vec<(f32, f32)>, pub desc: Vec<[u128; 2]> }

/// 256 test pairs in a 32×32 patch, Gaussian around the centre (sigma 6.6), fixed seed.
/// Screen and reference MUST use the same pairs.
pub fn test_pairs() -> Pairs {
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = || { state ^= state << 13; state ^= state >> 7; state ^= state << 17; (state >> 11) as f64 / (1u64 << 53) as f64 };
    let mut gauss = || {
        let (u1, u2) = (next().max(1e-12), next());
        (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
    };
    let mut coord = || (16.0 + 6.6 * gauss()).round().clamp(1.0, 31.0) as u32;
    (0..256).map(|_| TestPair { p0: Point::new(coord(), coord()), p1: Point::new(coord(), coord()) }).collect()
}

pub fn extract(img: &GrayImage, max: usize, pairs: &Pairs) -> Features {
    let (w, h) = img.dimensions();
    if w <= 2 * MARGIN || h <= 2 * MARGIN { return Features { pts: vec![], desc: vec![] }; }
    let mut best: HashMap<(u32, u32), imageproc::corners::Corner> = HashMap::new();
    for c in corners_fast9(img, FAST_THRESHOLD) {
        if c.x < MARGIN || c.y < MARGIN || c.x + MARGIN >= w || c.y + MARGIN >= h { continue; }
        let e = best.entry((c.x / CELL, c.y / CELL)).or_insert(c);
        if c.score > e.score { *e = c; }
    }
    let mut corners: Vec<_> = best.into_values().collect();
    corners.sort_by(|a, b| b.score.total_cmp(&a.score).then((a.y, a.x).cmp(&(b.y, b.x))));
    corners.truncate(max);
    let kps: Vec<Point<u32>> = corners.iter().map(|c| Point::new(c.x, c.y)).collect();
    let (descs, _) = brief(img, &kps, 256, Some(pairs)).expect("brief: keypoints are inside margins");
    let pts = descs.iter().map(|d| (d.corner.x as f32, d.corner.y as f32)).collect();
    let desc = descs.iter().map(|d| [d.bits[0], d.bits[1]]).collect();
    Features { pts, desc }
}

#[inline]
pub fn hamming(a: &[u128; 2], b: &[u128; 2]) -> u32 { (a[0] ^ b[0]).count_ones() + (a[1] ^ b[1]).count_ones() }
```

- [ ] **Step 4: Run tests**

Run: `cargo test --lib features`
Expected: 2 passed.

- [ ] **Step 5: Commit**

```bash
git add src/
git commit -m "feat: FAST+BRIEF feature extraction with deterministic test pairs"
```

---

### Task 5: Matcher — find the map in a screen crop (multi-scale voting + refine)

**Files:**
- Create: `src/matcher.rs`, `tests/detect_dam.rs`, `tests/fixtures/dam_far.png`, `tests/fixtures/dam_mid.png`, `tests/fixtures/dam_near.png`
- Modify: `src/lib.rs` (add `pub mod matcher;`)

**Interfaces:**
- Consumes: `features::{Features, Pairs, extract, hamming, test_pairs}`, `geom::Similarity`.
- Produces:
  - `matcher::RefPyramid { pub levels: Vec<Level> }`, `matcher::Level { pub scale: f64, pub feats: Features }`, `RefPyramid::build(reference: &image::GrayImage, pairs: &Pairs) -> RefPyramid` (scales 0.10 × 1.15^k up to ≤ 1.25).
  - `matcher::Found { pub ref_to_work: Similarity, pub votes: usize, pub level: usize }`.
  - `matcher::find(work: &Features, pyr: &RefPyramid, levels: std::ops::Range<usize>) -> Option<Found>`; returns `None` if best votes < `MIN_VOTES` (= 25).
  - `matcher::WORK_WIDTH: u32 = 1000` and `matcher::to_work(screen: &image::GrayImage, detect: &geom::Rect /*pixels*/) -> (image::GrayImage, Similarity /*screen→work*/)`.

- [ ] **Step 1: Copy fixtures**

```bash
mkdir -p tests/fixtures
cp "C:/Users/aberk/.t3/userdata/attachments/0df6b82c-c040-455f-ac95-5abb48d98432-27fdcf14-8f0f-420b-9472-b9dad09580a5.png" tests/fixtures/dam_far.png
cp "C:/Users/aberk/.t3/userdata/attachments/0df6b82c-c040-455f-ac95-5abb48d98432-f9b9b66f-8a2a-4458-843c-4c886f961730.png" tests/fixtures/dam_mid.png
cp "C:/Users/aberk/.t3/userdata/attachments/0df6b82c-c040-455f-ac95-5abb48d98432-a15ea048-7120-4e7d-b612-1eedecbd507d.png" tests/fixtures/dam_near.png
```

- [ ] **Step 2: Write failing integration test `tests/detect_dam.rs`**

```rust
use arc_overlay::{config::Config, features::{extract, test_pairs}, geom::Similarity, matcher::{self, RefPyramid}};
use std::sync::OnceLock;

fn reference() -> &'static RefPyramid {
    static P: OnceLock<RefPyramid> = OnceLock::new();
    P.get_or_init(|| {
        let path = "data/maps/dam/reference.png";
        let img = image::open(path).unwrap_or_else(|_| panic!(
            "{path} missing: run `cargo run --release --bin arc-overlay-data -- fetch --map dam` first")).to_luma8();
        RefPyramid::build(&img, &test_pairs())
    })
}

/// Returns the reference→screen transform for a fixture, or None.
fn locate(fixture: &str) -> Option<(Similarity, usize)> {
    let screen = image::open(format!("tests/fixtures/{fixture}")).unwrap().to_luma8();
    let (w, h) = screen.dimensions();
    let detect = Config::default().regions.detect.scaled(w as f64, h as f64);
    let (work, screen_to_work) = matcher::to_work(&screen, &detect);
    let feats = extract(&work, 1500, &test_pairs());
    let pyr = reference();
    let found = matcher::find(&feats, pyr, 0..pyr.levels.len())?;
    Some((found.ref_to_work.then(&screen_to_work.inverse()), found.votes))
}

fn check(fixture: &str, s: f64, tx: f64, ty: f64) {
    let (t, votes) = locate(fixture).expect("map not found");
    assert!((t.s / s - 1.0).abs() < 0.02, "{fixture}: s={} want {s} (votes {votes})", t.s);
    assert!((t.tx - tx).abs() < 6.0 && (t.ty - ty).abs() < 6.0, "{fixture}: t=({},{}) want ({tx},{ty})", t.tx, t.ty);
}

#[test] fn finds_far() { check("dam_far.png", 0.313, 426.7, 165.4); }
#[test] fn finds_mid() { check("dam_mid.png", 0.939, -363.4, -411.3); }
#[test] fn finds_near() { check("dam_near.png", 0.938, -884.7, 104.2); }

#[test]
fn hatch_marker_lands_on_hatch_icon() {
    let (t, _) = locate("dam_mid.png").unwrap();
    let cm = arc_overlay::maps::by_id("dam").unwrap().coord_map(512.0);
    let p = t.apply(cm.to_ref(3095.0, 1736.0));
    assert!((p.0 - 976.0).abs() < 8.0 && (p.1 - 341.0).abs() < 8.0, "hatch at {p:?}");
}

#[test]
fn random_noise_is_not_the_map() {
    let noise = image::GrayImage::from_fn(1000, 870, |x, y| image::Luma([((x * 7919 + y * 104729) % 251) as u8]));
    let feats = extract(&noise, 1500, &test_pairs());
    let pyr = reference();
    assert!(matcher::find(&feats, pyr, 0..pyr.levels.len()).is_none());
}
```

- [ ] **Step 3: Run and verify failure**

Run: `cargo test --test detect_dam`
Expected: compile error — `matcher` missing.

- [ ] **Step 4: Implement `src/matcher.rs`**

```rust
use crate::{features::{extract, hamming, Features, Pairs}, geom::{Rect, Similarity}};
use image::{imageops, GrayImage};
use std::{collections::HashMap, ops::Range};

pub const WORK_WIDTH: u32 = 1000;
pub const MIN_VOTES: usize = 25;
const REF_FEATURES: usize = 8000;
const MAX_HAMMING: u32 = 60;
const RATIO: f32 = 0.8;
const BIN: f32 = 4.0;       // translation vote bin, level pixels
const INLIER_PX: f32 = 6.0; // match counts as inlier if within this of the voted shift

pub struct Level { pub scale: f64, pub feats: Features }
pub struct RefPyramid { pub levels: Vec<Level> }

impl RefPyramid {
    pub fn build(reference: &GrayImage, pairs: &Pairs) -> RefPyramid {
        let mut scales = vec![];
        let mut s = 0.10f64;
        while s <= 1.25 { scales.push(s); s *= 1.15; }
        let levels = std::thread::scope(|sc| {
            let hs: Vec<_> = scales.iter().map(|&s| sc.spawn(move || {
                let (w, h) = ((reference.width() as f64 * s) as u32, (reference.height() as f64 * s) as u32);
                let img = imageops::resize(reference, w, h, imageops::FilterType::Triangle);
                Level { scale: s, feats: extract(&img, REF_FEATURES, pairs) }
            })).collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        RefPyramid { levels }
    }
}

pub struct Found { pub ref_to_work: Similarity, pub votes: usize, pub level: usize }

/// Crop the detect rect (pixels) out of the screen and scale it to WORK_WIDTH wide.
pub fn to_work(screen: &GrayImage, detect: &Rect) -> (GrayImage, Similarity) {
    let (x0, y0) = (detect.x0.max(0.0) as u32, detect.y0.max(0.0) as u32);
    let w = (detect.x1 as u32).min(screen.width()).saturating_sub(x0);
    let h = (detect.y1 as u32).min(screen.height()).saturating_sub(y0);
    let crop = imageops::crop_imm(screen, x0, y0, w, h).to_image();
    let k = WORK_WIDTH as f64 / w as f64;
    let work = imageops::resize(&crop, WORK_WIDTH, (h as f64 * k).round() as u32, imageops::FilterType::Triangle);
    (work, Similarity { s: k, tx: -(x0 as f64) * k, ty: -(y0 as f64) * k })
}

/// Ratio-test matches work→level as (work_pt, level_pt).
fn matches(work: &Features, lvl: &Features) -> Vec<((f32, f32), (f32, f32))> {
    let mut out = Vec::new();
    for (wp, wd) in work.pts.iter().zip(&work.desc) {
        let (mut b1, mut b2, mut bi) = (u32::MAX, u32::MAX, 0usize);
        for (i, ld) in lvl.desc.iter().enumerate() {
            let d = hamming(wd, ld);
            if d < b1 { b2 = b1; b1 = d; bi = i; } else if d < b2 { b2 = d; }
        }
        if b1 <= MAX_HAMMING && (b1 as f32) < RATIO * b2 as f32 { out.push((*wp, lvl.pts[bi])); }
    }
    out
}

/// Best shift (level - work) by voting into BIN-sized cells (3×3 neighbourhood smoothing).
fn vote(ms: &[((f32, f32), (f32, f32))]) -> Option<((f32, f32), usize)> {
    let mut votes: HashMap<(i32, i32), usize> = HashMap::new();
    for (w, l) in ms {
        let (cx, cy) = (((l.0 - w.0) / BIN).floor() as i32, ((l.1 - w.1) / BIN).floor() as i32);
        for ox in -1..=1 { for oy in -1..=1 { *votes.entry((cx + ox, cy + oy)).or_default() += 1; } }
    }
    let (&(cx, cy), _) = votes.iter().max_by_key(|(k, v)| (**v, std::cmp::Reverse(**k)))?;
    let shift = ((cx as f32 + 0.5) * BIN, (cy as f32 + 0.5) * BIN);
    let inl = ms.iter().filter(|(w, l)| ((l.0 - w.0) - shift.0).abs() <= INLIER_PX && ((l.1 - w.1) - shift.1).abs() <= INLIER_PX).count();
    Some((shift, inl))
}

pub fn find(work: &Features, pyr: &RefPyramid, levels: Range<usize>) -> Option<Found> {
    let mut best: Option<(usize, (f32, f32), Vec<((f32, f32), (f32, f32))>, usize)> = None;
    for li in levels.start..levels.end.min(pyr.levels.len()) {
        let ms = matches(work, &pyr.levels[li].feats);
        if let Some((shift, inl)) = vote(&ms) {
            if best.as_ref().map_or(true, |b| inl > b.3) { best = Some((li, shift, ms, inl)); }
        }
    }
    let (li, shift, ms, votes) = best?;
    if votes < MIN_VOTES { return None; }
    // Refine: least squares ref = s*work + t on inliers, with level px converted to ref px.
    let sc = pyr.levels[li].scale;
    let pairs: Vec<_> = ms.iter()
        .filter(|(w, l)| ((l.0 - w.0) - shift.0).abs() <= INLIER_PX && ((l.1 - w.1) - shift.1).abs() <= INLIER_PX)
        .map(|(w, l)| ((w.0 as f64, w.1 as f64), (l.0 as f64 / sc, l.1 as f64 / sc)))
        .collect();
    let work_to_ref = Similarity::fit(&pairs)?;
    Some(Found { ref_to_work: work_to_ref.inverse(), votes, level: li })
}
```

- [ ] **Step 5: Run tests**

Run: `cargo test --test detect_dam -- --nocapture`
Expected: 5 passed. If `finds_far` fails on votes, lower `MIN_VOTES` only after printing the per-level vote table (add a temporary `eprintln!` in `find`) and confirming the wrong levels stay below 10; do not loosen the scale/translation tolerances.

- [ ] **Step 6: Commit**

```bash
git add src/ tests/
git commit -m "feat: multi-scale feature matcher locates the map on screenshots"
```

---

### Task 6: Projection — markers to screen points with visibility rules

**Files:**
- Create: `src/project.rs`
- Modify: `src/lib.rs` (add `pub mod project;`)

**Interfaces:**
- Consumes: `geom::{Similarity, CoordMap, Rect}`, `config::{Config, Regions}`, `markers::Marker`.
- Produces:
  - `project::MapView { pub map_id: &'static str, pub ref_to_screen: Similarity, pub votes: usize }`.
  - `project::PreparedMap { pub coord: CoordMap, pub markers: Vec<(f64, f64, usize)> /* ref px + group index */ }`, `PreparedMap::new(markers: &[Marker], coord: CoordMap, cfg: &Config) -> PreparedMap` (drops markers with no group).
  - `project::visible(pm: &PreparedMap, view: &MapView, regions_px: &Regions, enabled: &[bool]) -> Vec<(f32, f32, usize)>`.

- [ ] **Step 1: Write failing tests**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Config, geom::{AxisMap, CoordMap, Rect, Similarity}, markers::Marker};
    fn mk(lng: f64, lat: f64, cat: &str) -> Marker {
        Marker { id: "m".into(), lat, lng, category: cat.into(), subcategory: "x".into(), behind_locked_door: false, instance_name: None }
    }
    #[test]
    fn projects_filters_viewport_panels_and_disabled_groups() {
        let cfg = Config::default();
        let ident = CoordMap { x: AxisMap { scale: 1.0, offset: 0.0 }, y: AxisMap { scale: 1.0, offset: 0.0 } };
        let pm = PreparedMap::new(&[mk(500.0, 500.0, "containers"), mk(100.0, 500.0, "containers"),
                                    mk(600.0, 500.0, "quests"), mk(700.0, 500.0, "unknown")], ident, &cfg);
        assert_eq!(pm.markers.len(), 3); // unknown dropped
        let view = MapView { map_id: "dam", ref_to_screen: Similarity { s: 2.0, tx: 0.0, ty: 0.0 }, votes: 100 };
        let regions = crate::config::Regions {
            tab: Rect { x0: 0.0, y0: 0.0, x1: 1.0, y1: 1.0 },
            viewport: Rect { x0: 0.0, y0: 0.0, x1: 1900.0, y1: 1100.0 },
            detect: Rect { x0: 0.0, y0: 0.0, x1: 1.0, y1: 1.0 },
            panels: vec![Rect { x0: 0.0, y0: 0.0, x1: 400.0, y1: 1100.0 }],
        };
        let loot = cfg.groups.iter().position(|g| g.name == "Loot").unwrap();
        let quests = cfg.groups.iter().position(|g| g.name == "Quests").unwrap();
        let mut enabled = vec![true; cfg.groups.len()];
        let v = visible(&pm, &view, &regions, &enabled);
        // (100,500)->(200,1000) is under the panel; (500,500)->(1000,1000) and (600,500)->(1200,1000) visible
        assert_eq!(v, vec![(1000.0, 1000.0, loot), (1200.0, 1000.0, quests)]);
        enabled[quests] = false;
        assert_eq!(visible(&pm, &view, &regions, &enabled).len(), 1);
    }
}
```

- [ ] **Step 2: Run and verify failure**

Run: `cargo test --lib project`
Expected: compile errors.

- [ ] **Step 3: Implement `src/project.rs`**

```rust
use crate::{config::{Config, Regions}, geom::{CoordMap, Similarity}, markers::Marker};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapView { pub map_id: &'static str, pub ref_to_screen: Similarity, pub votes: usize }

pub struct PreparedMap { pub coord: CoordMap, pub markers: Vec<(f64, f64, usize)> }

impl PreparedMap {
    pub fn new(markers: &[Marker], coord: CoordMap, cfg: &Config) -> PreparedMap {
        let markers = markers.iter().filter_map(|m| {
            let g = cfg.group_of(m)?;
            let (x, y) = coord.to_ref(m.lng, m.lat);
            Some((x, y, g))
        }).collect();
        PreparedMap { coord, markers }
    }
}

/// Screen points of enabled markers inside the viewport and outside every UI panel.
/// `regions_px` must already be scaled to screen pixels.
pub fn visible(pm: &PreparedMap, view: &MapView, regions_px: &Regions, enabled: &[bool]) -> Vec<(f32, f32, usize)> {
    pm.markers.iter().filter(|m| enabled.get(m.2).copied().unwrap_or(false)).filter_map(|&(x, y, g)| {
        let p = view.ref_to_screen.apply((x, y));
        let ok = regions_px.viewport.contains(p) && !regions_px.panels.iter().any(|r| r.contains(p));
        ok.then_some((p.0 as f32, p.1 as f32, g))
    }).collect()
}
```

- [ ] **Step 4: Run tests**

Run: `cargo test --lib project`
Expected: 1 passed.

- [ ] **Step 5: Commit**

```bash
git add src/
git commit -m "feat: project MetaForge markers to screen with viewport/panel filtering"
```

---

### Task 7: Map-open gate (MAP tab template)

**Files:**
- Create: `src/mapopen.rs`, `assets/map_tab.png` (generated in Step 1)
- Modify: `src/lib.rs` (add `pub mod mapopen;`)

**Interfaces:**
- Consumes: `geom::Rect`.
- Produces:
  - `mapopen::TAB_W: u32 = 96`, `mapopen::TAB_H: u32 = 48`.
  - `mapopen::tab_patch(screen: &image::GrayImage, tab_px: &Rect) -> image::GrayImage` (crop + resize to 96×48).
  - `mapopen::is_map_open(screen: &image::GrayImage, tab_px: &Rect) -> bool` (mean abs diff vs embedded template < `THRESHOLD` = 28).

- [ ] **Step 1: Write the template generator test (run once, ignored afterwards) and the real tests**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn load(name: &str) -> (image::GrayImage, Rect) {
        let img = image::open(format!("tests/fixtures/{name}")).unwrap().to_luma8();
        let (w, h) = img.dimensions();
        (img, Config::default().regions.tab.scaled(w as f64, h as f64))
    }

    /// Run once: `cargo test --lib mapopen::tests::make_template -- --ignored`
    #[test] #[ignore]
    fn make_template() {
        let (img, tab) = load("dam_mid.png");
        tab_patch(&img, &tab).save("assets/map_tab.png").unwrap();
    }

    #[test]
    fn open_on_all_map_fixtures() {
        for f in ["dam_far.png", "dam_mid.png", "dam_near.png"] {
            let (img, tab) = load(f);
            assert!(is_map_open(&img, &tab), "{f}");
        }
    }

    #[test]
    fn closed_on_other_tabs_and_blank() {
        let (img, tab) = load("dam_mid.png");
        // The un-highlighted "INVENTORY" / "LOGBOOK" labels in the same bar must not match.
        let inventory = Rect { x0: tab.x0 - 290.0, x1: tab.x1 - 290.0, ..tab };
        let logbook = Rect { x0: tab.x0 + 110.0, x1: tab.x1 + 110.0, ..tab };
        assert!(!is_map_open(&img, &inventory));
        assert!(!is_map_open(&img, &logbook));
        let black = image::GrayImage::new(2000, 1125);
        assert!(!is_map_open(&black, &tab));
    }
}
```

- [ ] **Step 2: Implement `src/mapopen.rs` (above tests), generate the template, run tests**

```rust
use crate::geom::Rect;
use image::{imageops, GrayImage};

pub const TAB_W: u32 = 96;
pub const TAB_H: u32 = 48;
const THRESHOLD: f64 = 28.0;
static TEMPLATE_PNG: &[u8] = include_bytes!("../assets/map_tab.png");

pub fn tab_patch(screen: &GrayImage, tab_px: &Rect) -> GrayImage {
    let (x, y) = (tab_px.x0.max(0.0) as u32, tab_px.y0.max(0.0) as u32);
    let w = ((tab_px.x1 - tab_px.x0) as u32).min(screen.width().saturating_sub(x)).max(1);
    let h = ((tab_px.y1 - tab_px.y0) as u32).min(screen.height().saturating_sub(y)).max(1);
    let crop = imageops::crop_imm(screen, x, y, w, h).to_image();
    imageops::resize(&crop, TAB_W, TAB_H, imageops::FilterType::Triangle)
}

fn template() -> &'static GrayImage {
    static T: std::sync::OnceLock<GrayImage> = std::sync::OnceLock::new();
    T.get_or_init(|| image::load_from_memory(TEMPLATE_PNG).expect("embedded map_tab.png").to_luma8())
}

pub fn is_map_open(screen: &GrayImage, tab_px: &Rect) -> bool {
    let p = tab_patch(screen, tab_px);
    let t = template();
    let sum: u64 = p.pixels().zip(t.pixels()).map(|(a, b)| (a.0[0] as i32 - b.0[0] as i32).unsigned_abs() as u64).sum();
    (sum as f64 / (TAB_W * TAB_H) as f64) < THRESHOLD
}
```

Because `include_bytes!` needs the file to exist before compiling, first create a placeholder, generate, then test:

Run:
```bash
mkdir -p assets && cp tests/fixtures/dam_mid.png assets/map_tab.png   # placeholder so it compiles
cargo test --lib mapopen::tests::make_template -- --ignored
cargo test --lib mapopen
```
Expected: `make_template` passes and overwrites `assets/map_tab.png` with a 96×48 image of the highlighted MAP button (open it and look); then 2 passed. If `closed_on_other_tabs_and_blank` fails, print the mean diffs and set `THRESHOLD` halfway between the worst positive and the best negative.

- [ ] **Step 3: Commit**

```bash
git add src/ assets/
git commit -m "feat: detect the open map screen via the MAP tab template"
```

---

### Task 8: Detector — gate + all maps + tracking

**Files:**
- Create: `src/detector.rs`
- Modify: `src/lib.rs` (add `pub mod detector;`), `tests/detect_dam.rs` (append tests)

**Interfaces:**
- Consumes: `matcher::{RefPyramid, find, to_work}`, `features::{extract, test_pairs, Pairs}`, `mapopen::is_map_open`, `project::MapView`, `config::Regions`, `maps::MAPS`, `fetch::map_dir`.
- Produces:
  - `detector::Detector::load(data_root: &Path) -> anyhow::Result<Detector>` (builds pyramids for every map that has `reference.png`, in parallel; logs which maps are missing).
  - `Detector::from_pyramids(maps: Vec<(&'static str, RefPyramid)>) -> Detector` (for tests).
  - `Detector::detect(&mut self, screen: &image::GrayImage, regions_px: &Regions) -> Detection`.
  - `detector::Detection { Closed, Unknown, Found(MapView) }`.
  - `Detector::loaded_maps(&self) -> Vec<&'static str>`.

- [ ] **Step 1: Append failing tests to `tests/detect_dam.rs`**

```rust
use arc_overlay::detector::{Detection, Detector};

fn detector() -> Detector {
    let img = image::open("data/maps/dam/reference.png").expect("run the dam fetch first").to_luma8();
    Detector::from_pyramids(vec![("dam", RefPyramid::build(&img, &test_pairs()))])
}

fn regions_for(img: &image::GrayImage) -> arc_overlay::config::Regions {
    let r = Config::default().regions;
    let (w, h) = (img.width() as f64, img.height() as f64);
    arc_overlay::config::Regions { tab: r.tab.scaled(w, h), viewport: r.viewport.scaled(w, h),
        detect: r.detect.scaled(w, h), panels: r.panels.iter().map(|p| p.scaled(w, h)).collect() }
}

#[test]
fn detector_finds_dam_and_tracks_fast() {
    let mut d = detector();
    let img = image::open("tests/fixtures/dam_mid.png").unwrap().to_luma8();
    let regions = regions_for(&img);
    let t0 = std::time::Instant::now();
    let Detection::Found(v1) = d.detect(&img, &regions) else { panic!("not found") };
    let full = t0.elapsed();
    assert_eq!(v1.map_id, "dam");
    let t1 = std::time::Instant::now();
    let Detection::Found(v2) = d.detect(&img, &regions) else { panic!("lost track") };
    let track = t1.elapsed();
    assert!((v1.ref_to_screen.s - v2.ref_to_screen.s).abs() < 1e-3);
    assert!(track < full, "tracking {track:?} should be faster than acquire {full:?}");
    eprintln!("acquire {full:?}, track {track:?}");
}

#[test]
fn detector_reports_closed_on_black_screen() {
    let mut d = detector();
    let img = image::GrayImage::new(2000, 1125);
    assert!(matches!(d.detect(&img, &regions_for(&img)), Detection::Closed));
}
```

- [ ] **Step 2: Run and verify failure**

Run: `cargo test --test detect_dam detector`
Expected: compile error — `detector` missing.

- [ ] **Step 3: Implement `src/detector.rs`**

```rust
use crate::{config::Regions, features::{extract, test_pairs, Pairs}, fetch::map_dir, mapopen::is_map_open,
            maps::MAPS, matcher::{find, to_work, RefPyramid}, project::MapView};
use std::path::Path;

const WORK_FEATURES: usize = 1500;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Detection { Closed, Unknown, Found(MapView) }

pub struct Detector {
    maps: Vec<(&'static str, RefPyramid)>,
    pairs: Pairs,
    last: Option<(usize, usize)>, // (map index, level)
}

impl Detector {
    pub fn from_pyramids(maps: Vec<(&'static str, RefPyramid)>) -> Detector {
        Detector { maps, pairs: test_pairs(), last: None }
    }

    pub fn load(root: &Path) -> anyhow::Result<Detector> {
        let pairs = test_pairs();
        let maps = std::thread::scope(|sc| {
            let hs: Vec<_> = MAPS.iter().map(|def| {
                let pairs = &pairs;
                sc.spawn(move || {
                    let p = map_dir(root, def.id).join("reference.png");
                    match image::open(&p) {
                        Ok(img) => Some((def.id, RefPyramid::build(&img.to_luma8(), pairs))),
                        Err(_) => { log::warn!("{}: no reference at {}", def.id, p.display()); None }
                    }
                })
            }).collect();
            hs.into_iter().filter_map(|h| h.join().unwrap()).collect::<Vec<_>>()
        });
        anyhow::ensure!(!maps.is_empty(), "no map data in {} — run arc-overlay-data fetch --all", root.display());
        Ok(Detector { maps, pairs, last: None })
    }

    pub fn loaded_maps(&self) -> Vec<&'static str> { self.maps.iter().map(|m| m.0).collect() }

    pub fn detect(&mut self, screen: &image::GrayImage, regions_px: &Regions) -> Detection {
        if !is_map_open(screen, &regions_px.tab) { self.last = None; return Detection::Closed; }
        let (work, screen_to_work) = to_work(screen, &regions_px.detect);
        let feats = extract(&work, WORK_FEATURES, &self.pairs);
        // 1) track: last map, neighbouring levels only
        let mut order: Vec<(usize, std::ops::Range<usize>)> = Vec::new();
        if let Some((mi, li)) = self.last {
            order.push((mi, li.saturating_sub(1)..li + 2));
            order.push((mi, 0..usize::MAX));
        }
        // 2) acquire: every map, all levels
        for mi in 0..self.maps.len() {
            if self.last.map(|l| l.0) != Some(mi) { order.push((mi, 0..usize::MAX)); }
        }
        for (mi, range) in order {
            let pyr = &self.maps[mi].1;
            let range = range.start..range.end.min(pyr.levels.len());
            if let Some(f) = find(&feats, pyr, range) {
                self.last = Some((mi, f.level));
                return Detection::Found(MapView {
                    map_id: self.maps[mi].0,
                    ref_to_screen: f.ref_to_work.then(&screen_to_work.inverse()),
                    votes: f.votes,
                });
            }
        }
        self.last = None;
        Detection::Unknown
    }
}
```

- [ ] **Step 4: Run all tests**

Run: `cargo test -- --nocapture`
Expected: everything passes; note the printed `acquire … track …` times (target from the spec: acquire < 50 ms per level-range is not realistic for all levels — record the numbers; tracking should be well under 100 ms).

- [ ] **Step 5: Commit**

```bash
git add src/ tests/
git commit -m "feat: detector with map-open gate, multi-map acquire and level tracking"
```

---

### Task 9: Rendering — glyphs, credit text, debug info into a Pixmap

**Files:**
- Create: `src/render.rs`, `src/text.rs`
- Modify: `src/lib.rs` (add `pub mod render; pub mod text;`)

**Interfaces:**
- Consumes: `config::{Config, Glyph}`, `project::MapView`, `geom::Rect`.
- Produces:
  - `text::Text::load() -> Option<Text>` (loads `C:\Windows\Fonts\segoeui.ttf`; `None` if missing), `Text::draw(&self, pm: &mut tiny_skia::Pixmap, s: &str, x: f32, y: f32, px: f32, rgba: [u8; 4])`.
  - `render::Frame<'a> { pub points: &'a [(f32, f32, usize)], pub view: Option<&'a MapView>, pub viewport: Rect, pub debug: Option<String>, pub hint: Option<String> }`.
  - `render::draw(pm: &mut tiny_skia::Pixmap, cfg: &Config, frame: &Frame, text: Option<&Text>)` — clears to transparent, draws glyphs (radius = 7 px × screen_height/2160, dark outline), credit `data: metaforge.app` at viewport bottom-right when any point is drawn, hint text, debug text + viewport rectangle.
  - `render::parse_color("#rrggbb") -> tiny_skia::Color`.

- [ ] **Step 1: Write failing tests**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Config, geom::Rect};
    #[test]
    fn draws_glyph_pixels_and_clears() {
        let cfg = Config::default();
        let mut pm = tiny_skia::Pixmap::new(400, 300).unwrap();
        let pts = [(100.0f32, 100.0f32, 0usize)];
        let frame = Frame { points: &pts, view: None, viewport: Rect { x0: 0.0, y0: 0.0, x1: 400.0, y1: 300.0 }, debug: None, hint: None };
        draw(&mut pm, &cfg, &frame, None);
        assert!(pm.pixel(100, 100).unwrap().alpha() > 200, "glyph centre opaque");
        assert_eq!(pm.pixel(300, 50).unwrap().alpha(), 0, "background transparent");
        let empty = Frame { points: &[], ..frame };
        draw(&mut pm, &cfg, &empty, None);
        assert_eq!(pm.pixel(100, 100).unwrap().alpha(), 0, "cleared");
    }
    #[test]
    fn parses_colors() {
        let c = parse_color("#ff8000");
        assert!((c.red() - 1.0).abs() < 1e-6 && (c.green() - 128.0 / 255.0).abs() < 1e-3 && c.blue() == 0.0);
    }
}
```

- [ ] **Step 2: Run and verify failure**

Run: `cargo test --lib render`
Expected: compile errors.

- [ ] **Step 3: Implement `src/text.rs`**

```rust
use tiny_skia::Pixmap;

pub struct Text { font: fontdue::Font }

impl Text {
    pub fn load() -> Option<Text> {
        let bytes = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf").ok()?;
        let font = fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).ok()?;
        Some(Text { font })
    }

    /// Draws `s` with its baseline at `y`. Pixmap is premultiplied RGBA.
    pub fn draw(&self, pm: &mut Pixmap, s: &str, x: f32, y: f32, px: f32, rgba: [u8; 4]) {
        let (w, h) = (pm.width() as i32, pm.height() as i32);
        let data = pm.data_mut();
        let mut pen = x;
        for ch in s.chars() {
            let (m, cov) = self.font.rasterize(ch, px);
            let gx = pen as i32 + m.xmin;
            let gy = y as i32 - m.height as i32 - m.ymin;
            for row in 0..m.height as i32 {
                for col in 0..m.width as i32 {
                    let (dx, dy) = (gx + col, gy + row);
                    if dx < 0 || dy < 0 || dx >= w || dy >= h { continue; }
                    let a = cov[(row * m.width as i32 + col) as usize] as u32 * rgba[3] as u32 / 255;
                    if a == 0 { continue; }
                    let i = ((dy * w + dx) * 4) as usize;
                    for c in 0..3 {
                        let src = rgba[c] as u32 * a / 255;
                        data[i + c] = (src + data[i + c] as u32 * (255 - a) / 255) as u8;
                    }
                    data[i + 3] = (a + data[i + 3] as u32 * (255 - a) / 255) as u8;
                }
            }
            pen += m.advance_width;
        }
    }
}
```

- [ ] **Step 4: Implement `src/render.rs`**

```rust
use crate::{config::{Config, Glyph}, geom::Rect, project::MapView, text::Text};
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};

pub struct Frame<'a> {
    pub points: &'a [(f32, f32, usize)],
    pub view: Option<&'a MapView>,
    pub viewport: Rect,
    pub debug: Option<String>,
    pub hint: Option<String>,
}

pub fn parse_color(hex: &str) -> Color {
    let v = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0xffffff);
    Color::from_rgba8((v >> 16) as u8, (v >> 8) as u8, v as u8, 255)
}

fn glyph_path(g: Glyph, x: f32, y: f32, r: f32) -> Option<tiny_skia::Path> {
    let mut pb = PathBuilder::new();
    match g {
        Glyph::Circle => pb.push_circle(x, y, r),
        Glyph::Square => pb.push_rect(tiny_skia::Rect::from_xywh(x - r, y - r, 2.0 * r, 2.0 * r)?),
        Glyph::Diamond => { pb.move_to(x, y - r * 1.3); pb.line_to(x + r * 1.3, y); pb.line_to(x, y + r * 1.3); pb.line_to(x - r * 1.3, y); pb.close(); }
        Glyph::Triangle => { pb.move_to(x, y - r * 1.2); pb.line_to(x + r * 1.1, y + r * 0.8); pb.line_to(x - r * 1.1, y + r * 0.8); pb.close(); }
    }
    pb.finish()
}

pub fn draw(pm: &mut Pixmap, cfg: &Config, f: &Frame, text: Option<&Text>) {
    pm.fill(Color::TRANSPARENT);
    let k = pm.height() as f32 / 2160.0;
    let r = (7.0 * k).max(3.0);
    let outline = Stroke { width: (2.0 * k).max(1.0), ..Stroke::default() };
    let mut dark = Paint::default();
    dark.set_color_rgba8(0, 0, 0, 220);
    dark.anti_alias = true;
    for &(x, y, g) in f.points {
        let Some(group) = cfg.groups.get(g) else { continue };
        let Some(path) = glyph_path(group.glyph, x, y, r) else { continue };
        let mut paint = Paint::default();
        paint.set_color(parse_color(&group.color));
        paint.anti_alias = true;
        pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
        pm.stroke_path(&path, &dark, &outline, Transform::identity(), None);
    }
    let fs = (22.0 * k).max(11.0);
    if let Some(t) = text {
        if !f.points.is_empty() {
            t.draw(pm, "data: metaforge.app", f.viewport.x1 as f32 - 260.0 * k, f.viewport.y1 as f32 - 10.0 * k, fs, [230, 230, 230, 200]);
        }
        if let Some(h) = &f.hint { t.draw(pm, h, f.viewport.x0 as f32 + 560.0 * k, f.viewport.y1 as f32 - 10.0 * k, fs, [255, 200, 0, 230]); }
        if let Some(d) = &f.debug { t.draw(pm, d, 20.0 * k, 40.0 * k, fs, [0, 255, 120, 255]); }
    }
    if f.debug.is_some() {
        let vr = f.viewport;
        if let Some(rect) = tiny_skia::Rect::from_ltrb(vr.x0 as f32, vr.y0 as f32, vr.x1 as f32, vr.y1 as f32) {
            let mut green = Paint::default();
            green.set_color_rgba8(0, 255, 120, 255);
            pm.stroke_path(&PathBuilder::from_rect(rect), &green, &Stroke { width: 2.0, ..Stroke::default() }, Transform::identity(), None);
        }
    }
}
```

- [ ] **Step 5: Run tests**

Run: `cargo test --lib render`
Expected: 2 passed.

- [ ] **Step 6: Visual check — render markers on a fixture**

Add `examples/render_fixture.rs`:
```rust
//! cargo run --release --example render_fixture -- tests/fixtures/dam_mid.png out.png
use arc_overlay::{config::Config, detector::{Detection, Detector}, maps, markers, project, render, text::Text};
fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let shot = image::open(&a[1])?;
    let (w, h) = (shot.width() as f64, shot.height() as f64);
    let cfg = Config::default();
    let r = &cfg.regions;
    let regions = arc_overlay::config::Regions { tab: r.tab.scaled(w, h), viewport: r.viewport.scaled(w, h),
        detect: r.detect.scaled(w, h), panels: r.panels.iter().map(|p| p.scaled(w, h)).collect() };
    let mut det = Detector::load(std::path::Path::new("data"))?;
    let Detection::Found(view) = det.detect(&shot.to_luma8(), &regions) else { anyhow::bail!("map not found") };
    let dir = arc_overlay::fetch::map_dir(std::path::Path::new("data"), view.map_id);
    let meta: arc_overlay::fetch::MapMeta = serde_json::from_str(&std::fs::read_to_string(dir.join("meta.json"))?)?;
    let pm = project::PreparedMap::new(&markers::load_markers(&dir.join("markers.json"))?,
                                       maps::by_id(view.map_id).unwrap().coord_map(meta.tile_px), &cfg);
    let enabled: Vec<bool> = cfg.groups.iter().map(|g| g.on).collect();
    let pts = project::visible(&pm, &view, &regions, &enabled);
    let mut pix = tiny_skia::Pixmap::new(w as u32, h as u32).unwrap();
    let frame = render::Frame { points: &pts, view: Some(&view), viewport: regions.viewport,
        debug: Some(format!("{} votes={} s={:.3}", view.map_id, view.votes, view.ref_to_screen.s)), hint: None };
    render::draw(&mut pix, &cfg, &frame, Text::load().as_ref());
    let mut base = shot.to_rgba8();
    let over = image::RgbaImage::from_raw(w as u32, h as u32, pix.data().to_vec()).unwrap();
    image::imageops::overlay(&mut base, &over, 0, 0);
    base.save(&a[2])?;
    println!("{} markers drawn", pts.len());
    Ok(())
}
```
Run: `cargo run --release --example render_fixture -- tests/fixtures/dam_mid.png target/render_mid.png`
Expected: prints a marker count; open `target/render_mid.png`: glyphs sit on buildings, the cyan square sits on the Raider Hatch icon near "Ben Welder's Sunroof", nothing is drawn over the quest panel or legend, the credit text is visible bottom-right. (Premultiplied vs straight alpha differs only at glyph edges here — acceptable for a check image.)

- [ ] **Step 7: Commit**

```bash
git add src/ examples/
git commit -m "feat: render marker glyphs, credit and debug text into a pixmap"
```

---

### Task 10: Screen capture

**Files:**
- Create: `src/capture.rs`, `examples/capture_once.rs`
- Modify: `src/lib.rs` (add `pub mod capture;`)

**Interfaces:**
- Produces:
  - `capture::Capturer::start_primary() -> anyhow::Result<Capturer>` (WGC on the primary monitor, BGRA8, no cursor, no border, min interval 30 ms).
  - `Capturer::grab(&self, timeout: Duration) -> Option<image::GrayImage>` — asks the callback to copy the next frame and returns it as grayscale (full resolution).
  - `capture::bgra_to_gray(buf: &[u8], w: u32, h: u32) -> image::GrayImage` (pure; unit tested).

- [ ] **Step 1: Failing unit test for the pure conversion**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn converts_bgra_to_luma() {
        // white, black, pure red (B,G,R,A order)
        let buf = [255, 255, 255, 255, 0, 0, 0, 255, 0, 0, 255, 255];
        let g = bgra_to_gray(&buf, 3, 1);
        assert_eq!(g.get_pixel(0, 0).0[0], 255);
        assert_eq!(g.get_pixel(1, 0).0[0], 0);
        assert_eq!(g.get_pixel(2, 0).0[0], 76); // 0.299*255 ≈ 76
    }
}
```

Run: `cargo test --lib capture` → compile error.

- [ ] **Step 2: Implement `src/capture.rs`**

```rust
use image::GrayImage;
use std::{sync::{atomic::{AtomicBool, Ordering}, mpsc, Arc, Mutex}, time::Duration};
use windows_capture::{
    capture::{CaptureControl, Context, GraphicsCaptureApiHandler},
    frame::Frame,
    graphics_capture_api::InternalCaptureControl,
    monitor::Monitor,
    settings::{ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
               MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings},
};

pub fn bgra_to_gray(buf: &[u8], w: u32, h: u32) -> GrayImage {
    let mut out = GrayImage::new(w, h);
    for (dst, px) in out.as_mut().iter_mut().zip(buf.chunks_exact(4)) {
        // integer BT.601: (77 R + 150 G + 29 B) >> 8
        *dst = ((77 * px[2] as u32 + 150 * px[1] as u32 + 29 * px[0] as u32) >> 8) as u8;
    }
    out
}

struct Shared { want: AtomicBool, tx: Mutex<mpsc::SyncSender<GrayImage>> }

struct Handler { shared: Arc<Shared>, scratch: Vec<u8> }

impl GraphicsCaptureApiHandler for Handler {
    type Flags = Arc<Shared>;
    type Error = Box<dyn std::error::Error + Send + Sync>;
    fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> { Ok(Handler { shared: ctx.flags, scratch: Vec::new() }) }
    fn on_frame_arrived(&mut self, frame: &mut Frame, _c: InternalCaptureControl) -> Result<(), Self::Error> {
        if !self.shared.want.swap(false, Ordering::AcqRel) { return Ok(()); }
        let mut fb = frame.buffer()?;
        let (w, h) = (fb.width(), fb.height());
        let raw = fb.as_nopadding_buffer(&mut self.scratch);
        let gray = bgra_to_gray(raw, w, h);
        let _ = self.shared.tx.lock().unwrap().try_send(gray);
        Ok(())
    }
    fn on_closed(&mut self) -> Result<(), Self::Error> { log::warn!("capture closed"); Ok(()) }
}

pub struct Capturer {
    shared: Arc<Shared>,
    rx: mpsc::Receiver<GrayImage>,
    _control: CaptureControl<Handler, Box<dyn std::error::Error + Send + Sync>>,
}

impl Capturer {
    pub fn start_primary() -> anyhow::Result<Capturer> {
        let (tx, rx) = mpsc::sync_channel(1);
        let shared = Arc::new(Shared { want: AtomicBool::new(false), tx: Mutex::new(tx) });
        let settings = Settings::new(
            Monitor::primary()?,
            CursorCaptureSettings::WithoutCursor,
            DrawBorderSettings::WithoutBorder,
            SecondaryWindowSettings::Default,
            MinimumUpdateIntervalSettings::Custom(Duration::from_millis(30)),
            DirtyRegionSettings::Default,
            ColorFormat::Bgra8,
            shared.clone(),
        );
        let control = Handler::start_free_threaded(settings).map_err(|e| anyhow::anyhow!("capture start: {e}"))?;
        Ok(Capturer { shared, rx, _control: control })
    }

    /// Request the next frame. WGC only delivers frames when the screen changes; on a static
    /// screen this returns None after `timeout`, and the caller keeps its previous result.
    pub fn grab(&self, timeout: Duration) -> Option<GrayImage> {
        while self.rx.try_recv().is_ok() {}
        self.shared.want.store(true, Ordering::Release);
        self.rx.recv_timeout(timeout).ok()
    }
}
```
If the compiler disagrees with a `windows-capture` 2.0.1 name (e.g. the `CursorCaptureSettings`/`DrawBorderSettings` variant names), use the variant documented in `~/.cargo/registry/src/*/windows-capture-2.0.1/src/settings.rs` — the meaning must stay: no cursor, no yellow border, BGRA8.

- [ ] **Step 3: Manual check example `examples/capture_once.rs`**

```rust
//! cargo run --release --example capture_once -- shot.png
fn main() -> anyhow::Result<()> {
    let out = std::env::args().nth(1).unwrap_or("shot.png".into());
    let cap = arc_overlay::capture::Capturer::start_primary()?;
    for _ in 0..20 {
        if let Some(img) = cap.grab(std::time::Duration::from_millis(500)) { img.save(&out)?; println!("saved {}x{}", img.width(), img.height()); return Ok(()); }
    }
    anyhow::bail!("no frame (move the mouse to make the screen change)")
}
```
Run: `cargo test --lib capture` → 1 passed. Then `cargo run --release --example capture_once -- target/shot.png` → `saved 3840x2160`; open the PNG: a grayscale screenshot with no cursor and no yellow border.

- [ ] **Step 4: Commit**

```bash
git add src/ examples/
git commit -m "feat: on-demand primary-monitor capture via Windows Graphics Capture"
```

---

### Task 11: Overlay window

**Files:**
- Create: `src/overlay.rs`, `examples/overlay_demo.rs`
- Modify: `src/lib.rs` (add `pub mod overlay;`)

**Interfaces:**
- Produces:
  - `overlay::Overlay::new() -> anyhow::Result<Overlay>` — full primary-monitor layered window (per-monitor DPI aware), click-through, top-most, tool window, no activate, excluded from capture; shown.
  - `Overlay::size(&self) -> (u32, u32)`.
  - `Overlay::present(&mut self, pm: &tiny_skia::Pixmap)` — copies premultiplied RGBA → premultiplied BGRA into the DIB and calls `UpdateLayeredWindow`.
  - `Overlay::pump(&self) -> bool` — processes pending messages; `false` after `WM_QUIT`.
  - `overlay::rgba_to_bgra_in_place(buf: &mut [u8])` (pure; unit tested).

- [ ] **Step 1: Failing unit test**

```rust
#[cfg(test)]
mod tests {
    #[test]
    fn swaps_channels() {
        let mut b = [1, 2, 3, 4, 5, 6, 7, 8];
        super::rgba_to_bgra_in_place(&mut b);
        assert_eq!(b, [3, 2, 1, 4, 7, 6, 5, 8]);
    }
}
```
Run: `cargo test --lib overlay` → compile error.

- [ ] **Step 2: Implement `src/overlay.rs`**

```rust
use windows::{
    core::w,
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2}, WindowsAndMessaging::*},
    },
};

pub fn rgba_to_bgra_in_place(buf: &mut [u8]) { for px in buf.chunks_exact_mut(4) { px.swap(0, 2); } }

unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if m == WM_DESTROY { PostQuitMessage(0); return LRESULT(0); }
        DefWindowProcW(h, m, w, l)
    }
}

pub struct Overlay { hwnd: HWND, mem_dc: HDC, bits: *mut u8, w: i32, h: i32 }

impl Overlay {
    pub fn new() -> anyhow::Result<Overlay> {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let hinst = GetModuleHandleW(None)?;
            let class = w!("ArcOverlayWindow");
            let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst.into(), lpszClassName: class, ..Default::default() };
            RegisterClassW(&wc);
            let (w, h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class, w!("arc-overlay"), WS_POPUP, 0, 0, w, h, None, None, Some(hinst.into()), None)?;
            SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)?;
            let screen_dc = GetDC(None);
            let mem_dc = CreateCompatibleDC(Some(screen_dc));
            ReleaseDC(None, screen_dc);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w, biHeight: -h, // top-down
                    biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
            SelectObject(mem_dc, bmp.into());
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Ok(Overlay { hwnd, mem_dc, bits: bits as *mut u8, w, h })
        }
    }

    pub fn size(&self) -> (u32, u32) { (self.w as u32, self.h as u32) }

    pub fn present(&mut self, pm: &tiny_skia::Pixmap) {
        assert_eq!((pm.width() as i32, pm.height() as i32), (self.w, self.h));
        unsafe {
            let dst = std::slice::from_raw_parts_mut(self.bits, (self.w * self.h * 4) as usize);
            dst.copy_from_slice(pm.data());
            rgba_to_bgra_in_place(dst);
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            let (pt_dst, pt_src) = (POINT { x: 0, y: 0 }, POINT { x: 0, y: 0 });
            let size = SIZE { cx: self.w, cy: self.h };
            if let Err(e) = UpdateLayeredWindow(self.hwnd, None, Some(&pt_dst), Some(&size), Some(self.mem_dc),
                                                Some(&pt_src), COLORREF(0), Some(&blend), ULW_ALPHA) {
                log::error!("UpdateLayeredWindow: {e}");
            }
        }
    }

    pub fn pump(&self) -> bool {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT { return false; }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        true
    }
}
```
These are the `windows` 0.62 signatures as far as known; if one differs (e.g. an `Option<…>` wrapper on `HINSTANCE`/`HDC`), follow the compiler and keep the semantics above.

- [ ] **Step 3: Manual check example `examples/overlay_demo.rs`**

```rust
//! cargo run --release --example overlay_demo  — shows a red square for 5 s, click-through
fn main() -> anyhow::Result<()> {
    let mut ov = arc_overlay::overlay::Overlay::new()?;
    let (w, h) = ov.size();
    let mut pm = tiny_skia::Pixmap::new(w, h).unwrap();
    let mut paint = tiny_skia::Paint::default();
    paint.set_color_rgba8(255, 0, 0, 200);
    pm.fill_rect(tiny_skia::Rect::from_xywh(w as f32 / 2.0 - 100.0, h as f32 / 2.0 - 100.0, 200.0, 200.0).unwrap(),
                 &paint, tiny_skia::Transform::identity(), None);
    ov.present(&pm);
    let t = std::time::Instant::now();
    while t.elapsed().as_secs() < 5 && ov.pump() { std::thread::sleep(std::time::Duration::from_millis(16)); }
    Ok(())
}
```
Run: `cargo test --lib overlay` → 1 passed. Then `cargo run --release --example overlay_demo` while also running `cargo run --release --example capture_once -- target/shot2.png` in a second terminal within the 5 s. Expected: a translucent red square in the screen centre; clicking on it clicks the window underneath; no taskbar button; the square is **absent** from `target/shot2.png`.

- [ ] **Step 4: Commit**

```bash
git add src/ examples/
git commit -m "feat: click-through layered overlay window excluded from capture"
```

---

### Task 12: Hotkeys, app loop, entry point, release build

**Files:**
- Create: `src/hotkeys.rs`, `src/app.rs`, `src/bin/arc-overlay.rs`, `README.md`
- Modify: `src/lib.rs` (add `pub mod app; pub mod hotkeys;`)

**Interfaces:**
- Consumes: everything above.
- Produces:
  - `hotkeys::Action { ToggleOverlay, ToggleDebug, ToggleGroup(usize) }`.
  - `hotkeys::Hotkeys::register(cfg: &Config) -> anyhow::Result<Hotkeys>`; `Hotkeys::poll(&self) -> Vec<Action>`.
  - `app::run(exe_dir: &Path) -> anyhow::Result<()>`.

- [ ] **Step 1: Failing test for hotkey parsing/mapping**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn default_config_hotkeys_parse_and_map() {
        let cfg = crate::config::Config::default();
        let table = build_table(&cfg).unwrap();
        assert!(table.iter().any(|(_, a)| *a == Action::ToggleOverlay));
        assert!(table.iter().any(|(_, a)| *a == Action::ToggleDebug));
        let groups_with_keys = cfg.groups.iter().filter(|g| !g.hotkey.is_empty()).count();
        assert_eq!(table.iter().filter(|(_, a)| matches!(a, Action::ToggleGroup(_))).count(), groups_with_keys);
    }
}
```
Run: `cargo test --lib hotkeys` → compile error.

- [ ] **Step 2: Implement `src/hotkeys.rs`**

```rust
use crate::config::Config;
use global_hotkey::{hotkey::HotKey, GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action { ToggleOverlay, ToggleDebug, ToggleGroup(usize) }

pub fn build_table(cfg: &Config) -> anyhow::Result<Vec<(HotKey, Action)>> {
    let parse = |s: &str| HotKey::from_str(s).map_err(|e| anyhow::anyhow!("hotkey {s:?}: {e}"));
    let mut t = vec![(parse(&cfg.hotkeys.toggle_overlay)?, Action::ToggleOverlay),
                     (parse(&cfg.hotkeys.debug)?, Action::ToggleDebug)];
    for (i, g) in cfg.groups.iter().enumerate() {
        if !g.hotkey.is_empty() { t.push((parse(&g.hotkey)?, Action::ToggleGroup(i))); }
    }
    Ok(t)
}

pub struct Hotkeys { _mgr: GlobalHotKeyManager, table: Vec<(u32, Action)> }

impl Hotkeys {
    /// Must be called on the thread that pumps window messages (the overlay thread).
    pub fn register(cfg: &Config) -> anyhow::Result<Hotkeys> {
        let mgr = GlobalHotKeyManager::new()?;
        let mut table = Vec::new();
        for (hk, a) in build_table(cfg)? {
            match mgr.register(hk) {
                Ok(()) => table.push((hk.id(), a)),
                Err(e) => log::warn!("cannot register {hk:?}: {e} (taken by another app?)"),
            }
        }
        Ok(Hotkeys { _mgr: mgr, table })
    }
    pub fn poll(&self) -> Vec<Action> {
        let mut out = Vec::new();
        while let Ok(ev) = GlobalHotKeyEvent::receiver().try_recv() {
            if ev.state != HotKeyState::Pressed { continue; }
            if let Some((_, a)) = self.table.iter().find(|(id, _)| *id == ev.id) { out.push(*a); }
        }
        out
    }
}
```
Run: `cargo test --lib hotkeys` → 1 passed. (If `HotKey::from_str` rejects `"ctrl+F6"`, the accepted spelling is in the `global-hotkey` 0.11 docs, e.g. `"control+F6"`; update `Config::default()` and the test together.)

- [ ] **Step 3: Implement `src/app.rs`**

```rust
use crate::{capture::Capturer, config::{Config, Regions}, detector::{Detection, Detector}, fetch::{map_dir, MapMeta},
            hotkeys::{Action, Hotkeys}, maps, markers, overlay::Overlay, project::{self, MapView, PreparedMap},
            render::{self, Frame}, text::Text};
use std::{collections::HashMap, path::Path, time::{Duration, Instant}};

fn scale_regions(r: &Regions, w: f64, h: f64) -> Regions {
    Regions { tab: r.tab.scaled(w, h), viewport: r.viewport.scaled(w, h), detect: r.detect.scaled(w, h),
              panels: r.panels.iter().map(|p| p.scaled(w, h)).collect() }
}

fn load_prepared(root: &Path, id: &str, cfg: &Config) -> anyhow::Result<PreparedMap> {
    let dir = map_dir(root, id);
    let meta: MapMeta = serde_json::from_str(&std::fs::read_to_string(dir.join("meta.json"))?)?;
    let def = maps::by_id(id).ok_or_else(|| anyhow::anyhow!("unknown map {id}"))?;
    Ok(PreparedMap::new(&markers::load_markers(&dir.join("markers.json"))?, def.coord_map(meta.tile_px), cfg))
}

pub fn run(exe_dir: &Path) -> anyhow::Result<()> {
    let cfg = Config::load_or_create(&exe_dir.join("config.toml"))?;
    let data = exe_dir.join("data");
    let mut detector = Detector::load(&data)?;
    let mut prepared: HashMap<&'static str, PreparedMap> = HashMap::new();
    for id in detector.loaded_maps() {
        match load_prepared(&data, id, &cfg) {
            Ok(p) => { log::info!("{id}: {} markers", p.markers.len()); prepared.insert(id, p); }
            Err(e) => log::error!("{id}: markers: {e:#}"),
        }
    }
    let mut overlay = Overlay::new()?;
    let (w, h) = overlay.size();
    let regions = scale_regions(&cfg.regions, w as f64, h as f64);
    let hotkeys = Hotkeys::register(&cfg)?;
    let capturer = Capturer::start_primary()?;
    let text = Text::load();
    let mut pix = tiny_skia::Pixmap::new(w, h).ok_or_else(|| anyhow::anyhow!("pixmap {w}x{h}"))?;

    let mut enabled: Vec<bool> = cfg.groups.iter().map(|g| g.on).collect();
    let (mut shown, mut debug) = (true, false);
    let mut view: Option<MapView> = None;
    let mut hint: Option<String> = None;
    let mut dirty = true;
    let mut next = Instant::now();
    let mut last_ms = 0u128;
    log::info!("running: {}x{}, maps {:?}", w, h, detector.loaded_maps());

    while overlay.pump() {
        for a in hotkeys.poll() {
            match a {
                Action::ToggleOverlay => shown = !shown,
                Action::ToggleDebug => debug = !debug,
                Action::ToggleGroup(i) => if let Some(e) = enabled.get_mut(i) { *e = !*e },
            }
            dirty = true;
        }
        if shown && Instant::now() >= next {
            let open_before = view.is_some() || hint.is_some();
            if let Some(screen) = capturer.grab(Duration::from_millis(100)) {
                let t = Instant::now();
                let (v, hnt) = match detector.detect(&screen, &regions) {
                    Detection::Found(v) => (Some(v), None),
                    Detection::Unknown => (None, Some("arc-overlay: map not recognised".to_string())),
                    Detection::Closed => (None, None),
                };
                last_ms = t.elapsed().as_millis();
                if v != view || hnt != hint { dirty = true; }
                view = v; hint = hnt;
            }
            let open = view.is_some() || hint.is_some() || open_before;
            next = Instant::now() + Duration::from_millis(if open { cfg.detect_interval_ms_open } else { cfg.detect_interval_ms_closed });
        }
        if dirty {
            let points = match (shown, &view) {
                (true, Some(v)) => prepared.get(v.map_id).map(|p| project::visible(p, v, &regions, &enabled)).unwrap_or_default(),
                _ => Vec::new(),
            };
            let dbg = (shown && debug).then(|| match &view {
                Some(v) => format!("{} votes={} s={:.3} {}ms markers={}", v.map_id, v.votes, v.ref_to_screen.s, last_ms, points.len()),
                None => format!("no map ({}ms)", last_ms),
            });
            let frame = Frame { points: &points, view: view.as_ref(), viewport: regions.viewport, debug: dbg,
                                hint: if shown { hint.clone() } else { None } };
            render::draw(&mut pix, &cfg, &frame, text.as_ref());
            overlay.present(&pix);
            dirty = false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}
```

- [ ] **Step 4: Entry point `src/bin/arc-overlay.rs`**

```rust
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    // During development (cargo run) use the repo root so data/ and config.toml are found.
    let base = if exe_dir.join("data").exists() { exe_dir } else { std::env::current_dir().unwrap() };
    let log = std::fs::File::create(base.join("arc-overlay.log")).ok();
    if let Some(f) = log {
        let _ = simplelog::WriteLogger::init(log::LevelFilter::Info, Default::default(), f);
    }
    if let Err(e) = arc_overlay::app::run(&base) {
        log::error!("fatal: {e:#}");
        std::process::exit(1);
    }
}
```

- [ ] **Step 5: `README.md`**

```markdown
# arc-overlay

Draws MetaForge map markers on top of the ARC Raiders in-game map. Data: https://metaforge.app/arc-raiders

1. `cargo build --release`
2. `target\release\arc-overlay-data.exe fetch --all --out target\release\data`
3. Run the game in **borderless windowed** mode, start `target\release\arc-overlay.exe`.
4. Open the map (M). Hotkeys: Ctrl+F5 overlay on/off, Ctrl+F6 loot, Ctrl+F7 locked, Ctrl+F8 quests,
   Ctrl+F9 locations, Ctrl+F10 ARC, Ctrl+F11 nature, Ctrl+F12 debug. Edit `config.toml` next to the exe to change them.
5. Logs: `arc-overlay.log` next to the exe. The overlay is invisible to screen capture (OBS, screenshots) by design.
6. Exit: Task Manager → arc-overlay (or `taskkill /im arc-overlay.exe`).
```

- [ ] **Step 6: Build, run all tests, desktop smoke test**

Run: `cargo test` → all pass. `cargo build --release` → no warnings that indicate errors. Then with the repo root as cwd: `target\release\arc-overlay.exe`, open `tests\fixtures\dam_mid.png` full-screen in an image viewer (F11), press Ctrl+F12. Expected: markers appear on top of the picture at the same places as in `target/render_mid.png` (the screenshot is 2000 px wide, so the viewer must scale it to fill the 4K screen exactly; if it letterboxes, positions will be off — that's a viewer issue, not a bug). Ctrl+F6 hides loot; Ctrl+F5 hides everything. Close with `taskkill /im arc-overlay.exe`.

- [ ] **Step 7: Commit**

```bash
git add src/ README.md
git commit -m "feat: hotkeys, main loop and arc-overlay entry point"
```

- [ ] **Step 8: In-game acceptance (user)**

Hand off to the user with this checklist:
- Game in borderless windowed, overlay running.
- Map closed: nothing drawn; Task Manager shows arc-overlay CPU < 2 %.
- Open map on Dam: markers appear within ~1 s, sit on buildings/icons; pan and zoom — markers follow (some lag acceptable); none drawn over the quest panel or legend; `data: metaforge.app` visible.
- Each Ctrl+F6..F11 toggles its group; Ctrl+F5 hides all; Ctrl+F12 shows debug line.
- Repeat on one other map.
- Send `arc-overlay.log` and 4K screenshots (files, not pasted) of any misalignment.
```
