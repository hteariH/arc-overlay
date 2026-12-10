use crate::{
    catalog::{EntryId, Legend},
    config::Regions,
    geom::{CoordMap, Similarity},
    markers::Marker,
    selection::Selection,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapView {
    pub map_id: &'static str,
    pub ref_to_screen: Similarity,
    pub votes: usize,
}

pub struct PreparedMap {
    pub coord: CoordMap,
    pub markers: Vec<(f64, f64, EntryId)>,
}

impl PreparedMap {
    pub fn new(markers: &[Marker], coord: CoordMap, legend: &Legend) -> PreparedMap {
        let markers = markers
            .iter()
            .filter_map(|m| {
                let g = legend.id_of(m)?;
                let (x, y) = coord.to_ref(m.lng, m.lat);
                Some((x, y, g))
            })
            .collect();
        PreparedMap { coord, markers }
    }
}

/// Screen points of shown markers inside the viewport and outside every UI panel.
/// `regions_px` must already be scaled to screen pixels.
pub fn visible(
    pm: &PreparedMap,
    view: &MapView,
    regions_px: &Regions,
    sel: &Selection,
) -> Vec<(f32, f32, EntryId)> {
    pm.markers
        .iter()
        .filter(|m| sel.is_shown(m.2))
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
        catalog::Catalog,
        config::Show,
        geom::{AxisMap, CoordMap, Rect, Similarity},
        markers::Marker,
    };
    fn mk(lng: f64, lat: f64, cat: &str, sub: &str) -> Marker {
        Marker {
            id: "m".into(),
            lat,
            lng,
            category: cat.into(),
            subcategory: sub.into(),
            behind_locked_door: false,
            instance_name: None,
        }
    }
    fn regions(panels: Vec<Rect>) -> Regions {
        let unit = Rect {
            x0: 0.0,
            y0: 0.0,
            x1: 1.0,
            y1: 1.0,
        };
        Regions {
            tab: unit,
            viewport: Rect {
                x0: 0.0,
                y0: 0.0,
                x1: 1900.0,
                y1: 1100.0,
            },
            detect: unit,
            panels,
        }
    }
    fn axis(scale: f64, offset: f64) -> AxisMap {
        AxisMap { scale, offset }
    }
    #[test]
    fn projects_filters_viewport_panels_and_hidden_entries() {
        let ident = CoordMap {
            x: axis(1.0, 0.0),
            y: axis(1.0, 0.0),
        };
        let ms = [
            mk(500.0, 500.0, "containers", "weapon_case"),
            mk(100.0, 500.0, "containers", "weapon_case"),
            mk(600.0, 500.0, "arc", "wasp"),
            mk(700.0, 500.0, "unknown", "x"),
        ];
        let legend = Legend::build(&Catalog::embedded(), ms.iter());
        let pm = PreparedMap::new(&ms, ident, &legend);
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
        let regions = regions(vec![Rect {
            x0: 0.0,
            y0: 0.0,
            x1: 400.0,
            y1: 1100.0,
        }]);
        let case = legend.id_of(&ms[0]).unwrap();
        let wasp = legend.id_of(&ms[2]).unwrap();
        let mut sel = Selection::new(&Show::default(), &legend);
        sel.set_entry(case, true);
        sel.set_entry(wasp, true);
        let v = visible(&pm, &view, &regions, &sel);
        // (100,500)->(200,1000) is under the panel
        assert_eq!(v, vec![(1000.0, 1000.0, case), (1200.0, 1000.0, wasp)]);
        sel.set_entry(wasp, false);
        assert_eq!(visible(&pm, &view, &regions, &sel).len(), 1);
        sel.set_overlay(false);
        assert!(visible(&pm, &view, &regions, &sel).is_empty());
    }

    #[test]
    fn excludes_outside_viewport() {
        let coord = CoordMap {
            x: axis(0.5, 10.0),
            y: axis(0.5, 20.0),
        };
        let ms = [
            mk(100.0, 200.0, "containers", "weapon_case"), // ref (60, 120) -> screen (130, 260) inside
            mk(2000.0, 200.0, "containers", "weapon_case"), // screen (2030, 260) outside viewport
            mk(-100.0, 200.0, "containers", "weapon_case"), // screen (-70, 260) outside viewport
        ];
        let legend = Legend::build(&Catalog::embedded(), ms.iter());
        let pm = PreparedMap::new(&ms, coord, &legend);
        let view = MapView {
            map_id: "dam",
            ref_to_screen: Similarity {
                s: 2.0,
                tx: 10.0,
                ty: 20.0,
            },
            votes: 42,
        };
        let id = legend.id_of(&ms[0]).unwrap();
        let mut sel = Selection::new(&Show::default(), &legend);
        sel.set_entry(id, true);
        assert_eq!(
            visible(&pm, &view, &regions(vec![]), &sel),
            vec![(130.0, 260.0, id)]
        );
    }
}
