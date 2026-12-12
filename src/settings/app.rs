//! The settings window's `eframe::App`.

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use eframe::egui::{self, Event, Key, Modifiers};

use super::keys::{button_name, key_name};
use crate::{
    catalog::Legend,
    config::{Config, SharedConfig},
    ipc,
    mapkeys::toggle_key,
    selection::Selection,
};

const REFRESH_EVERY: Duration = Duration::from_millis(500);

pub struct SettingsApp {
    pub shared: SharedConfig,
    pub legend: Legend,
    pub sel: Selection,
    pub recording: bool,
    pub status: String,
    pub base: PathBuf,
    pub last_check: Instant,
}

impl SettingsApp {
    pub fn new(shared: SharedConfig, legend: Legend, sel: Selection, base: PathBuf) -> Self {
        SettingsApp {
            shared,
            legend,
            sel,
            recording: false,
            status: String::new(),
            base,
            last_check: Instant::now(),
        }
    }

    /// Picks up changes made to config.toml by someone else (the overlay's hotkeys, the tray).
    fn refresh(&mut self) {
        if self.shared.refresh() {
            self.sel = Selection::new(&self.shared.cfg.show, &self.legend);
        }
    }

    /// The only way edits are applied: reload, change, write back.
    pub fn edit(&mut self, f: impl FnOnce(&mut Config, &mut Selection)) {
        self.refresh();
        f(&mut self.shared.cfg, &mut self.sel);
        self.shared.cfg.show = self.sel.to_show();
        if let Err(e) = self.shared.save() {
            self.status = format!("Cannot save: {e:#}");
        }
    }

    fn record_events(&mut self, ctx: &egui::Context) {
        let events = ctx.input(|i| i.events.clone());
        for ev in events {
            let name = match ev {
                Event::Key {
                    key: Key::Escape,
                    pressed: true,
                    ..
                } => {
                    self.recording = false;
                    break;
                }
                Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    ..
                } => key_name(key),
                Event::PointerButton {
                    button,
                    pressed: true,
                    ..
                } => button_name(button),
                _ => None,
            };
            if let Some(n) = name {
                self.edit(|c, _| c.map_keys = toggle_key(&c.map_keys, n, true));
                self.recording = false;
                break;
            }
        }
        // Keep egui's focus navigation from swallowing Tab while recording.
        ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab));
    }

    fn top_panel(&mut self, ui: &mut egui::Ui) {
        let mut overlay = self.sel.overlay();
        if ui.checkbox(&mut overlay, "Show overlay").changed() {
            self.edit(|_, s| s.set_overlay(overlay));
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Map key:");
            let keys = self.shared.cfg.map_keys.clone();
            if keys.is_empty() {
                ui.label("(none — map detection only by screen)");
            }
            for name in keys {
                if ui.small_button(format!("{name} ✕")).clicked() {
                    self.edit(|c, _| c.map_keys = toggle_key(&c.map_keys, &name, false));
                }
            }
            if self.recording {
                ui.colored_label(
                    egui::Color32::YELLOW,
                    "Press a key or mouse button… (Esc cancels)",
                );
                if ui.small_button("Cancel").clicked() {
                    self.recording = false;
                }
            } else if ui.small_button("+ Add…").clicked() {
                self.recording = true;
            }
        });
        ui.horizontal(|ui| {
            if ui.button("Update map data").clicked() {
                self.status = match ipc::signal(ipc::UPDATE_EVENT) {
                    Ok(true) => "Update requested — progress is in the tray tooltip".to_string(),
                    Ok(false) => "Overlay is not running".to_string(),
                    Err(e) => format!("Cannot reach the overlay: {e:#}"),
                };
            }
            if ui.button("Open data folder").clicked() {
                let dir = self.base.join("data");
                if let Err(e) = std::process::Command::new("explorer").arg(&dir).spawn() {
                    self.status = format!("Cannot open {}: {e}", dir.display());
                }
            }
        });
        if !self.status.is_empty() {
            ui.weak(&self.status);
        }
    }
}

impl eframe::App for SettingsApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.request_repaint_after(REFRESH_EVERY);
        if self.last_check.elapsed() >= REFRESH_EVERY {
            self.last_check = Instant::now();
            self.refresh();
        }
        if self.recording {
            self.record_events(ctx);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::Panel::top("top").show(ui, |ui| self.top_panel(ui));
        egui::CentralPanel::default().show(ui, |ui| {
            ui.label("Markers");
        });
    }
}
