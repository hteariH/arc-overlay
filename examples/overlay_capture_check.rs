//! Programmatic check that the overlay window is excluded from WGC screen capture
//! (`WDA_EXCLUDEFROMCAPTURE`) and matches primary monitor physical resolution.
//!
//! Run: `cargo run --release --example overlay_capture_check`

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

static LOG_ERRORS: AtomicUsize = AtomicUsize::new(0);

struct CountingLogger;

impl log::Log for CountingLogger {
    fn enabled(&self, meta: &log::Metadata) -> bool {
        meta.level() <= log::Level::Warn
    }
    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            eprintln!("[{}] {}", record.level(), record.args());
            if record.level() == log::Level::Error {
                LOG_ERRORS.fetch_add(1, Ordering::SeqCst);
            }
        }
    }
    fn flush(&self) {}
}

static LOGGER: CountingLogger = CountingLogger;

fn grab_one(cap: &arc_overlay::capture::Capturer) -> anyhow::Result<image::GrayImage> {
    for _ in 0..10 {
        if let Some(img) = cap.grab(Duration::from_millis(500)) {
            return Ok(img);
        }
    }
    anyhow::bail!("timed out waiting for a capture frame")
}

fn patch_stats(img: &image::GrayImage, cx: u32, cy: u32, half: u32) -> (u8, u8, f64, usize) {
    let x0 = cx.saturating_sub(half);
    let y0 = cy.saturating_sub(half);
    let x1 = (cx + half).min(img.width());
    let y1 = (cy + half).min(img.height());
    let mut min_v = u8::MAX;
    let mut max_v = u8::MIN;
    let mut sum = 0u64;
    let mut count = 0usize;
    let mut eq_76 = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let v = img.get_pixel(x, y).0[0];
            min_v = min_v.min(v);
            max_v = max_v.max(v);
            sum += v as u64;
            count += 1;
            if v == 76 {
                eq_76 += 1;
            }
        }
    }
    (min_v, max_v, sum as f64 / count.max(1) as f64, eq_76)
}

fn main() -> anyhow::Result<()> {
    let _ = log::set_logger(&LOGGER);
    log::set_max_level(log::LevelFilter::Warn);

    let mut ov = arc_overlay::overlay::Overlay::new()?;
    let (w, h) = ov.size();
    let (cx, cy) = (w / 2, h / 2);

    // Baseline capture before presenting anything to the overlay.
    let baseline = {
        let cap = arc_overlay::capture::Capturer::start_primary()?;
        grab_one(&cap)?
    };
    let base_center = baseline.get_pixel(cx, cy).0[0];
    let (b_min, b_max, b_mean, b_eq76) = patch_stats(&baseline, cx, cy, 100);
    println!(
        "baseline: capture={}x{}, overlay={}x{}, center=({cx},{cy})={}, 200x200 patch min={b_min} max={b_max} mean={b_mean:.2} eq76={b_eq76}",
        baseline.width(),
        baseline.height(),
        w,
        h,
        base_center
    );
    assert_eq!(
        (w, h),
        (baseline.width(), baseline.height()),
        "overlay size must match physical capture size (DPI awareness check)"
    );

    // Present an opaque red (255, 0, 0, 255) 200x200 square at screen centre.
    // Under BT.601 luma ((77*255) >> 8), opaque red maps to gray 76.
    let mut pm = tiny_skia::Pixmap::new(w, h).expect("valid pixmap size");
    let mut paint = tiny_skia::Paint::default();
    paint.set_color_rgba8(255, 0, 0, 255);
    pm.fill_rect(
        tiny_skia::Rect::from_xywh(w as f32 / 2.0 - 100.0, h as f32 / 2.0 - 100.0, 200.0, 200.0)
            .unwrap(),
        &paint,
        tiny_skia::Transform::identity(),
        None,
    );
    ov.present(&pm);

    // Pump messages briefly so DWM has composited the layered window.
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_millis(250) {
        assert!(ov.pump(), "unexpected WM_QUIT while presenting overlay");
        std::thread::sleep(Duration::from_millis(16));
    }

    // Start a fresh capture session while the overlay is displayed and grab a frame.
    let with_overlay = {
        let cap = arc_overlay::capture::Capturer::start_primary()?;
        let frame = grab_one(&cap)?;
        assert!(ov.pump(), "unexpected WM_QUIT during capture");
        frame
    };
    let ov_center = with_overlay.get_pixel(cx, cy).0[0];
    let (o_min, o_max, o_mean, o_eq76) = patch_stats(&with_overlay, cx, cy, 100);
    println!(
        "with red overlay: capture={}x{}, center=({cx},{cy})={}, 200x200 patch min={o_min} max={o_max} mean={o_mean:.2} eq76={o_eq76}",
        with_overlay.width(),
        with_overlay.height(),
        ov_center
    );

    assert_ne!(
        ov_center, 76,
        "centre pixel is 76 (opaque red luma) — overlay may have leaked into capture!"
    );

    // Also present opaque white (gray 255) to confirm capture is unaffected by overlay color changes.
    paint.set_color_rgba8(255, 255, 255, 255);
    pm.fill_rect(
        tiny_skia::Rect::from_xywh(w as f32 / 2.0 - 100.0, h as f32 / 2.0 - 100.0, 200.0, 200.0)
            .unwrap(),
        &paint,
        tiny_skia::Transform::identity(),
        None,
    );
    ov.present(&pm);
    let t1 = Instant::now();
    while t1.elapsed() < Duration::from_millis(250) {
        assert!(ov.pump(), "unexpected WM_QUIT while presenting white overlay");
        std::thread::sleep(Duration::from_millis(16));
    }
    let with_white = {
        let cap = arc_overlay::capture::Capturer::start_primary()?;
        let frame = grab_one(&cap)?;
        assert!(ov.pump(), "unexpected WM_QUIT during white capture");
        frame
    };
    let white_center = with_white.get_pixel(cx, cy).0[0];
    let (w_min, w_max, w_mean, _) = patch_stats(&with_white, cx, cy, 100);
    println!(
        "with white overlay: capture={}x{}, center=({cx},{cy})={}, 200x200 patch min={w_min} max={w_max} mean={w_mean:.2}",
        with_white.width(),
        with_white.height(),
        white_center
    );
    assert_ne!(
        white_center, 255,
        "centre pixel is 255 (opaque white luma) — overlay may have leaked into capture!"
    );

    // Explicitly drop overlay after all captures complete.
    drop(ov);
    let log_errors = LOG_ERRORS.load(Ordering::SeqCst);
    assert_eq!(
        log_errors, 0,
        "expected 0 log errors (e.g. UpdateLayeredWindow), saw {log_errors}"
    );
    println!("PASS: overlay excluded from capture (red=76 and white=255 absent from WGC frames, 0 log errors)");
    Ok(())
}
