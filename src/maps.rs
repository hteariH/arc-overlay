use crate::fetch::{MapMeta, map_dir};
use crate::geom::CoordMap;
use crate::markers;
use anyhow::Context;
use std::path::Path;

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
    MapDef {
        id: "dam",
        title: "DAM BATTLEGROUNDS",
        tile_url: "/arc-raiders/maps/dam/20260112-q85/{z}/{x}/{y}.webp",
        tile_size: 256.0,
        zoom: 3,
        world: [
            1634.8691424096007,
            5260.799310066582,
            3292.914501442535,
            2848.1510404315172,
        ],
        tile: [
            1509.4971770749603 / 32.0,
            4864.125 / 32.0,
            3048.3572746351233 / 32.0,
            2625.3233572578824 / 32.0,
        ],
    },
    MapDef {
        id: "spaceport",
        title: "SPACEPORT",
        tile_url: "/arc-raiders/maps/spaceport/20260114-q85/{z}/{x}/{y}.webp",
        tile_size: 512.0,
        zoom: 4,
        world: [1781.4843302764823, 2424.75, 3421.448788892414, 5104.75],
        tile: [
            3416.484711417113 / 32.0,
            4478.25 / 32.0,
            6437.712566726013 / 32.0,
            9413.25 / 32.0,
        ],
    },
    MapDef {
        id: "buried-city",
        title: "BURIED CITY",
        tile_url: "/arc-raiders/maps/buried-city/20260112-q85/{z}/{x}/{y}.webp",
        tile_size: 512.0,
        zoom: 3,
        world: STD_WORLD,
        tile: STD_TILE,
    },
    MapDef {
        id: "blue-gate",
        title: "THE BLUE GATE",
        tile_url: "/arc-raiders/maps/blue-gate/20260112-q85/{z}/{x}/{y}.webp",
        tile_size: 512.0,
        zoom: 3,
        world: [
            7416.0,
            6553.450942288329,
            3439.2663383876925,
            9597.991683705897,
        ],
        tile: [
            7456.756734878541 / 32.0,
            6538.616405632005 / 32.0,
            3438.0041235046288 / 32.0,
            9613.10436501387 / 32.0,
        ],
    },
    MapDef {
        id: "stella-montis",
        title: "STELLA MONTIS",
        tile_url: "/arc-raiders/maps/stella-montis/v3/default/{z}/{x}_{y}.webp",
        tile_size: 256.0,
        zoom: 3,
        world: [3412.0, 2206.0, 1362.0, 4874.0],
        tile: [3599.0 / 32.0, 2071.0 / 32.0, 1288.0 / 32.0, 5081.0 / 32.0],
    },
    MapDef {
        id: "riven-tides",
        title: "RIVEN TIDES",
        tile_url: "/arc-raiders/maps/riven-tides/20260428-q85/{z}/{x}/{y}.webp",
        tile_size: 512.0,
        zoom: 3,
        world: STD_WORLD,
        tile: STD_TILE,
    },
    MapDef {
        id: "pendola-pass",
        title: "PENDOLA PASS",
        tile_url: "/arc-raiders/maps/pendola-pass/20261005b-satellite/{z}/{x}/{y}.webp",
        tile_size: 512.0,
        zoom: 3,
        world: STD_WORLD,
        tile: STD_TILE,
    },
];

pub fn by_id(id: &str) -> Option<&'static MapDef> {
    MAPS.iter().find(|m| m.id == id)
}

/// Loads a downloaded map (markers and coordinate transform) from under `root`.
pub fn load_map(root: &Path, id: &str) -> anyhow::Result<(Vec<markers::Marker>, CoordMap)> {
    let dir = map_dir(root, id);
    let meta_path = dir.join("meta.json");
    let meta_json = std::fs::read_to_string(&meta_path)
        .with_context(|| format!("reading {}", meta_path.display()))?;
    let meta: MapMeta = serde_json::from_str(&meta_json)
        .with_context(|| format!("parsing {}", meta_path.display()))?;
    let def = by_id(id).ok_or_else(|| anyhow::anyhow!("unknown map {id}"))?;
    // An interrupted update can leave a new reference.png next to an old meta.json.
    let ref_path = dir.join("reference.png");
    let dims = image::ImageReader::open(&ref_path)
        .and_then(|r| r.with_guessed_format())
        .map_err(anyhow::Error::from)
        .and_then(|r| r.into_dimensions().map_err(anyhow::Error::from))
        .with_context(|| format!("reading {}", ref_path.display()))?;
    anyhow::ensure!(
        dims == (meta.width, meta.height),
        "{id}: meta.json says {}x{} but reference.png is {}x{} (interrupted update?)",
        meta.width,
        meta.height,
        dims.0,
        dims.1
    );
    Ok((
        markers::load_markers(&dir.join("markers.json"))?,
        def.coord_map(meta.tile_px),
    ))
}

/// Markers of every map that has complete data under `root`, in `MAPS` order.
pub fn load_all_markers(root: &Path) -> Vec<(&'static str, Vec<markers::Marker>)> {
    MAPS.iter()
        .filter_map(|m| match load_map(root, m.id) {
            Ok((ms, _)) => Some((m.id, ms)),
            Err(e) => {
                log::debug!("{}: {e:#}", m.id);
                None
            }
        })
        .collect()
}

impl MapDef {
    pub fn coord_map(&self, tile_px: f64) -> CoordMap {
        CoordMap::from_extents(self.world, self.tile, self.tile_size, self.zoom, tile_px)
    }
    pub fn tile_url_for(&self, x: u32, y: u32) -> String {
        let path = self
            .tile_url
            .replace("{z}", &self.zoom.to_string())
            .replace("{x}", &x.to_string())
            .replace("{y}", &y.to_string());
        format!("{CDN}{path}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_has_seven_maps_and_urls() {
        assert_eq!(MAPS.len(), 7);
        let dam = by_id("dam").unwrap();
        assert_eq!(
            dam.tile_url_for(3, 2),
            "https://static.metaforge.app/arc-raiders/maps/dam/20260112-q85/3/3/2.webp"
        );
        let sm = by_id("stella-montis").unwrap();
        assert_eq!(
            sm.tile_url_for(1, 4),
            "https://static.metaforge.app/arc-raiders/maps/stella-montis/v3/default/3/1_4.webp"
        );
        assert!(by_id("nope").is_none());
    }
    #[test]
    fn load_map_rejects_meta_reference_size_mismatch() {
        let root = std::env::temp_dir().join(format!("arcov-loadmap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = map_dir(&root, "dam");
        std::fs::create_dir_all(&dir).unwrap();
        image::RgbImage::new(4, 4)
            .save(dir.join("reference.png"))
            .unwrap();
        let meta = MapMeta {
            map_id: "dam".into(),
            tile_px: 4.0,
            width: 8,
            height: 8,
            fetched_at_unix: 0,
        };
        std::fs::write(dir.join("meta.json"), serde_json::to_string(&meta).unwrap()).unwrap();
        let err = load_map(&root, "dam").unwrap_err();
        assert!(format!("{err:#}").contains("interrupted update"), "{err:#}");
        let _ = std::fs::remove_dir_all(&root);
    }
    #[test]
    fn load_all_markers_skips_missing_maps() {
        let root = std::env::temp_dir().join(format!("arcov-allmarkers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        assert!(load_all_markers(&root).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
