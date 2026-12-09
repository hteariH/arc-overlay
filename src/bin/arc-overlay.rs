#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::Path;

/// Release builds have no console, so fatal errors are also shown in a message box.
fn show_error(text: &str) {
    use windows::{
        Win32::UI::WindowsAndMessaging::{
            MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MessageBoxW,
        },
        core::{HSTRING, w},
    };
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            w!("arc-overlay"),
            MB_OK | MB_ICONERROR | MB_TOPMOST | MB_SETFOREGROUND,
        );
    }
}

fn fatal(msg: &str, log_path: &Path, log_ok: bool) -> ! {
    log::error!("fatal: {msg}");
    let log_line = if log_ok {
        format!("Log: {}", log_path.display())
    } else {
        format!("(could not create the log file {})", log_path.display())
    };
    show_error(&format!("arc-overlay stopped:\n\n{msg}\n\n{log_line}"));
    std::process::exit(1);
}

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
    let log_path = base.join("arc-overlay.log");
    let log_ok = match std::fs::File::create(&log_path) {
        Ok(f) => {
            simplelog::WriteLogger::init(log::LevelFilter::Info, Default::default(), f).is_ok()
        }
        Err(_) => false,
    };
    // Log panics from any thread (with location) before the default hook runs.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "<non-string panic payload>".to_string());
        let thread = std::thread::current()
            .name()
            .unwrap_or("<unnamed>")
            .to_string();
        match info.location() {
            Some(l) => log::error!(
                "panic in thread '{thread}' at {}:{}:{}: {msg}",
                l.file(),
                l.line(),
                l.column()
            ),
            None => log::error!("panic in thread '{thread}': {msg}"),
        }
        log::logger().flush();
        default_hook(info);
    }));
    log::info!(
        "arc-overlay {} starting in {}",
        env!("CARGO_PKG_VERSION"),
        base.display()
    );
    match std::panic::catch_unwind(|| arc_overlay::app::run(&base)) {
        Ok(Ok(())) => {}
        Ok(Err(e)) => fatal(&format!("{e:#}"), &log_path, log_ok),
        Err(_) => fatal(
            "internal error (panic); details are in the log",
            &log_path,
            log_ok,
        ),
    }
}
