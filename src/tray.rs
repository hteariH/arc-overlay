//! System tray icon with a MetaForge-style filter menu.
//!
//! The tray's hidden window lives on the thread that creates it, so `Tray::new` must run on the
//! thread that calls `Overlay::pump` (which dispatches messages for every window of the thread).
use crate::{
    catalog::{EntryId, Legend},
    config::Hotkeys,
    hotkeys::Action,
    mapkeys,
    selection::Selection,
};
use std::sync::atomic::{AtomicBool, Ordering};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Transform};
use tray_icon::{
    Icon, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu},
};

#[derive(Debug, Clone, PartialEq)]
pub enum TrayAction {
    ToggleOverlay,
    ToggleDebug,
    ToggleCategory(String),
    SetEntry(EntryId, bool),
    SetAll(String, bool),
    /// Canonical map-key name (see `mapkeys::PRESETS`) switched on or off.
    SetMapKey(String, bool),
    UpdateData,
    OpenDataFolder,
    OpenSettings,
    Exit,
}

impl From<Action> for TrayAction {
    fn from(a: Action) -> TrayAction {
        match a {
            Action::ToggleOverlay => TrayAction::ToggleOverlay,
            Action::ToggleDebug => TrayAction::ToggleDebug,
            Action::ToggleCategory(c) => TrayAction::ToggleCategory(c),
        }
    }
}

/// Menu item id for an action. `SetEntry`'s on/off state is not part of the id.
pub fn menu_id(a: &TrayAction) -> String {
    match a {
        TrayAction::ToggleOverlay => "overlay".into(),
        TrayAction::ToggleDebug => "debug".into(),
        TrayAction::ToggleCategory(c) => format!("cat:{c}"),
        TrayAction::SetEntry(id, _) => format!("entry:{id}"),
        TrayAction::SetAll(c, true) => format!("all:{c}"),
        TrayAction::SetAll(c, false) => format!("none:{c}"),
        TrayAction::SetMapKey(k, _) => format!("mapkey:{k}"),
        TrayAction::UpdateData => "update-data".into(),
        TrayAction::OpenDataFolder => "open-data".into(),
        TrayAction::OpenSettings => "settings".into(),
        TrayAction::Exit => "exit".into(),
    }
}

/// Inverse of `menu_id`; `checked` is the clicked item's new check state (used by `entry:`).
pub fn parse_menu_id(id: &str, checked: bool) -> Option<TrayAction> {
    Some(match id {
        "overlay" => TrayAction::ToggleOverlay,
        "debug" => TrayAction::ToggleDebug,
        "update-data" => TrayAction::UpdateData,
        "open-data" => TrayAction::OpenDataFolder,
        "settings" => TrayAction::OpenSettings,
        "exit" => TrayAction::Exit,
        _ => {
            let (kind, rest) = id.split_once(':')?;
            match kind {
                "cat" => TrayAction::ToggleCategory(rest.to_string()),
                "all" => TrayAction::SetAll(rest.to_string(), true),
                "none" => TrayAction::SetAll(rest.to_string(), false),
                "mapkey" => TrayAction::SetMapKey(rest.to_string(), checked),
                "entry" => TrayAction::SetEntry(rest.parse().ok()?, checked),
                _ => return None,
            }
        }
    })
}

/// 32x32 straight-alpha RGBA: an orange pin with a white dot.
pub fn tray_icon_rgba() -> (Vec<u8>, u32, u32) {
    const N: u32 = 32;
    let mut pm = Pixmap::new(N, N).expect("32x32 pixmap");
    let mut orange = Paint::default();
    orange.set_color_rgba8(0xf7, 0x4b, 0x25, 0xff);
    orange.anti_alias = true;
    let (cx, cy, r) = (16.0f32, 13.0f32, 10.0f32);
    let mut pb = PathBuilder::new();
    pb.push_circle(cx, cy, r);
    if let Some(p) = pb.finish() {
        pm.fill_path(&p, &orange, FillRule::Winding, Transform::identity(), None);
    }
    // Tip: tangent-ish triangle from the circle's lower sides down to the point.
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 8.5, cy + 5.5);
    pb.line_to(cx, 30.5);
    pb.line_to(cx + 8.5, cy + 5.5);
    pb.close();
    if let Some(p) = pb.finish() {
        pm.fill_path(&p, &orange, FillRule::Winding, Transform::identity(), None);
    }
    let mut white = Paint::default();
    white.set_color_rgba8(0xff, 0xff, 0xff, 0xff);
    white.anti_alias = true;
    let mut pb = PathBuilder::new();
    pb.push_circle(cx, cy, 3.8);
    if let Some(p) = pb.finish() {
        pm.fill_path(&p, &white, FillRule::Winding, Transform::identity(), None);
    }
    let mut out = Vec::with_capacity((N * N * 4) as usize);
    for px in pm.pixels() {
        let c = px.demultiply();
        out.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    (out, N, N)
}

