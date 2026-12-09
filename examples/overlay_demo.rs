//! cargo run --release --example overlay_demo  — shows a red square for 5 s, click-through
fn main() -> anyhow::Result<()> {
    let mut ov = arc_overlay::overlay::Overlay::new()?;
    let (w, h) = ov.size();
    let mut pm = tiny_skia::Pixmap::new(w, h).unwrap();
    let mut paint = tiny_skia::Paint::default();
    paint.set_color_rgba8(255, 0, 0, 200);
    pm.fill_rect(
        tiny_skia::Rect::from_xywh(w as f32 / 2.0 - 100.0, h as f32 / 2.0 - 100.0, 200.0, 200.0)
            .unwrap(),
        &paint,
        tiny_skia::Transform::identity(),
        None,
    );
    ov.present(&pm);
    let t = std::time::Instant::now();
    while t.elapsed().as_secs() < 5 && ov.pump() {
        std::thread::sleep(std::time::Duration::from_millis(16));
    }
    Ok(())
}
