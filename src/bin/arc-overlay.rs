#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};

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

/// The exe's directory, unless it has no `data/` and the current directory does (development
/// via `cargo run`).
fn pick_base(exe_dir: &Path, cwd: Option<&Path>, exists: impl Fn(&Path) -> bool) -> PathBuf {
    match cwd {
        Some(cwd) if !exists(&exe_dir.join("data")) && exists(&cwd.join("data")) => {
            cwd.to_path_buf()
        }
        _ => exe_dir.to_path_buf(),
    }
}

fn main() {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    // During development (cargo run) use the repo root so data/ and config.toml are found.
    let base = pick_base(&exe_dir, std::env::current_dir().ok().as_deref(), |p| {
        p.exists()
    });
    let settings = std::env::args().any(|a| a == "--settings");
    // The settings window is a separate process with its own log.
    let stem = if settings {
        "arc-overlay-settings"
    } else {
        "arc-overlay"
    };
    let log_path = base.join(format!("{stem}.log"));
    let log_file = if settings {
        // Appended so a duplicate launch (it exits right after focusing the first window)
        // does not displace the running instance's log; only an oversized log is rotated.
        if std::fs::metadata(&log_path).is_ok_and(|m| m.len() > 1024 * 1024) {
            let _ = std::fs::rename(&log_path, base.join(format!("{stem}.log.prev")));
        }
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
    } else {
        // Keep the previous run's log (also the one from before a relaunch).
        let _ = std::fs::rename(&log_path, base.join(format!("{stem}.log.prev")));
        std::fs::File::create(&log_path)
    };
    let log_ok = match log_file {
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
        "arc-overlay {}{} starting in {}",
        if settings { "settings " } else { "" },
        env!("CARGO_PKG_VERSION"),
        base.display()
    );
    let result = std::panic::catch_unwind(|| {
        if settings {
            arc_overlay::settings::run(&base)
        } else {
            arc_overlay::app::run(&base)
        }
    });
    match result {
        Ok(Ok(())) => {}
        Ok(Err(e)) => fatal(&format!("{e:#}"), &log_path, log_ok),
        Err(_) => fatal(
            "internal error (panic); details are in the log",
            &log_path,
            log_ok,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_dir_selection() {
        let exe = Path::new("/app");
        let cwd = Path::new("/repo");
        let has =
            |set: &'static [&'static str]| move |p: &Path| set.iter().any(|s| p == Path::new(s));
        // exe has data: exe dir, whatever the cwd has
        assert_eq!(
            pick_base(exe, Some(cwd), has(&["/app/data", "/repo/data"])),
            exe
        );
        // exe lacks data, cwd has it: development, use cwd
        assert_eq!(pick_base(exe, Some(cwd), has(&["/repo/data"])), cwd);
        // neither: exe dir (first run downloads there)
        assert_eq!(pick_base(exe, Some(cwd), has(&[])), exe);
        assert_eq!(pick_base(exe, None, has(&[])), exe);
    }
}
