use arc_overlay::{
    config::Config,
    detector::{Detection, Detector},
    features::{extract, test_pairs},
    geom::Similarity,
    matcher::{self, RefPyramid},
};
use std::sync::OnceLock;

/// The Dam reference image is MetaForge data and is not committed. Without it these tests
/// skip, unless ARC_OVERLAY_REQUIRE_DATA is set (CI), where a missing download must fail.
fn skip_without_data() -> bool {
    if std::path::Path::new("data/maps/dam/reference.png").exists() {
        return false;
    }
    assert!(
        std::env::var_os("ARC_OVERLAY_REQUIRE_DATA").is_none(),
        "data/maps/dam missing but ARC_OVERLAY_REQUIRE_DATA is set"
    );
    eprintln!(
        "skipping: run `cargo run --release --bin arc-overlay-data -- fetch --map dam` first"
    );
    true
}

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
    let screen = image::open(format!("tests/fixtures/{fixture}"))
        .unwrap()
        .to_luma8();
    let (w, h) = screen.dimensions();
    let detect = Config::default().regions.detect.scaled(w as f64, h as f64);
    let (work, screen_to_work) = matcher::to_work(&screen, &detect);
    let feats = extract(&work, 1500, &test_pairs());
    let pyr = reference();
    let found = matcher::find(&feats, pyr, 0..pyr.levels.len())?;
    Some((
        found.ref_to_work.then(&screen_to_work.inverse()),
        found.votes,
    ))
}

fn check(fixture: &str, s: f64, tx: f64, ty: f64) {
    let (t, votes) = locate(fixture).expect("map not found");
    assert!(
        (t.s / s - 1.0).abs() < 0.02,
        "{fixture}: s={} want {s} (votes {votes})",
        t.s
    );
    assert!(
        (t.tx - tx).abs() < 6.0 && (t.ty - ty).abs() < 6.0,
        "{fixture}: t=({},{}) want ({tx},{ty})",
        t.tx,
        t.ty
    );
}

/// Sharp 4K input (nearest-neighbour blow-up of the 2000-px fixture, so pixel-level detail
/// that a plain bilinear 2× shrink would alias): the fit must match ground truth × 1.92.
#[test]
fn finds_mid_on_sharp_4k_screen() {
    if skip_without_data() {
        return;
    }
    let small = image::open("tests/fixtures/dam_mid.png")
        .unwrap()
        .to_luma8();
    let screen = image::imageops::resize(&small, 3840, 2160, image::imageops::FilterType::Nearest);
    let detect = Config::default().regions.detect.scaled(3840.0, 2160.0);
    let (work, screen_to_work) = matcher::to_work(&screen, &detect);
    let pyr = reference();
    let found = matcher::find(
        &extract(&work, 1500, &test_pairs()),
        pyr,
        0..pyr.levels.len(),
    )
    .expect("4K: map not found");
    let t = found.ref_to_work.then(&screen_to_work.inverse());
    let k = 3840.0 / 2000.0;
    assert!(
        (t.s / (0.939 * k) - 1.0).abs() < 0.02,
        "s={} (votes {})",
        t.s,
        found.votes
    );
    assert!(
        (t.tx + 363.4 * k).abs() < 12.0 && (t.ty + 411.3 * k).abs() < 12.0,
        "t=({},{})",
        t.tx,
        t.ty
    );
}

#[test]
fn finds_far() {
    if skip_without_data() {
        return;
    }
    check("dam_far.png", 0.313, 426.7, 165.4);
}
#[test]
fn finds_mid() {
    if skip_without_data() {
        return;
    }
    check("dam_mid.png", 0.939, -363.4, -411.3);
}
#[test]
fn finds_near() {
    if skip_without_data() {
        return;
    }
    check("dam_near.png", 0.938, -884.7, 104.2);
}

#[test]
fn hatch_marker_lands_on_hatch_icon() {
    if skip_without_data() {
        return;
    }
    let (t, _) = locate("dam_mid.png").unwrap();
    let cm = arc_overlay::maps::by_id("dam").unwrap().coord_map(512.0);
    let p = t.apply(cm.to_ref(3095.0, 1736.0));
    assert!(
        (p.0 - 976.0).abs() < 8.0 && (p.1 - 341.0).abs() < 8.0,
        "hatch at {p:?}"
    );
}

#[test]
fn random_noise_is_not_the_map() {
    if skip_without_data() {
        return;
    }
    let noise = image::GrayImage::from_fn(1000, 870, |x, y| {
        image::Luma([((x * 7919 + y * 104729) % 251) as u8])
    });
    let feats = extract(&noise, 1500, &test_pairs());
    let pyr = reference();
    assert!(matcher::find(&feats, pyr, 0..pyr.levels.len()).is_none());
}

