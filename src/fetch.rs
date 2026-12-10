use crate::maps::MapDef;
use anyhow::Context;
use image::RgbImage;
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub trait TileSource {
    /// Ok(None) when the server says 404 (tile outside the map).
    fn tile(&self, url: &str) -> anyhow::Result<Option<Vec<u8>>>;
}

pub struct HttpTileSource {
    agent: ureq::Agent,
}
impl HttpTileSource {
    pub fn new() -> Self {
        let cfg = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .user_agent("arc-overlay")
            .build();
        HttpTileSource { agent: cfg.into() }
    }
}

impl Default for HttpTileSource {
    fn default() -> Self {
        Self::new()
    }
}
impl TileSource for HttpTileSource {
    fn tile(&self, url: &str) -> anyhow::Result<Option<Vec<u8>>> {
        for attempt in 0..3u64 {
            let res = self
                .agent
                .get(url)
                .call()
                .and_then(|mut r| r.body_mut().with_config().limit(64 << 20).read_to_vec());
            match res {
                Ok(bytes) => return Ok(Some(bytes)),
                Err(ureq::Error::StatusCode(404)) | Err(ureq::Error::StatusCode(403)) => {
                    return Ok(None);
                }
                Err(
                    e @ (ureq::Error::Io(_)
                    | ureq::Error::ConnectionFailed
                    | ureq::Error::Timeout(_)),
                ) if attempt < 2 => {
                    log::warn!("GET {url}: {e} (retrying)");
                    std::thread::sleep(Duration::from_millis(500 * (attempt + 1)));
                }
                Err(e) => return Err(e).with_context(|| format!("GET {url}")),
            }
        }
        unreachable!()
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct MapMeta {
    pub map_id: String,
    pub tile_px: f64,
    pub width: u32,
    pub height: u32,
    pub fetched_at_unix: u64,
}

pub fn map_dir(root: &Path, id: &str) -> PathBuf {
    root.join("maps").join(id)
}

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

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

/// The cached set may be skipped only when `meta.json` parses and is < 24 h old and the files
/// it describes exist; anything else (corrupt meta, missing reference) is re-downloaded.
fn cache_is_fresh(dir: &Path) -> bool {
    let Ok(s) = std::fs::read_to_string(dir.join("meta.json")) else {
        return false;
    };
    let Ok(m) = serde_json::from_str::<MapMeta>(&s) else {
        return false;
    };
    now().saturating_sub(m.fetched_at_unix) < 24 * 3600
        && dir.join("markers.json").is_file()
        && image::image_dimensions(dir.join("reference.png")).ok() == Some((m.width, m.height))
}

pub fn fetch_map(
    def: &MapDef,
    src: &dyn TileSource,
    root: &Path,
    force: bool,
) -> anyhow::Result<bool> {
    let dir = map_dir(root, def.id);
    if !force && cache_is_fresh(&dir) {
        log::info!("{}: fetched < 24h ago, skipping (use --force)", def.id);
        return Ok(false);
    }
    std::fs::create_dir_all(&dir)?;
    let n = 1u32 << def.zoom;
    let mut tiles = Vec::new();
    for x in 0..n {
        for y in 0..n {
            if let Some(bytes) = src.tile(&def.tile_url_for(x, y))? {
                let img = image::load_from_memory(&bytes)
                    .with_context(|| format!("decode tile {x},{y}"))?;
                tiles.push((x, y, img.to_rgb8()));
            }
        }
    }
    anyhow::ensure!(!tiles.is_empty(), "{}: no tiles found", def.id);
    let (reference, tile_px) = stitch(&tiles);

    // Download and validate everything before touching the cache, so a failure keeps old data.
    let url = format!(
        "https://metaforge.app/api/game-map-data?tableID=arc_map_data&mapID={}",
        def.id
    );
    let body = src.tile(&url)?.context("markers endpoint returned 404")?;
    let json = String::from_utf8(body)?;
    let count = crate::markers::parse_markers(&json)?.len();
    let meta = MapMeta {
        map_id: def.id.into(),
        tile_px: tile_px as f64,
        width: reference.width(),
        height: reference.height(),
        fetched_at_unix: now(),
    };

    // Write temp files, then rename into place (meta last: it marks the set as complete).
    let ref_tmp = dir.join("reference.png.tmp");
    reference.save_with_format(&ref_tmp, image::ImageFormat::Png)?;
    std::fs::write(dir.join("markers.json.tmp"), &json)?;
    std::fs::write(
        dir.join("meta.json.tmp"),
        serde_json::to_string_pretty(&meta)?,
    )?;
    for name in ["reference.png", "markers.json", "meta.json"] {
        std::fs::rename(dir.join(format!("{name}.tmp")), dir.join(name))?;
    }
    log::info!(
        "{}: {} tiles, {}x{} reference, {} markers",
        def.id,
        tiles.len(),
        meta.width,
        meta.height,
        count
    );
    Ok(true)
}

/// Outcome of `fetch_all`.
#[derive(Debug, PartialEq, Eq)]
pub struct FetchAllStats {
    pub maps_updated: usize,
    pub maps_skipped: usize,
    pub maps_failed: usize,
    pub icons: IconStats,
}

impl FetchAllStats {
    /// Whether anything new was written to disk.
    pub fn changed(&self) -> bool {
        self.maps_updated > 0 || self.icons.downloaded > 0
    }
}

/// Fetches every map, then the catalogue icons, into `root`. A failing map is logged and
/// counted (its old data is kept). `progress(map_id, index, total)` is called before each map
/// with `index` counting from 1, then once more as `("icons", total, total)` before the icons.
pub fn fetch_all(
    root: &Path,
    src: &dyn TileSource,
    force: bool,
    progress: &mut dyn FnMut(&str, usize, usize),
) -> FetchAllStats {
    fetch_all_cancellable(root, src, force, &AtomicBool::new(false), progress)
}

/// `fetch_all` that stops starting new maps (and skips the icons) once `cancel` is set.
pub fn fetch_all_cancellable(
    root: &Path,
    src: &dyn TileSource,
    force: bool,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(&str, usize, usize),
) -> FetchAllStats {
    let total = crate::maps::MAPS.len();
    let (mut updated, mut skipped, mut failed) = (0, 0, 0);
    for (i, def) in crate::maps::MAPS.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            log::info!("data download cancelled");
            return FetchAllStats {
                maps_updated: updated,
                maps_skipped: skipped,
                maps_failed: failed,
                icons: IconStats {
                    downloaded: 0,
                    skipped: 0,
                    failed: 0,
                },
            };
        }
        log::info!("[{}/{total}] downloading {}", i + 1, def.id);
        progress(def.id, i + 1, total);
        match fetch_map(def, src, root, force) {
            Ok(true) => updated += 1,
            Ok(false) => skipped += 1,
            Err(e) => {
                log::error!("{}: {e:#} (existing data kept)", def.id);
                failed += 1;
            }
        }
    }
    progress("icons", total, total);
    let icons = fetch_icons(
        &crate::catalog::Catalog::embedded().icon_paths(),
        src,
        root,
        force,
    );
    FetchAllStats {
        maps_updated: updated,
        maps_skipped: skipped,
        maps_failed: failed,
        icons,
    }
}

