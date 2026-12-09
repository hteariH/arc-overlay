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
        let mut maps = Vec::new();
        for def in MAPS.iter() {
            let p = map_dir(root, def.id).join("reference.png");
            match image::open(&p) {
                Ok(img) => {
                    let t0 = std::time::Instant::now();
                    let pyr = RefPyramid::build(&img.to_luma8(), &pairs);
                    log::info!("{}: built pyramid ({} levels) in {:.2?}", def.id, pyr.levels.len(), t0.elapsed());
                    maps.push((def.id, pyr));
                }
                Err(e) => {
                    log::warn!("{}: no reference at {} ({e})", def.id, p.display());
                }
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn load_errors_when_no_maps_present() {
        let dir = std::env::temp_dir().join(format!("arcov-det-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let err = Detector::load(&dir).err().expect("expected error on empty dir");
        assert!(err.to_string().contains("no map data"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_reads_available_maps_sequentially_and_lists_them() {
        let dir = std::env::temp_dir().join(format!("arcov-det-load-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let dam_dir = map_dir(&dir, "dam");
        std::fs::create_dir_all(&dam_dir).unwrap();
        image::GrayImage::new(64, 64).save(dam_dir.join("reference.png")).unwrap();
        let det = Detector::load(&dir).unwrap();
        assert_eq!(det.loaded_maps(), vec!["dam"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn detect_returns_unknown_when_map_open_but_unmatched() {
        let mut det = Detector::from_pyramids(vec![]);
        let img = image::open("tests/fixtures/dam_mid.png").unwrap().to_luma8();
        let (w, h) = (img.width() as f64, img.height() as f64);
        let r = Config::default().regions;
        let regions = Regions {
            tab: r.tab.scaled(w, h),
            viewport: r.viewport.scaled(w, h),
            detect: r.detect.scaled(w, h),
            panels: r.panels.iter().map(|p| p.scaled(w, h)).collect(),
        };
        assert_eq!(det.detect(&img, &regions), Detection::Unknown);
    }
}