fn detector() -> Detector {
    let img = image::open("data/maps/dam/reference.png")
        .expect("run the dam fetch first")
        .to_luma8();
    Detector::from_pyramids(vec![("dam", RefPyramid::build(&img, &test_pairs()))])
}

fn regions_for(img: &image::GrayImage) -> arc_overlay::config::Regions {
    let r = Config::default().regions;
    let (w, h) = (img.width() as f64, img.height() as f64);
    arc_overlay::config::Regions {
        tab: r.tab.scaled(w, h),
        viewport: r.viewport.scaled(w, h),
        detect: r.detect.scaled(w, h),
        panels: r.panels.iter().map(|p| p.scaled(w, h)).collect(),
    }
}

#[test]
fn detector_finds_dam_and_tracks_fast() {
    if skip_without_data() {
        return;
    }
    let mut d = detector();
    let img = image::open("tests/fixtures/dam_mid.png")
        .unwrap()
        .to_luma8();
    let regions = regions_for(&img);
    let t0 = std::time::Instant::now();
    let Detection::Found(v1) = d.detect(&img, &regions, false) else {
        panic!("not found")
    };
    let full = t0.elapsed();
    assert_eq!(v1.map_id, "dam");
    let t1 = std::time::Instant::now();
    let Detection::Found(v2) = d.detect(&img, &regions, false) else {
        panic!("lost track")
    };
    let track = t1.elapsed();
    assert!((v1.ref_to_screen.s - v2.ref_to_screen.s).abs() < 1e-3);
    assert!(
        track < full,
        "tracking {track:?} should be faster than acquire {full:?}"
    );
    eprintln!("acquire {full:?}, track {track:?}");
}

#[test]
fn detector_reports_closed_on_black_screen() {
    if skip_without_data() {
        return;
    }
    let mut d = detector();
    let img = image::GrayImage::new(2000, 1125);
    assert!(matches!(
        d.detect(&img, &regions_for(&img), false),
        Detection::Closed
    ));
}

#[test]
fn detector_fallback_recovers_on_zoom_jump() {
    if skip_without_data() {
        return;
    }
    let mut d = detector();
    let mid = image::open("tests/fixtures/dam_mid.png")
        .unwrap()
        .to_luma8();
    let far = image::open("tests/fixtures/dam_far.png")
        .unwrap()
        .to_luma8();
    let Detection::Found(v_mid) = d.detect(&mid, &regions_for(&mid), false) else {
        panic!("mid not found")
    };
    assert_eq!(v_mid.map_id, "dam");
    // Jump from mid zoom (level 16) to far zoom (~level 7): tracking window fails, fallback finds far.
    let Detection::Found(v_far) = d.detect(&far, &regions_for(&far), false) else {
        panic!("far fallback failed")
    };
    assert_eq!(v_far.map_id, "dam");
    assert!(
        (v_far.ref_to_screen.s / 0.313 - 1.0).abs() < 0.02,
        "s={}",
        v_far.ref_to_screen.s
    );
    assert!(
        (v_far.ref_to_screen.tx - 426.7).abs() < 6.0
            && (v_far.ref_to_screen.ty - 165.4).abs() < 6.0
    );
}

