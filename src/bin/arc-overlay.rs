#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    // During development (cargo run) use the repo root so data/ and config.toml are found.
    let base = if exe_dir.join("data").exists() {
        exe_dir
    } else {
        std::env::current_dir().unwrap_or(exe_dir)
    };
    let log = std::fs::File::create(base.join("arc-overlay.log")).ok();
    if let Some(f) = log {
        let _ = simplelog::WriteLogger::init(log::LevelFilter::Info, Default::default(), f);
    }
    if let Err(e) = arc_overlay::app::run(&base) {
        log::error!("fatal: {e:#}");
        std::process::exit(1);
    }
}
