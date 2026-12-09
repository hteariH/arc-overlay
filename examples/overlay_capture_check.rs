//! Checks that the overlay is invisible to screen capture, with a positive control:
//! the same red square IS captured once exclusion is turned off.
//! Run: `cargo run --release --example overlay_capture_check`
use arc_overlay::{capture::Capturer, overlay::Overlay};
use std::time::Duration;

const RED_GRAY: u8 = 76; // bgra_to_gray of opaque (255,0,0)
const HALF: u32 = 50;    // 100×100 patch inside the 200×200 square

/// A fresh capture session per grab: WGC only emits frames on screen change, and the first
/// frame of a new session is always delivered.
fn grab(ov: &Overlay) -> anyhow::Result<image::GrayImage> {
    let cap = Capturer::start_primary()?;
    for _ in 0..20 {
        ov.pump();
        if let Some(img) = cap.grab(Duration::from_millis(250)) { return Ok(img); }
    }
    anyhow::bail!("no capture frame")
}

/// Fraction of pixels in the centre patch equal to the red square's gray value.
fn red_fraction(img: &image::GrayImage) -> f64 {
    let (cx, cy) = (img.width() / 2, img.height() / 2);
    let mut hit = 0;
    for y in cy - HALF..cy + HALF { for x in cx - HALF..cx + HALF {
        if img.get_pixel(x, y).0[0] == RED_GRAY { hit += 1; }
    }}
    hit as f64 / (4 * HALF * HALF) as f64
}

fn main() -> anyhow::Result<()> {
    let mut ov = Overlay::new()?;
    let (w, h) = ov.size();
    let mut pm = tiny_skia::Pixmap::new(w, h).unwrap();
    let mut paint = tiny_skia::Paint::default();
    paint.set_color_rgba8(255, 0, 0, 255);
    pm.fill_rect(tiny_skia::Rect::from_xywh(w as f32 / 2.0 - 100.0, h as f32 / 2.0 - 100.0, 200.0, 200.0).unwrap(),
                 &paint, tiny_skia::Transform::identity(), None);

    ov.present(&pm);
    std::thread::sleep(Duration::from_millis(300));
    let excluded = red_fraction(&grab(&ov)?);

    ov.set_capture_excluded(false)?;
    ov.present(&pm);
    std::thread::sleep(Duration::from_millis(300));
    let included = red_fraction(&grab(&ov)?);
    ov.set_capture_excluded(true)?;

    println!("red fraction: excluded={excluded:.3} included(control)={included:.3}");
    anyhow::ensure!(included > 0.9, "positive control failed: overlay not on screen or not captured");
    anyhow::ensure!(excluded < 0.1, "overlay leaked into capture");
    println!("PASS");
    Ok(())
}