#[test]
#[ignore]
fn bench_detect_breakdown() {
    if skip_without_data() {
        return;
    }
    use arc_overlay::mapopen::is_map_open;
    use std::time::Instant;

    let pairs = test_pairs();
    let img = image::open("tests/fixtures/dam_mid.png")
        .unwrap()
        .to_luma8();
    let regions = regions_for(&img);
    let pyr = reference();

    // Warm up template OnceLock and caches
    let _ = is_map_open(&img, &regions.tab);

    let runs = 5;
    let mut t_open = Vec::with_capacity(runs);
    let mut t_work = Vec::with_capacity(runs);
    let mut t_extract = Vec::with_capacity(runs);
    let mut t_find_acq = Vec::with_capacity(runs);
    let mut t_find_trk = Vec::with_capacity(runs);

    let mut found_level = 0usize;
    let mut work_feats_count = 0usize;
    for _ in 0..runs {
        let t0 = Instant::now();
        let open = is_map_open(&img, &regions.tab);
        t_open.push(t0.elapsed());
        assert!(open);

        let t0 = Instant::now();
        let (work, _) = matcher::to_work(&img, &regions.detect);
        t_work.push(t0.elapsed());

        let t0 = Instant::now();
        let feats = extract(&work, 1500, &pairs);
        t_extract.push(t0.elapsed());
        work_feats_count = feats.pts.len();

        let t0 = Instant::now();
        let f_acq = matcher::find(&feats, pyr, 0..pyr.levels.len()).expect("acquire");
        t_find_acq.push(t0.elapsed());
        found_level = f_acq.level;

        let track_range = found_level.saturating_sub(1)..(found_level + 2).min(pyr.levels.len());
        let t0 = Instant::now();
        let f_trk = matcher::find(&feats, pyr, track_range).expect("track");
        t_find_trk.push(t0.elapsed());
        assert_eq!(f_trk.level, f_acq.level);
        assert_eq!(f_trk.votes, f_acq.votes);
    }

    let med = |v: &mut Vec<std::time::Duration>| {
        v.sort();
        v[v.len() / 2]
    };

    // Per-level single pass breakdown
    let (work, _) = matcher::to_work(&img, &regions.detect);
    let feats = extract(&work, 1500, &pairs);
    let total_ref_feats: usize = pyr.levels.iter().map(|l| l.feats.pts.len()).sum();
    eprintln!(
        "dam_mid ({}x{} -> work {}x{}), work_feats={}, pyramid_levels={}, total_ref_feats={}, matched_level={}",
        img.width(),
        img.height(),
        work.width(),
        work.height(),
        work_feats_count,
        pyr.levels.len(),
        total_ref_feats,
        found_level
    );
    for (li, lvl) in pyr.levels.iter().enumerate() {
        let t0 = Instant::now();
        let f = matcher::find(&feats, pyr, li..li + 1);
        let dt = t0.elapsed();
        eprintln!(
            "  level {:2} (scale={:.3}, ref_feats={:4}): {:>7.2}ms  votes={}",
            li,
            lvl.scale,
            lvl.feats.pts.len(),
            dt.as_secs_f64() * 1000.0,
            f.map_or(0, |x| x.votes)
        );
    }

    // 4K screen simulation for to_work and is_map_open
    let img_4k = image::imageops::resize(&img, 3840, 2160, image::imageops::FilterType::Triangle);
    let regions_4k = regions_for(&img_4k);
    let mut t_open_4k = Vec::with_capacity(runs);
    let mut t_work_4k = Vec::with_capacity(runs);
    for _ in 0..runs {
        let t0 = Instant::now();
        assert!(is_map_open(&img_4k, &regions_4k.tab));
        t_open_4k.push(t0.elapsed());

        let t0 = Instant::now();
        let (work_4k, _) = matcher::to_work(&img_4k, &regions_4k.detect);
        t_work_4k.push(t0.elapsed());
        if t_work_4k.len() == 1 {
            let feats_4k = extract(&work_4k, 1500, &pairs);
            let f_4k = matcher::find(&feats_4k, pyr, 0..pyr.levels.len()).expect("4K acquire");
            assert_eq!(f_4k.level, found_level);
            eprintln!(
                "4K dam_mid match: level={}, votes={}",
                f_4k.level, f_4k.votes
            );
        }
    }

    // Full Detector::detect calls
    let mut d = detector();
    let mut t_det_acq = Vec::with_capacity(runs);
    let mut t_det_trk = Vec::with_capacity(runs);
    for _ in 0..runs {
        // reset last via black screen
        let black = image::GrayImage::new(2000, 1125);
        assert!(matches!(
            d.detect(&black, &regions, false),
            Detection::Closed
        ));

        let t0 = Instant::now();
        assert!(matches!(
            d.detect(&img, &regions, false),
            Detection::Found(_)
        ));
        t_det_acq.push(t0.elapsed());

        let t0 = Instant::now();
        assert!(matches!(
            d.detect(&img, &regions, false),
            Detection::Found(_)
        ));
        t_det_trk.push(t0.elapsed());
    }

    eprintln!("=== Median of {runs} runs (dam_mid 2000x1125) ===");
    eprintln!(
        "is_map_open:        {:>7.2} ms",
        med(&mut t_open).as_secs_f64() * 1000.0
    );
    eprintln!(
        "to_work:            {:>7.2} ms",
        med(&mut t_work).as_secs_f64() * 1000.0
    );
    eprintln!(
        "extract:            {:>7.2} ms",
        med(&mut t_extract).as_secs_f64() * 1000.0
    );
    eprintln!(
        "find (acquire):     {:>7.2} ms",
        med(&mut t_find_acq).as_secs_f64() * 1000.0
    );
    eprintln!(
        "find (track 3 lvl): {:>7.2} ms",
        med(&mut t_find_trk).as_secs_f64() * 1000.0
    );
    eprintln!(
        "Detector::detect acquire: {:>7.2} ms",
        med(&mut t_det_acq).as_secs_f64() * 1000.0
    );
    eprintln!(
        "Detector::detect track:   {:>7.2} ms",
        med(&mut t_det_trk).as_secs_f64() * 1000.0
    );
    eprintln!("=== Median of {runs} runs (4K 3840x2160) ===");
    eprintln!(
        "is_map_open (4K):   {:>7.2} ms",
        med(&mut t_open_4k).as_secs_f64() * 1000.0
    );
    eprintln!(
        "to_work (4K):       {:>7.2} ms",
        med(&mut t_work_4k).as_secs_f64() * 1000.0
    );
}

