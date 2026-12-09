//! What is shown: overlay switch, per-category master switch, per-entry check marks.
use crate::{
    catalog::{EntryId, Legend, MENU_ORDER},
    config::Show,
};
use std::collections::BTreeMap;

pub struct Selection {
    overlay: bool,
    categories: BTreeMap<String, bool>,
    /// (category, key, on) per legend entry, indexed by EntryId.
    entries: Vec<(String, String, bool)>,
}

impl Selection {
    pub fn new(show: &Show, legend: &Legend) -> Selection {
        let categories = MENU_ORDER
            .iter()
            .map(|c| {
                (
                    c.to_string(),
                    show.categories.get(*c).copied().unwrap_or(true),
                )
            })
            .collect();
        let entries = legend
            .entries
            .iter()
            .map(|e| {
                let on = match show.subcategories.get(&e.category) {
                    Some(list) => list.iter().any(|k| k == "*" || k.trim() == e.key),
                    None => e.default_on,
                };
                (e.category.clone(), e.key.clone(), on)
            })
            .collect();
        Selection {
            overlay: show.overlay,
            categories,
            entries,
        }
    }

    pub fn overlay(&self) -> bool {
        self.overlay
    }

    pub fn set_overlay(&mut self, on: bool) {
        self.overlay = on;
    }

    pub fn category_on(&self, cat: &str) -> bool {
        self.categories.get(cat).copied().unwrap_or(true)
    }

    pub fn toggle_category(&mut self, cat: &str) {
        let v = !self.category_on(cat);
        self.categories.insert(cat.to_string(), v);
    }

    pub fn entry_on(&self, id: EntryId) -> bool {
        self.entries.get(id).is_some_and(|e| e.2)
    }

    pub fn set_entry(&mut self, id: EntryId, on: bool) {
        if let Some(e) = self.entries.get_mut(id) {
            e.2 = on;
        }
    }

    pub fn set_all(&mut self, category: &str, on: bool) {
        for e in self.entries.iter_mut().filter(|e| e.0 == category) {
            e.2 = on;
        }
    }

    pub fn is_shown(&self, id: EntryId) -> bool {
        self.overlay
            && self
                .entries
                .get(id)
                .is_some_and(|e| e.2 && self.category_on(&e.0))
    }

    /// Serialisable state. A category whose present entries are all on is stored as ["*"] so
    /// subcategories that appear later (new quests) are shown too. A category with no present
    /// entries is stored as an empty list, so entries added to it later start off.
    pub fn to_show(&self) -> Show {
        let mut subcategories = BTreeMap::new();
        for c in MENU_ORDER {
            let of: Vec<&(String, String, bool)> =
                self.entries.iter().filter(|e| e.0 == c).collect();
            let list = if !of.is_empty() && of.iter().all(|e| e.2) {
                vec!["*".to_string()]
            } else {
                of.iter().filter(|e| e.2).map(|e| e.1.clone()).collect()
            };
            subcategories.insert(c.to_string(), list);
        }
        Show {
            overlay: self.overlay,
            categories: self.categories.clone(),
            subcategories,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        catalog::{Catalog, Legend},
        config::{Config, Show},
        markers::Marker,
    };
    fn mk(cat: &str, sub: &str) -> Marker {
        Marker {
            id: "x".into(),
            lat: 0.0,
            lng: 0.0,
            category: cat.into(),
            subcategory: sub.into(),
            behind_locked_door: false,
            instance_name: None,
        }
    }
    fn legend() -> Legend {
        let ms = [
            mk("containers", "weapon_case"),
            mk("containers", "hurricane_cache"),
            mk("quests", "espresso"),
            mk("quests", "back-on-top"),
            mk("arc", "wasp"),
        ];
        Legend::build(&Catalog::embedded(), ms.iter())
    }
    fn id(l: &Legend, c: &str, k: &str) -> usize {
        l.id_of(&mk(c, k)).unwrap()
    }

    #[test]
    fn first_run_uses_metaforge_defaults() {
        let l = legend();
        let s = Selection::new(&Show::default(), &l);
        assert!(s.overlay());
        assert!(s.is_shown(id(&l, "containers", "hurricane_cache")));
        assert!(!s.is_shown(id(&l, "containers", "weapon_case")));
        assert!(s.is_shown(id(&l, "quests", "espresso")));
        assert!(!s.is_shown(id(&l, "arc", "wasp")));
        assert!(MENU_ORDER.iter().all(|c| s.category_on(c)));
    }

    #[test]
    fn toggles_and_master_switches() {
        let l = legend();
        let mut s = Selection::new(&Show::default(), &l);
        let wc = id(&l, "containers", "weapon_case");
        s.set_entry(wc, true);
        assert!(s.is_shown(wc));
        s.toggle_category("containers");
        assert!(
            !s.is_shown(wc) && s.entry_on(wc),
            "master switch hides but keeps the choice"
        );
        s.toggle_category("containers");
        assert!(s.is_shown(wc));
        s.set_all("containers", false);
        assert!(!s.entry_on(wc) && !s.entry_on(id(&l, "containers", "hurricane_cache")));
        s.set_overlay(false);
        assert!(!s.is_shown(id(&l, "quests", "espresso")));
    }

    #[test]
    fn show_round_trips_through_toml_with_star_for_full_categories() {
        let l = legend();
        let mut s = Selection::new(&Show::default(), &l);
        s.set_entry(id(&l, "containers", "weapon_case"), true);
        s.toggle_category("arc");
        let show = s.to_show();
        assert_eq!(show.subcategories["quests"], vec!["*".to_string()]);
        assert_eq!(show.subcategories["containers"], vec!["*".to_string()]);
        assert!(!show.categories["arc"]);
        let cfg = Config {
            show,
            ..Config::default()
        };
        let back: Config = toml::from_str(&toml::to_string_pretty(&cfg).unwrap()).unwrap();
        let s2 = Selection::new(&back.show, &l);
        for i in 0..l.entries.len() {
            assert_eq!(s.is_shown(i), s2.is_shown(i));
        }
    }

    #[test]
    fn old_config_with_groups_still_loads() {
        let old = "detect_interval_ms_closed = 500\n[[group]]\nname = \"Loot\"\ncolor = \"#ffc800\"\n\
                   glyph = \"circle\"\non = true\nhotkey = \"ctrl+F6\"\npatterns = [\"containers/*\"]\n";
        let c: Config = toml::from_str(old).unwrap();
        assert_eq!(c.marker_size_px, 30.0);
        assert_eq!(c.hotkeys.categories["containers"], "ctrl+F6");
        assert!(c.show.overlay);
    }

    #[test]
    fn save_is_atomic_and_reloadable() {
        let dir = std::env::temp_dir().join(format!("arcov-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.toml");
        let c = Config {
            marker_size_px: 42.0,
            ..Config::default()
        };
        c.save(&p).unwrap();
        assert!(!dir.join("config.toml.tmp").exists());
        assert_eq!(Config::load_or_create(&p).unwrap().marker_size_px, 42.0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
