use crate::maps::MapDef;
use anyhow::Context;
use image::RgbImage;
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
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

pub fn fetch_map(
    def: &MapDef,
    src: &dyn TileSource,
    root: &Path,
    force: bool,
) -> anyhow::Result<()> {
    let dir = map_dir(root, def.id);
    let meta_path = dir.join("meta.json");
    if !force && let Ok(s) = std::fs::read_to_string(&meta_path) {
        let m: MapMeta = serde_json::from_str(&s)?;
        if now().saturating_sub(m.fetched_at_unix) < 24 * 3600 {
            log::info!("{}: fetched < 24h ago, skipping (use --force)", def.id);
            return Ok(());
        }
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
    Ok(())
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
        fetch_map(def, &fake, &root, false).unwrap();
        let dir = map_dir(&root, "buried-city");
        let img = image::open(dir.join("reference.png")).unwrap();
        assert_eq!((img.width(), img.height()), (12, 8));
        let meta: MapMeta =
            serde_json::from_str(&std::fs::read_to_string(dir.join("meta.json")).unwrap()).unwrap();
        assert_eq!(meta.tile_px, 4.0);
        assert!(dir.join("markers.json").exists());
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
