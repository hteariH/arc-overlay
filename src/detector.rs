use crate::{
    config::Regions,
    features::{Pairs, extract, test_pairs},
    fetch::map_dir,
    geom::Rect,
    mapopen::{
        LearnGate, SelfHeal, is_map_open, load_learned, matches_template, save_learned, tab_inside,
        tab_patch,
    },
    maps::MAPS,
    matcher::{MIN_VOTES, RefPyramid, find_in_levels, to_work},
    project::MapView,
};
use std::path::{Path, PathBuf};

const WORK_FEATURES: usize = 1500;
/// Without the tab confirming "map open", a match must be stronger than the plain threshold.
const BLIND_MIN_VOTES: usize = 2 * MIN_VOTES;

/// Ordered scan plan: `(map_index, level_indices)`.
/// When tracking `last = Some((mi, li))`, scans `li-1..li+2` on `mi`, then the remaining levels
/// of `mi` without re-scanning already-tried levels, then all levels of every other map.
fn scan_plan(
    maps: &[(&'static str, RefPyramid)],
    last: Option<(usize, usize)>,
) -> Vec<(usize, Vec<usize>)> {
    let mut plan = Vec::new();
    if let Some((mi, li)) = last
        && let Some((_, pyr)) = maps.get(mi)
    {
        let n = pyr.levels.len();
        let lo = li.saturating_sub(1).min(n);
        let hi = li.saturating_add(2).min(n);
        if lo < hi {
            plan.push((mi, (lo..hi).collect()));
        }
        let rest: Vec<usize> = (0..n).filter(|l| !(lo..hi).contains(l)).collect();
        if !rest.is_empty() {
            plan.push((mi, rest));
        }
    }
    for (mi, (_, pyr)) in maps.iter().enumerate() {
        if last.map(|l| l.0) != Some(mi) && !pyr.levels.is_empty() {
            plan.push((mi, (0..pyr.levels.len()).collect()));
        }
    }
    plan
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Detection {
    Closed,
    Unknown,
    Found(MapView),
}

pub struct Detector {
    maps: Vec<(&'static str, RefPyramid)>,
    pairs: Pairs,
    last: Option<(usize, usize)>, // (map index, level)
    learned: Option<image::GrayImage>,
    learn_path: Option<PathBuf>,
    gate: LearnGate,
    heal: SelfHeal,
    learned_this_run: bool,
    /// Built by `empty()`: no map data at all, `detect` is always `Closed`.
    no_data: bool,
}

impl Detector {
    pub fn from_pyramids(maps: Vec<(&'static str, RefPyramid)>) -> Detector {
        Detector {
            maps,
            pairs: test_pairs(),
            last: None,
            learned: None,
            learn_path: None,
            gate: LearnGate::default(),
            heal: SelfHeal::default(),
            learned_this_run: false,
            no_data: false,
        }
    }

    /// A detector without any map (first run before the data download): always `Closed`.
    pub fn empty() -> Detector {
        Detector {
            no_data: true,
            ..Detector::from_pyramids(Vec::new())
        }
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
                    log::info!(
                        "{}: built pyramid ({} levels) in {:.2?}",
                        def.id,
                        pyr.levels.len(),
                        t0.elapsed()
                    );
                    maps.push((def.id, pyr));
                }
                Err(e) => {
                    log::warn!("{}: no reference at {} ({e})", def.id, p.display());
                }
            }
        }
        anyhow::ensure!(
            !maps.is_empty(),
            "no map data in {} — run arc-overlay-data fetch --all",
            root.display()
        );
        Ok(Detector {
            maps,
            pairs,
            last: None,
            learned: None,
            learn_path: None,
            gate: LearnGate::default(),
            heal: SelfHeal::default(),
            learned_this_run: false,
            no_data: false,
        })
    }

    /// Use `path` for the learned tab template: loads it if present and saves a new one there
    /// whenever a blind detect finds a map the embedded tab template did not recognise.
    pub fn enable_tab_learning(&mut self, path: PathBuf) {
        self.learned = load_learned(&path);
        if self.learned.is_some() {
            log::info!("learned map tab template loaded from {}", path.display());
        }
        self.learn_path = Some(path);
    }

    pub fn has_learned_tab(&self) -> bool {
        self.learned.is_some()
    }

    /// Called for each blind Found (tab not matched): learns after a stable streak, once per run.
    fn learn_tab(&mut self, screen: &image::GrayImage, tab_px: &Rect) {
        let Some(path) = self.learn_path.clone() else {
            return;
        };
        if self.learned_this_run {
            return;
        }
        if !tab_inside(screen, tab_px) {
            self.gate.reset();
            return;
        }
        let patch = tab_patch(screen, tab_px);
        if !self.gate.observe(&patch) {
            return;
        }
        match save_learned(&patch, &path) {
            Ok(()) => log::info!("learned the map tab look, saved {}", path.display()),
            Err(e) => log::warn!("cannot save {}: {e:#}", path.display()),
        }
        self.learned_this_run = true;
        self.learned = Some(patch);
    }

    fn drop_poisoned_template(&mut self) {
        log::warn!(
            "learned map tab template looks wrong (map not recognised repeatedly); dropping it"
        );
        self.learned = None;
        self.learned_this_run = false;
        self.gate.reset();
        if let Some(p) = &self.learn_path
            && let Err(e) = std::fs::remove_file(p)
        {
            log::warn!("cannot delete {}: {e}", p.display());
        }
    }

    pub fn loaded_maps(&self) -> Vec<&'static str> {
        self.maps.iter().map(|m| m.0).collect()
    }

    /// `blind`: when the MAP tab template does not match, still run feature matching (a map
    /// found means a map is open; nothing found means `Closed`, never `Unknown`).
    pub fn detect(
        &mut self,
        screen: &image::GrayImage,
        regions_px: &Regions,
        blind: bool,
    ) -> Detection {
        if self.no_data {
            return Detection::Closed;
        }
        let embedded = is_map_open(screen, &regions_px.tab);
        let learned_only = !embedded
            && self
                .learned
                .as_ref()
                .is_some_and(|l| matches_template(screen, &regions_px.tab, l));
        let tab = embedded || learned_only;
        if tab || !blind {
            self.gate.reset();
        }
        if !tab && !blind {
            self.last = None;
            return Detection::Closed;
        }
        let (work, screen_to_work) = to_work(screen, &regions_px.detect);
        let feats = extract(&work, WORK_FEATURES, &self.pairs);
        // 1) track last map on neighbouring levels, then remaining levels of that map,
        // 2) acquire across all other maps.
        for (mi, levels) in scan_plan(&self.maps, self.last) {
            if let Some(f) = find_in_levels(&feats, &self.maps[mi].1, &levels) {
                if !tab && f.votes < BLIND_MIN_VOTES {
                    continue;
                }
                if !tab {
                    self.learn_tab(screen, &regions_px.tab);
                }
                if learned_only {
                    self.heal.reset();
                }
                self.last = Some((mi, f.level));
                return Detection::Found(MapView {
                    map_id: self.maps[mi].0,
                    ref_to_screen: f.ref_to_work.then(&screen_to_work.inverse()),
                    votes: f.votes,
                });
            }
        }
        self.last = None;
        self.gate.reset();
        if tab {
            if learned_only && self.heal.unknown() {
                self.drop_poisoned_template();
            }
            Detection::Unknown
        } else {
            Detection::Closed
        }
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
        let err = Detector::load(&dir)
            .err()
            .expect("expected error on empty dir");
        assert!(err.to_string().contains("no map data"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_reads_available_maps_sequentially_and_lists_them() {
        let dir = std::env::temp_dir().join(format!("arcov-det-load-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let dam_dir = map_dir(&dir, "dam");
        std::fs::create_dir_all(&dam_dir).unwrap();
        image::GrayImage::new(64, 64)
            .save(dam_dir.join("reference.png"))
            .unwrap();
        let det = Detector::load(&dir).unwrap();
        assert_eq!(det.loaded_maps(), vec!["dam"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn detect_returns_unknown_when_map_open_but_unmatched() {
        let mut det = Detector::from_pyramids(vec![]);
        let img = image::open("tests/fixtures/dam_mid.png")
            .unwrap()
            .to_luma8();
        let (w, h) = (img.width() as f64, img.height() as f64);
        let r = Config::default().regions;
        let regions = Regions {
            tab: r.tab.scaled(w, h),
            viewport: r.viewport.scaled(w, h),
            detect: r.detect.scaled(w, h),
            panels: r.panels.iter().map(|p| p.scaled(w, h)).collect(),
        };
        assert_eq!(det.detect(&img, &regions, false), Detection::Unknown);
    }

    #[test]
    fn empty_detector_is_always_closed() {
        let mut det = Detector::empty();
        assert!(det.loaded_maps().is_empty());
        let img = image::open("tests/fixtures/dam_mid.png")
            .unwrap()
            .to_luma8();
        let (w, h) = (img.width() as f64, img.height() as f64);
        let r = Config::default().regions;
        let regions = Regions {
            tab: r.tab.scaled(w, h),
            viewport: r.viewport.scaled(w, h),
            detect: r.detect.scaled(w, h),
            panels: r.panels.iter().map(|p| p.scaled(w, h)).collect(),
        };
        assert_eq!(det.detect(&img, &regions, false), Detection::Closed);
        assert_eq!(det.detect(&img, &regions, true), Detection::Closed);
    }

    fn dummy_pyramid(n: usize) -> RefPyramid {
        use crate::{features::Features, matcher::Level};
        RefPyramid {
            levels: (0..n)
                .map(|i| Level {
                    scale: 0.1 * (i + 1) as f64,
                    feats: Features {
                        pts: vec![],
                        desc: vec![],
                    },
                })
                .collect(),
        }
    }

    #[test]
    fn scan_plan_fallback_skips_tracked_levels_without_rescan() {
        let maps = vec![("a", dummy_pyramid(8)), ("b", dummy_pyramid(4))];

        // Cold acquire: each map scanned once over all levels.
        assert_eq!(
            scan_plan(&maps, None),
            vec![(0, vec![0, 1, 2, 3, 4, 5, 6, 7]), (1, vec![0, 1, 2, 3])]
        );

        // Tracking middle level 4 on map 0: tries 3..6, then skips 3..6 for remaining levels, then map 1.
        assert_eq!(
            scan_plan(&maps, Some((0, 4))),
            vec![
                (0, vec![3, 4, 5]),
                (0, vec![0, 1, 2, 6, 7]),
                (1, vec![0, 1, 2, 3]),
            ]
        );

        // Tracking boundary level 0 on map 0: tries 0..2, then 2..8.
        assert_eq!(
            scan_plan(&maps, Some((0, 0))),
            vec![
                (0, vec![0, 1]),
                (0, vec![2, 3, 4, 5, 6, 7]),
                (1, vec![0, 1, 2, 3]),
            ]
        );

        // Tracking last level 7 on map 0: tries 6..8, then 0..6.
        assert_eq!(
            scan_plan(&maps, Some((0, 7))),
            vec![
                (0, vec![6, 7]),
                (0, vec![0, 1, 2, 3, 4, 5]),
                (1, vec![0, 1, 2, 3]),
            ]
        );

        // Tiny pyramid (<= 3 levels): tracking already covers all levels, so no fallback entry.
        let tiny = vec![("only", dummy_pyramid(3))];
        assert_eq!(scan_plan(&tiny, Some((0, 1))), vec![(0, vec![0, 1, 2])]);
    }
}
