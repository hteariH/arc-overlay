use crate::config::Config;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use std::str::FromStr;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    ToggleOverlay,
    ToggleDebug,
    ToggleCategory(String),
}

pub fn build_table(cfg: &Config) -> anyhow::Result<Vec<(HotKey, Action)>> {
    let parse = |s: &str| HotKey::from_str(s).map_err(|e| anyhow::anyhow!("hotkey {s:?}: {e}"));
    let mut table = Vec::new();
    if !cfg.hotkeys.toggle_overlay.is_empty() {
        table.push((parse(&cfg.hotkeys.toggle_overlay)?, Action::ToggleOverlay));
    }
    if !cfg.hotkeys.debug.is_empty() {
        table.push((parse(&cfg.hotkeys.debug)?, Action::ToggleDebug));
    }
    for cat in crate::catalog::MENU_ORDER {
        if let Some(k) = cfg.hotkeys.categories.get(cat).filter(|k| !k.is_empty()) {
            table.push((parse(k)?, Action::ToggleCategory(cat.to_string())));
        }
    }
    Ok(table)
}

pub struct Hotkeys {
    _mgr: GlobalHotKeyManager,
    table: Vec<(u32, Action)>,
}

impl Hotkeys {
    /// Must be called on the thread that pumps window messages (the overlay thread).
    pub fn register(cfg: &Config) -> anyhow::Result<Hotkeys> {
        let mgr = GlobalHotKeyManager::new()?;
        let mut table = Vec::new();
        for (hk, a) in build_table(cfg)? {
            match mgr.register(hk) {
                Ok(()) => table.push((hk.id(), a)),
                Err(e) => log::warn!("cannot register {hk:?}: {e} (taken by another app?)"),
            }
        }
        Ok(Hotkeys { _mgr: mgr, table })
    }

    pub fn poll(&self) -> Vec<Action> {
        let mut out = Vec::new();
        while let Ok(ev) = GlobalHotKeyEvent::receiver().try_recv() {
            if ev.state != HotKeyState::Pressed {
                continue;
            }
            if let Some((_, a)) = self.table.iter().find(|(id, _)| *id == ev.id) {
                out.push(a.clone());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use global_hotkey::hotkey::{Code, Modifiers};

    #[test]
    fn default_config_hotkeys_parse_and_map() {
        let cfg = crate::config::Config::default();
        let table = build_table(&cfg).unwrap();
        assert!(table.iter().any(|(_, a)| *a == Action::ToggleOverlay));
        assert!(table.iter().any(|(_, a)| *a == Action::ToggleDebug));
        for (cat, code) in [
            ("containers", Code::F6),
            ("locations", Code::F7),
            ("quests", Code::F8),
            ("arc", Code::F9),
            ("nature", Code::F10),
            ("events", Code::F11),
        ] {
            let hk = HotKey::new(Some(Modifiers::CONTROL), code);
            assert!(
                table
                    .iter()
                    .any(|(h, a)| *h == hk && *a == Action::ToggleCategory(cat.to_string())),
                "{cat}"
            );
        }
        assert_eq!(
            table
                .iter()
                .filter(|(_, a)| matches!(a, Action::ToggleCategory(_)))
                .count(),
            6
        );
    }

    #[test]
    fn empty_category_hotkey_is_skipped() {
        let mut cfg = crate::config::Config::default();
        cfg.hotkeys
            .categories
            .insert("events".into(), String::new());
        let table = build_table(&cfg).unwrap();
        assert!(
            !table
                .iter()
                .any(|(_, a)| *a == Action::ToggleCategory("events".into()))
        );
    }

    #[test]
    fn invalid_hotkey_returns_error() {
        let mut cfg = crate::config::Config::default();
        cfg.hotkeys.debug = "not-a-valid-key".into();
        let err = build_table(&cfg).unwrap_err();
        assert!(err.to_string().contains("not-a-valid-key"));
    }

    #[test]
    fn empty_global_hotkeys_are_skipped() {
        let mut cfg = crate::config::Config::default();
        cfg.hotkeys.toggle_overlay.clear();
        cfg.hotkeys.debug.clear();
        let table = build_table(&cfg).unwrap();
        assert!(
            !table
                .iter()
                .any(|(_, a)| matches!(a, Action::ToggleOverlay | Action::ToggleDebug))
        );
    }
}