/// "ctrl+F5" -> "Ctrl+F5".
fn hotkey_label(s: &str) -> String {
    s.split('+')
        .map(|p| {
            let mut cs = p.trim().chars();
            match cs.next() {
                Some(c) => c.to_uppercase().collect::<String>() + cs.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// `text` plus `\t<hotkey>` when a hotkey is configured.
fn label(text: &str, hotkey: Option<&String>) -> String {
    match hotkey.filter(|h| !h.is_empty()) {
        Some(h) => format!("{text}\t{}", hotkey_label(h)),
        None => text.to_string(),
    }
}

/// Set by the tray icon's double click; consumed by `Tray::poll`.
static SETTINGS_REQUESTED: AtomicBool = AtomicBool::new(false);

pub struct Tray {
    icon: TrayIcon,
    checks: Vec<(String, CheckMenuItem)>,
    update_item: MenuItem,
}

const UPDATE_LABEL: &str = "Update map data";
const UPDATING_LABEL: &str = "Updating map data\u{2026}";

impl Tray {
    pub fn new(
        legend: &Legend,
        sel: &Selection,
        debug: bool,
        hotkeys: &Hotkeys,
        map_keys: &[String],
    ) -> anyhow::Result<Tray> {
        let mut checks: Vec<(String, CheckMenuItem)> = Vec::new();
        let mut check = |id: String, text: String, on: bool| -> CheckMenuItem {
            let item = CheckMenuItem::with_id(MenuId::new(&id), text, true, on, None);
            checks.push((id, item.clone()));
            item
        };
        let menu = Menu::new();
        menu.append(&MenuItem::with_id(
            MenuId::new(menu_id(&TrayAction::OpenSettings)),
            "Settings\u{2026}",
            true,
            None,
        ))?;
        menu.append(&PredefinedMenuItem::separator())?;
        let overlay = check(
            menu_id(&TrayAction::ToggleOverlay),
            label("Overlay", Some(&hotkeys.toggle_overlay)),
            sel.overlay(),
        );
        menu.append(&overlay)?;
        menu.append(&PredefinedMenuItem::separator())?;
        for cat in &legend.categories {
            let sub = Submenu::new(&cat.name, true);
            let master = check(
                menu_id(&TrayAction::ToggleCategory(cat.key.clone())),
                label(
                    &format!("Show {}", cat.name),
                    hotkeys.categories.get(&cat.key),
                ),
                sel.category_on(&cat.key),
            );
            sub.append(&master)?;
            for (on, text) in [(true, "All"), (false, "None")] {
                let id = menu_id(&TrayAction::SetAll(cat.key.clone(), on));
                sub.append(&MenuItem::with_id(MenuId::new(id), text, true, None))?;
            }
            sub.append(&PredefinedMenuItem::separator())?;
            for e in legend.entries_of(&cat.key) {
                let item = check(
                    menu_id(&TrayAction::SetEntry(e, false)),
                    legend.entries[e].name.clone(),
                    sel.entry_on(e),
                );
                sub.append(&item)?;
            }
            menu.append(&sub)?;
        }
        menu.append(&PredefinedMenuItem::separator())?;
        let keys = Submenu::new("Map key", true);
        for (canonical, text) in mapkeys::PRESETS {
            let item = check(
                menu_id(&TrayAction::SetMapKey(canonical.into(), false)),
                text.to_string(),
                mapkeys::has_key(map_keys, canonical),
            );
            keys.append(&item)?;
        }
        menu.append(&keys)?;
        let dbg = check(
            menu_id(&TrayAction::ToggleDebug),
            label("Debug info", Some(&hotkeys.debug)),
            debug,
        );
        menu.append(&dbg)?;
        let update_item = MenuItem::with_id(
            MenuId::new(menu_id(&TrayAction::UpdateData)),
            UPDATE_LABEL,
            true,
            None,
        );
        menu.append(&update_item)?;
        menu.append(&MenuItem::with_id(
            MenuId::new(menu_id(&TrayAction::OpenDataFolder)),
            "Open data folder",
            true,
            None,
        ))?;
        menu.append(&MenuItem::with_id(
            MenuId::new(menu_id(&TrayAction::Exit)),
            "Exit",
            true,
            None,
        ))?;

        // Only a double click matters; every other icon event is dropped instead of letting the
        // global channel grow.
        TrayIconEvent::set_event_handler(Some(|ev| {
            if matches!(ev, TrayIconEvent::DoubleClick { .. }) {
                SETTINGS_REQUESTED.store(true, Ordering::Relaxed);
            }
        }));

        let (rgba, w, h) = tray_icon_rgba();
        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("arc-overlay")
            .with_icon(Icon::from_rgba(rgba, w, h)?)
            .build()?;
        Ok(Tray {
            icon,
            checks,
            update_item,
        })
    }

    /// Pending menu clicks as actions.
    pub fn poll(&self) -> Vec<TrayAction> {
        let mut out = Vec::new();
        if SETTINGS_REQUESTED.swap(false, Ordering::Relaxed) {
            out.push(TrayAction::OpenSettings);
        }
        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            let id = ev.id.as_ref();
            let checked = self
                .checks
                .iter()
                .find(|(i, _)| i == id)
                .is_some_and(|(_, c)| c.is_checked());
            if let Some(a) = parse_menu_id(id, checked) {
                out.push(a);
            }
        }
        out
    }

    /// Set every check mark from the current state.
    pub fn sync(&self, sel: &Selection, debug: bool, map_keys: &[String]) {
        for (id, item) in &self.checks {
            let on = match parse_menu_id(id, false) {
                Some(TrayAction::ToggleOverlay) => sel.overlay(),
                Some(TrayAction::ToggleDebug) => debug,
                Some(TrayAction::ToggleCategory(c)) => sel.category_on(&c),
                Some(TrayAction::SetEntry(e, _)) => sel.entry_on(e),
                Some(TrayAction::SetMapKey(k, _)) => mapkeys::has_key(map_keys, &k),
                _ => continue,
            };
            if item.is_checked() != on {
                item.set_checked(on);
            }
        }
    }

    /// Disables the "Update map data" item (and relabels it) while a download runs.
    pub fn set_updating(&self, updating: bool) {
        self.update_item.set_enabled(!updating);
        self.update_item.set_text(if updating {
            UPDATING_LABEL
        } else {
            UPDATE_LABEL
        });
    }

    pub fn set_tooltip(&self, text: &str) {
        if let Err(e) = self.icon.set_tooltip(Some(text)) {
            log::warn!("tray tooltip: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn menu_ids_round_trip() {
        for a in [
            TrayAction::ToggleOverlay,
            TrayAction::ToggleDebug,
            TrayAction::ToggleCategory("arc".into()),
            TrayAction::SetAll("containers".into(), true),
            TrayAction::SetAll("containers".into(), false),
            TrayAction::SetMapKey("Mouse4".into(), false),
            TrayAction::UpdateData,
            TrayAction::OpenDataFolder,
            TrayAction::OpenSettings,
            TrayAction::Exit,
        ] {
            assert_eq!(parse_menu_id(&menu_id(&a), false), Some(a));
        }
        assert_eq!(
            parse_menu_id("entry:17", true),
            Some(TrayAction::SetEntry(17, true))
        );
        assert_eq!(
            parse_menu_id(&menu_id(&TrayAction::SetEntry(17, false)), false),
            Some(TrayAction::SetEntry(17, false))
        );
        assert_eq!(
            parse_menu_id("mapkey:Mouse5", true),
            Some(TrayAction::SetMapKey("Mouse5".into(), true))
        );
        assert_eq!(
            menu_id(&TrayAction::SetMapKey("M".into(), true)),
            "mapkey:M"
        );
        assert_eq!(
            parse_menu_id("settings", false),
            Some(TrayAction::OpenSettings)
        );
        assert_eq!(parse_menu_id("entry:x", true), None);
        assert_eq!(parse_menu_id("bogus", true), None);
    }
    #[test]
    fn tray_icon_is_32px_with_opaque_pin() {
        let (rgba, w, h) = tray_icon_rgba();
        assert_eq!((w, h, rgba.len()), (32, 32, 32 * 32 * 4));
        assert!(rgba[(10 * 32 + 16) * 4 + 3] > 200, "pin body opaque");
        assert_eq!(rgba[3], 0, "corner transparent");
    }
    #[test]
    fn hotkey_labels_are_capitalised() {
        assert_eq!(hotkey_label("ctrl+F5"), "Ctrl+F5");
        assert_eq!(
            label("Overlay", Some(&"ctrl+F5".to_string())),
            "Overlay\tCtrl+F5"
        );
        assert_eq!(label("Overlay", Some(&String::new())), "Overlay");
        assert_eq!(label("Overlay", None), "Overlay");
    }
}