#[test]
fn to_work_box_prefilter_maps_coordinates_like_plain_path() {
    // A point at a known screen position must land at the same work position on the box path
    // (4K detect rect ≈ 1959 px wide → f = 2) as the direct scale k = 1000 / w predicts.
    let screen = image::GrayImage::new(3840, 2160);
    let detect = Config::default().regions.detect.scaled(3840.0, 2160.0);
    let (work, t) = matcher::to_work(&screen, &detect);
    assert_eq!(work.width(), matcher::WORK_WIDTH);
    let w = (detect.x1 as u32).min(3840) - detect.x0 as u32;
    let k = matcher::WORK_WIDTH as f64 / (w / 2 * 2) as f64; // box drops a trailing odd column
    let p = t.apply((detect.x0.floor() + 500.0, detect.y0.floor() + 300.0));
    assert!(
        (p.0 - 500.0 * k).abs() < 1.0 && (p.1 - 300.0 * k).abs() < 1.0,
        "{p:?} k={k}"
    );
}

/// `dam_mid.png` with the MAP tab area painted black: the tab template cannot match.
fn tab_blanked() -> (image::GrayImage, arc_overlay::config::Regions) {
    let mut img = image::open("tests/fixtures/dam_mid.png")
        .unwrap()
        .to_luma8();
    let regions = regions_for(&img);
    let t = regions.tab;
    for y in (t.y0.floor() as u32)..(t.y1.ceil() as u32).min(img.height()) {
        for x in (t.x0.floor() as u32)..(t.x1.ceil() as u32).min(img.width()) {
            img.put_pixel(x, y, image::Luma([0]));
        }
    }
    (img, regions)
}

#[test]
fn blind_detect_finds_map_without_tab() {
    if skip_without_data() {
        return;
    }
    let (img, regions) = tab_blanked();
    let mut d = detector();
    assert_eq!(d.detect(&img, &regions, false), Detection::Closed);
    match d.detect(&img, &regions, true) {
        Detection::Found(v) => assert_eq!(v.map_id, "dam"),
        other => panic!("expected Found, got {other:?}"),
    }
}

#[test]
fn blind_detect_is_closed_on_noise_and_black() {
    if skip_without_data() {
        return;
    }
    let mut d = detector();
    let black = image::GrayImage::new(1920, 1080);
    assert_eq!(
        d.detect(&black, &regions_for(&black), true),
        Detection::Closed
    );
    let mut state = 0x1234_5678u32;
    let noise = image::GrayImage::from_fn(1920, 1080, |_, _| {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        image::Luma([(state >> 24) as u8])
    });
    assert_eq!(
        d.detect(&noise, &regions_for(&noise), true),
        Detection::Closed
    );
}

#[test]
fn blind_on_tab_matched_unrecognisable_frame_is_unknown() {
    // Tab matches but no map is loaded: blind mode must not change Unknown into Closed.
    let mut d = Detector::from_pyramids(vec![]);
    let img = image::open("tests/fixtures/dam_mid.png")
        .unwrap()
        .to_luma8();
    assert_eq!(d.detect(&img, &regions_for(&img), true), Detection::Unknown);
}

#[test]
fn blind_found_learns_tab_and_next_detect_passes_tab_check() {
    if skip_without_data() {
        return;
    }
    // A foreign-looking tab (outlined bars, e.g. another language) the embedded template rejects.
    let (mut img, regions) = tab_blanked();
    let t = regions.tab;
    for y in (t.y0 as u32)..(t.y1 as u32) {
        for x in (t.x0 as u32)..(t.x1 as u32) {
            img.put_pixel(x, y, image::Luma([if (x / 6) % 2 == 0 { 30 } else { 220 }]));
        }
    }
    let dir = std::env::temp_dir().join(format!("arcov-learn-det-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("map_tab_learned.png");
    let _ = std::fs::remove_file(&path);
    let mut d = detector();
    d.enable_tab_learning(path.clone());
    assert!(!d.has_learned_tab());
    for i in 0..3 {
        assert!(!d.has_learned_tab(), "learned too early (before call {i})");
        assert!(matches!(
            d.detect(&img, &regions, true),
            Detection::Found(_)
        ));
    }
    assert!(d.has_learned_tab());
    assert!(path.exists());
    // Tab now matches the learned template: non-blind detect finds the map.
    assert!(matches!(
        d.detect(&img, &regions, false),
        Detection::Found(_)
    ));
    // A fresh detector loads it from disk.
    let mut d2 = detector();
    d2.enable_tab_learning(path);
    assert!(d2.has_learned_tab());
    assert!(matches!(
        d2.detect(&img, &regions, false),
        Detection::Found(_)
    ));
}
