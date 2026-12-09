use arc_overlay::{config::Config, detector::{Detection, Detector}, features::{extract, test_pairs}, geom::Similarity, matcher::{self, RefPyramid}};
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
