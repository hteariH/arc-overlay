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
