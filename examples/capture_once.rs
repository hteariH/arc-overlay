//! cargo run --release --example capture_once -- shot.png
fn main() -> anyhow::Result<()> {
    let out = std::env::args().nth(1).unwrap_or("shot.png".into());
    let cap = arc_overlay::capture::Capturer::start_primary()?;
    let t0 = std::time::Instant::now();
    for _ in 0..20 {
        if let Some(img) = cap.grab(std::time::Duration::from_millis(500)) {
            let elapsed = t0.elapsed();
            img.save(&out)?;
            println!(
                "saved {}x{} (first grab in {:?})",
                img.width(),
                img.height(),
                elapsed
            );
            return Ok(());
        }
    }
    anyhow::bail!("no frame (move the mouse to make the screen change)")
}
