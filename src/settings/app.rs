//! The settings window's `eframe::App`.

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use eframe::egui::{self, Event, Key, TextureHandle, collapsing_header::CollapsingState};

use super::{
    filter::matches,
    keys::{button_name, key_name},
};
use crate::{
    catalog::{EntryId, Legend, MENU_ORDER},
    config::{Config, SharedConfig},
    ipc,
    mapkeys::toggle_key,
    selection::Selection,
    sprites::{build_sprite, load_icon},
};

const REFRESH_EVERY: Duration = Duration::from_millis(500);
/// Marker sprites are rendered at the overlay's size and drawn smaller.
const SPRITE_SIZE: f32 = 40.0;
const ICON_SIDE: f32 = 20.0;
const COLUMN_WIDTH: f32 = 260.0;

/// A change requested by the marker list, applied after drawing.
enum Change {
    SetCategory(String, bool),
    SetEntries(Vec<EntryId>, bool),
    Entry(EntryId, bool),
}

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
    pub query: String,
    /// One texture per legend entry, built on the first frame.
    icons: Option<Vec<TextureHandle>>,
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
            query: String::new(),
            icons: None,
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
        let before = self.shared.cfg.clone();
        f(&mut self.shared.cfg, &mut self.sel);
        self.shared.cfg.show = self.sel.to_show();
        match self.shared.save() {
            Ok(()) => self.status.clear(),
            Err(e) => {
                // Do not keep showing state that is not on disk.
                self.shared.cfg = before;
                self.sel = Selection::new(&self.shared.cfg.show, &self.legend);
                self.status = format!("Cannot save: {e:#}");
            }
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

    fn load_icons(&mut self, ctx: &egui::Context) {
        if self.icons.is_some() {
            return;
        }
        let dir = self.base.join("data").join("icons");
        let mut missing = 0;
        let textures: Vec<TextureHandle> = self
            .legend
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let icon = load_icon(&dir, e);
                if icon.is_none() {
                    missing += 1;
                }
                let sprite = build_sprite(&e.style, icon.as_ref(), &e.category, SPRITE_SIZE);
                let size = [sprite.pix.width() as usize, sprite.pix.height() as usize];
                let image = egui::ColorImage::from_rgba_premultiplied(size, sprite.pix.data());
                ctx.load_texture(format!("marker-{i}"), image, egui::TextureOptions::LINEAR)
            })
            .collect();
        log::info!(
            "settings: {} icons loaded, {missing} missing",
            textures.len() - missing
        );
        self.icons = Some(textures);
    }

    fn marker_panel(&mut self, ui: &mut egui::Ui) {
        ui.add(
            egui::TextEdit::singleline(&mut self.query)
                .hint_text("Search markers")
                .desired_width(f32::INFINITY),
        );
        ui.add_space(4.0);
        if self.legend.entries.is_empty() {
            ui.label("No map data yet \u{2014} press Update map data");
            return;
        }
        let mut changes = Vec::new();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let mut shown = false;
                for cat in MENU_ORDER {
                    let ids: Vec<EntryId> = self
                        .legend
                        .entries_of(cat)
                        .into_iter()
                        .filter(|&id| matches(&self.legend.entries[id].name, &self.query))
                        .collect();
                    if !ids.is_empty() {
                        shown = true;
                        self.category_section(ui, cat, &ids, &mut changes);
                    }
                }
                if !shown {
                    ui.weak("No markers match");
                }
            });
        for change in changes {
            match change {
                Change::SetCategory(c, on) => self.edit(|_, s| s.set_category(&c, on)),
                Change::SetEntries(ids, on) => self.edit(|_, s| s.set_entries(&ids, on)),
                Change::Entry(id, on) => self.edit(|_, s| s.set_entry(id, on)),
            }
        }
    }

    fn category_section(
        &self,
        ui: &mut egui::Ui,
        cat: &str,
        ids: &[EntryId],
        changes: &mut Vec<Change>,
    ) {
        let title = self
            .legend
            .categories
            .iter()
            .find(|c| c.key == cat)
            .map_or(cat, |c| c.name.as_str());
        let cat_on = self.sel.category_on(cat);
        let state = CollapsingState::load_with_default_open(
            ui.ctx(),
            ui.make_persistent_id(("category", cat)),
            true,
        );
        state
            .show_header(ui, |ui| {
                let mut on = cat_on;
                if ui.checkbox(&mut on, title).changed() {
                    changes.push(Change::SetCategory(cat.to_string(), on));
                }
                if ui.small_button("All").clicked() {
                    changes.push(Change::SetEntries(ids.to_vec(), true));
                }
                if ui.small_button("None").clicked() {
                    changes.push(Change::SetEntries(ids.to_vec(), false));
                }
            })
            .body(|ui| {
                ui.add_enabled_ui(cat_on, |ui| {
                    let columns = ((ui.available_width() / COLUMN_WIDTH) as usize).max(1);
                    egui::Grid::new(("entries", cat)).show(ui, |ui| {
                        for (n, &id) in ids.iter().enumerate() {
                            ui.horizontal(|ui| {
                                if let Some(tex) = self.icons.as_ref().and_then(|t| t.get(id)) {
                                    ui.add(
                                        egui::Image::new((tex.id(), tex.size_vec2()))
                                            .fit_to_exact_size(egui::vec2(ICON_SIDE, ICON_SIDE)),
                                    );
                                }
                                let mut on = self.sel.entry_on(id);
                                if ui
                                    .checkbox(&mut on, &self.legend.entries[id].name)
                                    .changed()
                                {
                                    changes.push(Change::Entry(id, on));
                                }
                            });
                            if (n + 1) % columns == 0 {
                                ui.end_row();
                            }
                        }
                    });
                });
            });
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
                if ui.small_button(format!("{name} \u{00d7}")).clicked() {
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
                    Ok(true) => "Update requested — progress is in the tray tooltip; reopen Settings afterwards to see new markers"
                        .to_string(),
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
        self.load_icons(&ui.ctx().clone());
        egui::Panel::top("top").show(ui, |ui| self.top_panel(ui));
        egui::CentralPanel::default().show(ui, |ui| self.marker_panel(ui));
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
