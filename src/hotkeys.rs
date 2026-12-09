use crate::config::Config;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    ToggleOverlay,
    ToggleDebug,
    ToggleGroup(usize),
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
    for (i, g) in cfg.groups.iter().enumerate() {
        if !g.hotkey.is_empty() {
            table.push((parse(&g.hotkey)?, Action::ToggleGroup(i)));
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
                out.push(*a);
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
        let groups_with_keys = cfg.groups.iter().filter(|g| !g.hotkey.is_empty()).count();
        assert_eq!(
            table
                .iter()
                .filter(|(_, a)| matches!(a, Action::ToggleGroup(_)))
                .count(),
            groups_with_keys
        );
        // Verify specific bindings match Config::default() (Locked=0 -> ctrl+F7, Loot=1 -> ctrl+F6, Events=6 -> skipped)
        let locked_hk = HotKey::new(Some(Modifiers::CONTROL), Code::F7);
        let loot_hk = HotKey::new(Some(Modifiers::CONTROL), Code::F6);
        assert!(
            table
                .iter()
                .any(|(hk, a)| *hk == locked_hk && *a == Action::ToggleGroup(0))
        );
        assert!(
            table
                .iter()
                .any(|(hk, a)| *hk == loot_hk && *a == Action::ToggleGroup(1))
        );
        assert!(!table.iter().any(|(_, a)| *a == Action::ToggleGroup(6)));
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