pub const ICON_BASE: &str = "https://static.metaforge.app/arc-raiders/";

#[derive(Debug, PartialEq, Eq)]
pub struct IconStats {
    pub downloaded: usize,
    pub skipped: usize,
    pub failed: usize,
}

/// Only plain relative paths: no `..`, root or drive prefix.
fn safe_icon_path(p: &str) -> bool {
    use std::path::Component;
    !p.is_empty()
        && Path::new(p)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
        && !p.contains('\\')
}

/// Downloads each catalogue icon into `root/icons/<path>`. Individual failures are logged and
/// counted, never fatal; existing files are kept unless `force` is set.
pub fn fetch_icons(paths: &[String], src: &dyn TileSource, root: &Path, force: bool) -> IconStats {
    let mut stats = IconStats {
        downloaded: 0,
        skipped: 0,
        failed: 0,
    };
    for p in paths {
        if !safe_icon_path(p) {
            log::warn!("icon {p}: unsafe path, skipped");
            stats.failed += 1;
            continue;
        }
        let dst = root.join("icons").join(p);
        if !force && dst.exists() {
            stats.skipped += 1;
            continue;
        }
        match write_icon(src, p, &dst) {
            Ok(true) => stats.downloaded += 1,
            Ok(false) => {
                log::warn!("icon {p}: not found on server");
                stats.failed += 1;
            }
            Err(e) => {
                log::warn!("icon {p}: {e:#}");
                stats.failed += 1;
            }
        }
    }
    log::info!(
        "icons: {} downloaded, {} skipped, {} failed",
        stats.downloaded,
        stats.skipped,
        stats.failed
    );
    stats
}

