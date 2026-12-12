//! The settings window: `arc-overlay.exe --settings`, a separate process that talks to the
//! overlay only through `config.toml` and a named event.

pub mod app;
pub mod filter;
pub mod keys;

use std::path::Path;

use anyhow::anyhow;

use crate::{catalog, config::SharedConfig, ipc, maps, selection::Selection};

pub fn run(base: &Path) -> anyhow::Result<()> {
    // Held until `run_native` returns.
    let _lock = match ipc::InstanceLock::acquire(ipc::SETTINGS_MUTEX)? {
        Some(l) => l,
        None => {
            let focused = ipc::focus_window(ipc::SETTINGS_TITLE);
            log::info!("settings window already open (focused: {focused}); exiting");
            return Ok(());
        }
    };
    let shared = SharedConfig::load(&base.join("config.toml"))?;
    let markers = maps::load_all_markers(&base.join("data"));
    let legend = catalog::Legend::build(
        &catalog::Catalog::embedded(),
        markers.iter().flat_map(|(_, ms)| ms.iter()),
    );
    let sel = Selection::new(&shared.cfg.show, &legend);
    let app = app::SettingsApp::new(shared, legend, sel, base.to_path_buf());
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(ipc::SETTINGS_TITLE)
            .with_inner_size([560.0, 760.0])
            .with_min_inner_size([420.0, 400.0]),
        ..Default::default()
    };
    eframe::run_native(
        ipc::SETTINGS_TITLE,
        options,
        Box::new(|cc| {
            cc.egui_ctx.set_visuals(eframe::egui::Visuals::dark());
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow!("settings window: {e}"))
}
