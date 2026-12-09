use crate::{
    config::{Config, Regions},
    geom::{CoordMap, Similarity},
    markers::Marker,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapView {
    pub map_id: &'static str,
    pub ref_to_screen: Similarity,
    pub votes: usize,
}

pub struct PreparedMap {
    pub coord: CoordMap,
    pub markers: Vec<(f64, f64, usize)>,
}

impl PreparedMap {
    pub fn new(markers: &[Marker], coord: CoordMap, cfg: &Config) -> PreparedMap {
        let markers = markers
            .iter()
            .filter_map(|m| {
                let g = cfg.group_of(m)?;
                let (x, y) = coord.to_ref(m.lng, m.lat);
                Some((x, y, g))
            })
            .collect();
        PreparedMap { coord, markers }
    }
}

/// Screen points of enabled markers inside the viewport and outside every UI panel.
/// `regions_px` must already be scaled to screen pixels.
pub fn visible(
    pm: &PreparedMap,
    view: &MapView,
    regions_px: &Regions,
    enabled: &[bool],
) -> Vec<(f32, f32, usize)> {
    pm.markers
        .iter()
        .filter(|m| enabled.get(m.2).copied().unwrap_or(false))
        .filter_map(|&(x, y, g)| {
            let p = view.ref_to_screen.apply((x, y));
            let ok =
                regions_px.viewport.contains(p) && !regions_px.panels.iter().any(|r| r.contains(p));
            ok.then_some((p.0 as f32, p.1 as f32, g))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::Config,
        geom::{AxisMap, CoordMap, Rect, Similarity},
        markers::Marker,
    };
    fn mk(lng: f64, lat: f64, cat: &str) -> Marker {
        Marker {
            id: "m".into(),
            lat,
            lng,
            category: cat.into(),
            subcategory: "x".into(),
            behind_locked_door: false,
            instance_name: None,
        }
    }
    #[test]
    fn projects_filters_viewport_panels_and_disabled_groups() {
        let cfg = Config::default();
        let ident = CoordMap {
            x: AxisMap {
                scale: 1.0,
                offset: 0.0,
            },
            y: AxisMap {
                scale: 1.0,
                offset: 0.0,
            },
        };
        let pm = PreparedMap::new(
            &[
                mk(500.0, 500.0, "containers"),
                mk(100.0, 500.0, "containers"),
                mk(600.0, 500.0, "quests"),
                mk(700.0, 500.0, "unknown"),
            ],
            ident,
            &cfg,
        );
        assert_eq!(pm.markers.len(), 3); // unknown dropped
        let view = MapView {
            map_id: "dam",
            ref_to_screen: Similarity {
                s: 2.0,
                tx: 0.0,
                ty: 0.0,
            },
            votes: 100,
        };
        let regions = crate::config::Regions {
            tab: Rect {
                x0: 0.0,
                y0: 0.0,
                x1: 1.0,
                y1: 1.0,
            },
            viewport: Rect {
                x0: 0.0,
                y0: 0.0,
                x1: 1900.0,
                y1: 1100.0,
            },
            detect: Rect {
                x0: 0.0,
                y0: 0.0,
                x1: 1.0,
                y1: 1.0,
            },
            panels: vec![Rect {
                x0: 0.0,
                y0: 0.0,
                x1: 400.0,
                y1: 1100.0,
            }],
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

    #[test]
    fn excludes_outside_viewport_and_handles_short_enabled_slice() {
        let cfg = Config::default();
        let coord = CoordMap {
            x: AxisMap {
                scale: 0.5,
                offset: 10.0,
            },
            y: AxisMap {
                scale: 0.5,
                offset: 20.0,
            },
        };
        let pm = PreparedMap::new(
            &[
                mk(100.0, 200.0, "containers"), // ref (60, 120) -> screen (130, 260) inside
                mk(2000.0, 200.0, "containers"), // ref (1010, 120) -> screen (2030, 260) outside viewport
                mk(-100.0, 200.0, "containers"), // ref (-40, 120) -> screen (-70, 260) outside viewport
            ],
            coord,
            &cfg,
        );
        let view = MapView {
            map_id: "dam",
            ref_to_screen: Similarity {
                s: 2.0,
                tx: 10.0,
                ty: 20.0,
            },
            votes: 42,
        };
        let regions = Regions {
            tab: Rect {
                x0: 0.0,
                y0: 0.0,
                x1: 1.0,
                y1: 1.0,
            },
            viewport: Rect {
                x0: 0.0,
                y0: 0.0,
                x1: 1900.0,
                y1: 1100.0,
            },
            detect: Rect {
                x0: 0.0,
                y0: 0.0,
                x1: 1.0,
                y1: 1.0,
            },
            panels: vec![],
        };
        let loot = cfg.groups.iter().position(|g| g.name == "Loot").unwrap();
        let enabled = vec![true; cfg.groups.len()];
        assert_eq!(
            visible(&pm, &view, &regions, &enabled),
            vec![(130.0, 260.0, loot)]
        );
        assert!(visible(&pm, &view, &regions, &[]).is_empty());
    }
}
