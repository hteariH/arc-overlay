//! The settings window's `eframe::App`.

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use eframe::egui::{self, Event, Key};

use super::keys::{button_name, key_name};
use crate::{
    catalog::Legend,
    config::{Config, SharedConfig},
    ipc,
    mapkeys::toggle_key,
    selection::Selection,
};

const REFRESH_EVERY: Duration = Duration::from_millis(500);

/// What the first relevant input event of a frame means while recording a map key.
#[derive(Debug, PartialEq, Eq)]
pub enum Recorded {
    Cancel,
    Key(&'static str),
}

/// First event that cancels (Esc) or names a supported key / extra mouse button.
pub fn record_action(events: &[Event]) -> Option<Recorded> {
    events.iter().find_map(|ev| match ev {
        Event::Key {
            key: Key::Escape,
            pressed: true,
            ..
        } => Some(Recorded::Cancel),
        Event::Key {
            key,
            pressed: true,
            repeat: false,
            ..
        } => key_name(*key).map(Recorded::Key),
        Event::PointerButton {
            button,
            pressed: true,
            ..
        } => button_name(*button).map(Recorded::Key),
        _ => None,
    })
}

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
        if ctx.input(|i| !i.focused) {
            self.recording = false;
            return;
        }
        let action = ctx.input(|i| record_action(&i.events));
        // Recording owns the keyboard and the side buttons: widgets must not also see these
        // events (Space would press a focused button, Tab would move focus). Ordinary clicks
        // stay, so the Cancel button keeps working.
        ctx.input_mut(|i| {
            i.events.retain(|e| match e {
                Event::Key { .. } | Event::Text(_) => false,
                Event::PointerButton { button, .. } => button_name(*button).is_none(),
                _ => true,
            })
        });
        match action {
            Some(Recorded::Cancel) => self.recording = false,
            Some(Recorded::Key(n)) => {
                self.edit(|c, _| c.map_keys = toggle_key(&c.map_keys, n, true));
                self.recording = false;
            }
            None => {}
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Modifiers, PointerButton};

    fn key(key: Key, pressed: bool, repeat: bool) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat,
            modifiers: Modifiers::NONE,
        }
    }

    fn button(button: PointerButton, pressed: bool) -> Event {
        Event::PointerButton {
            pos: egui::Pos2::ZERO,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn escape_cancels() {
        assert_eq!(
            record_action(&[key(Key::Escape, true, false)]),
            Some(Recorded::Cancel)
        );
    }

    #[test]
    fn repeat_and_release_ignored() {
        assert_eq!(record_action(&[key(Key::A, true, true)]), None);
        assert_eq!(record_action(&[key(Key::A, false, false)]), None);
        assert_eq!(record_action(&[button(PointerButton::Extra1, false)]), None);
    }

    #[test]
    fn key_press_is_named() {
        assert_eq!(
            record_action(&[key(Key::A, true, false)]),
            Some(Recorded::Key("A"))
        );
    }

    #[test]
    fn mouse_buttons() {
        assert_eq!(
            record_action(&[button(PointerButton::Extra1, true)]),
            Some(Recorded::Key("Mouse4"))
        );
        assert_eq!(record_action(&[button(PointerButton::Primary, true)]), None);
    }

    #[test]
    fn first_valid_event_wins() {
        let events = [
            key(Key::ArrowUp, true, false),
            button(PointerButton::Primary, true),
            key(Key::B, true, false),
            key(Key::Escape, true, false),
        ];
        assert_eq!(record_action(&events), Some(Recorded::Key("B")));
    }
}