/// Ok(false) when the server has no such icon. Writes via `<name>.tmp` then renames into place.
fn write_icon(src: &dyn TileSource, p: &str, dst: &Path) -> anyhow::Result<bool> {
    let Some(bytes) = src.tile(&format!("{ICON_BASE}{p}"))? else {
        return Ok(false);
    };
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut tmp_name = dst
        .file_name()
        .context("icon path has no file name")?
        .to_os_string();
    tmp_name.push(".tmp");
    let tmp = dst.with_file_name(tmp_name);
    std::fs::write(&tmp, &bytes)?;
    std::fs::rename(&tmp, dst)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};
    use std::collections::HashMap;

    struct Fake {
        tiles: HashMap<String, Vec<u8>>,
        markers: String,
    }
    impl TileSource for Fake {
        fn tile(&self, url: &str) -> anyhow::Result<Option<Vec<u8>>> {
            if url.contains("game-map-data") {
                return Ok(Some(self.markers.clone().into_bytes()));
            }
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
        let fake = Fake {
            tiles,
            markers: r#"{"allData":[]}"#.into(),
        };
        let root = std::env::temp_dir().join(format!("arcov-fetch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        assert!(fetch_map(def, &fake, &root, false).unwrap());
        let dir = map_dir(&root, "buried-city");
        let img = image::open(dir.join("reference.png")).unwrap();
        assert_eq!((img.width(), img.height()), (12, 8));
        let meta: MapMeta =
            serde_json::from_str(&std::fs::read_to_string(dir.join("meta.json")).unwrap()).unwrap();
        assert_eq!(meta.tile_px, 4.0);
        assert!(dir.join("markers.json").exists());
    }

    /// Serves tiles for every map except `fail_id`, which gets no tiles (so it fails).
    struct AllMaps {
        fail_id: &'static str,
    }
    impl TileSource for AllMaps {
        fn tile(&self, url: &str) -> anyhow::Result<Option<Vec<u8>>> {
            if url.starts_with(ICON_BASE) && !url.contains("/maps/") {
                return Ok(Some(b"icon".to_vec()));
            }
            if url.contains("game-map-data") {
                return Ok(Some(br#"{"allData":[]}"#.to_vec()));
            }
            if url.contains(self.fail_id) {
                return Ok(None);
            }
            Ok(Some(png([9, 9, 9])))
        }
    }

    #[test]
    fn fetch_all_reports_progress_and_stats_and_skips_fresh() {
        let root = std::env::temp_dir().join(format!("arcov-all-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let total = crate::maps::MAPS.len();
        let fail_id = crate::maps::MAPS[0].id;
        let src = AllMaps { fail_id };
        let mut calls = Vec::new();
        let stats = fetch_all(&root, &src, false, &mut |id, i, n| {
            calls.push((id.to_string(), i, n))
        });
        assert_eq!(calls.len(), total + 1);
        for (k, (_, i, n)) in calls[..total].iter().enumerate() {
            assert_eq!((*i, *n), (k + 1, total));
        }
        assert_eq!(calls[total], ("icons".to_string(), total, total));
        assert_eq!(stats.maps_failed, 1);
        assert_eq!(stats.maps_updated, total - 1);
        assert_eq!(stats.maps_skipped, 0);
        assert!(stats.icons.downloaded > 0);
        assert!(stats.changed());
        assert!(!map_dir(&root, fail_id).join("meta.json").exists());

        // Everything but the failed map is fresh now; icons exist.
        let again = fetch_all(&root, &src, false, &mut |_, _, _| {});
        assert_eq!(again.maps_skipped, total - 1);
        assert_eq!(again.maps_failed, 1);
        assert_eq!(again.maps_updated, 0);
        assert_eq!(again.icons.downloaded, 0);
        assert!(!again.changed());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn fetch_map_returns_false_when_skipped() {
        let def = crate::maps::by_id("dam").unwrap();
        let mut tiles = HashMap::new();
        tiles.insert(def.tile_url_for(0, 0), png([1, 1, 1]));
        let fake = Fake {
            tiles,
            markers: r#"{"allData":[]}"#.into(),
        };
        let root = std::env::temp_dir().join(format!("arcov-skip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        assert!(fetch_map(def, &fake, &root, false).unwrap());
        assert!(!fetch_map(def, &fake, &root, false).unwrap());
        assert!(fetch_map(def, &fake, &root, true).unwrap());
        let _ = std::fs::remove_dir_all(&root);
    }

    fn seeded_fake(def: &MapDef) -> Fake {
        let mut tiles = HashMap::new();
        tiles.insert(def.tile_url_for(0, 0), png([1, 1, 1]));
        Fake {
            tiles,
            markers: r#"{"allData":[]}"#.into(),
        }
    }

    #[test]
    fn missing_reference_or_corrupt_meta_is_refetched() {
        let def = crate::maps::by_id("dam").unwrap();
        let fake = seeded_fake(def);
        let root = std::env::temp_dir().join(format!("arcov-stale-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = map_dir(&root, def.id);
        assert!(fetch_map(def, &fake, &root, false).unwrap());
        assert!(!fetch_map(def, &fake, &root, false).unwrap());
        std::fs::remove_file(dir.join("reference.png")).unwrap();
        assert!(fetch_map(def, &fake, &root, false).unwrap());
        assert!(dir.join("reference.png").exists());
        std::fs::remove_file(dir.join("markers.json")).unwrap();
        assert!(fetch_map(def, &fake, &root, false).unwrap());
        std::fs::write(dir.join("meta.json"), "{ not json").unwrap();
        assert!(fetch_map(def, &fake, &root, false).unwrap());
        assert!(!fetch_map(def, &fake, &root, false).unwrap());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cancelled_download_fetches_nothing() {
        let root = std::env::temp_dir().join(format!("arcov-cancel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let src = AllMaps { fail_id: "none" };
        let stats = fetch_all_cancellable(
            &root,
            &src,
            false,
            &AtomicBool::new(true),
            &mut |_, _, _| panic!("no progress when cancelled"),
        );
        assert!(!stats.changed());
        assert_eq!(stats.maps_updated + stats.maps_failed, 0);
        assert!(!root.exists());
    }

    #[test]
    fn rejects_unsafe_icon_paths() {
        assert!(safe_icon_path("map-icons/a.png"));
        for bad in [
            "",
            "../x.png",
            "a/../../x.png",
            "/abs.png",
            "C:/x.png",
            "a\\b.png",
        ] {
            assert!(!safe_icon_path(bad), "{bad}");
        }
        let root = std::env::temp_dir().join(format!("arcov-unsafe-{}", std::process::id()));
        struct Never;
        impl TileSource for Never {
            fn tile(&self, _: &str) -> anyhow::Result<Option<Vec<u8>>> {
                panic!("must not download");
            }
        }
        let s = fetch_icons(&["../evil.png".to_string()], &Never, &root, false);
        assert_eq!((s.downloaded, s.failed), (0, 1));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn fetch_icons_downloads_skips_and_tolerates_failures() {
        struct Fake;
        impl TileSource for Fake {
            fn tile(&self, url: &str) -> anyhow::Result<Option<Vec<u8>>> {
                assert!(url.starts_with(ICON_BASE));
                if url.ends_with("missing.png") {
                    Ok(None)
                } else if url.ends_with("boom.png") {
                    anyhow::bail!("network down")
                } else {
                    Ok(Some(url.as_bytes().to_vec()))
                }
            }
        }
        let root = std::env::temp_dir().join(format!("arcov-icons-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let paths = vec![
            "map-icons/a.png".to_string(),
            "icons/b.webp".to_string(),
            "map-icons/missing.png".to_string(),
            "map-icons/boom.png".to_string(),
        ];
        let s = fetch_icons(&paths, &Fake, &root, false);
        assert_eq!(
            s,
            IconStats {
                downloaded: 2,
                skipped: 0,
                failed: 2
            }
        );
        assert_eq!(
            std::fs::read(root.join("icons/map-icons/a.png")).unwrap(),
            format!("{ICON_BASE}map-icons/a.png").into_bytes()
        );
        assert!(root.join("icons/icons/b.webp").exists());
        assert!(!root.join("icons/map-icons/a.png.tmp").exists());
        let again = fetch_icons(&paths[..2], &Fake, &root, false);
        assert_eq!(
            again,
            IconStats {
                downloaded: 0,
                skipped: 2,
                failed: 0
            }
        );
        let forced = fetch_icons(&paths[..1], &Fake, &root, true);
        assert_eq!(forced.downloaded, 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn failed_markers_fetch_keeps_existing_data() {
        let def = crate::maps::by_id("riven-tides").unwrap();
        let root = std::env::temp_dir().join(format!("arcov-fetch-keep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = map_dir(&root, def.id);
        std::fs::create_dir_all(&dir).unwrap();
        for (name, body) in [
            ("reference.png", "old-ref"),
            ("markers.json", "old-markers"),
            ("meta.json", "old-meta"),
        ] {
            std::fs::write(dir.join(name), body).unwrap();
        }
        let mut tiles = HashMap::new();
        tiles.insert(def.tile_url_for(0, 0), png([1, 2, 3]));
        let fake = Fake {
            tiles,
            markers: "not json".into(),
        };
        assert!(fetch_map(def, &fake, &root, true).is_err());
        for (name, body) in [
            ("reference.png", "old-ref"),
            ("markers.json", "old-markers"),
            ("meta.json", "old-meta"),
        ] {
            assert_eq!(
                std::fs::read_to_string(dir.join(name)).unwrap(),
                body,
                "{name} was clobbered"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
