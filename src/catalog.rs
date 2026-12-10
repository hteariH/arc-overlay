//! MetaForge marker catalogue (categories, subcategories, icons, styles) and the per-run
//! `Legend` of marker types actually present in the loaded data.
use crate::markers::Marker;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Variant {
    Pin,
    Square,
    None,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Style {
    pub variant: Variant,
    pub bg: String,
    pub tint: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub category: String,
    pub key: String,
    pub name: String,
    pub default_on: bool,
    /// Path under https://static.metaforge.app/arc-raiders/ (and under data/icons/).
    pub icon: Option<String>,
    pub style: Style,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CategoryInfo {
    pub key: String,
    pub name: String,
}

pub type EntryId = usize;

pub const MENU_ORDER: [&str; 6] = [
    "containers",
    "locations",
    "quests",
    "arc",
    "nature",
    "events",
];

#[derive(Deserialize)]
struct RawFile {
    categories: Vec<RawCategory>,
}
#[derive(Deserialize)]
struct RawCategory {
    key: String,
    name: String,
    variant: Variant,
    bg: String,
    #[serde(default)]
    tint: Option<String>,
    #[serde(default)]
    icon: Option<String>,
    subcategories: Vec<RawSub>,
}
#[derive(Deserialize)]
struct RawSub {
    key: String,
    name: String,
    on: bool,
    icon: String,
    #[serde(default)]
    variant: Option<Variant>,
    #[serde(default)]
    bg: Option<String>,
    #[serde(default)]
    tint: Option<String>,
}

pub struct Catalog {
    pub categories: Vec<CategoryInfo>,
    pub entries: Vec<Entry>,
    /// category key -> (style, fallback icon for dynamic entries)
    category_style: HashMap<String, (Style, Option<String>)>,
}

impl Catalog {
    pub fn parse(json: &str) -> anyhow::Result<Catalog> {
        let raw: RawFile = serde_json::from_str(json)?;
        let (mut categories, mut entries, mut category_style) =
            (Vec::new(), Vec::new(), HashMap::new());
        for c in raw.categories {
            let style = Style {
                variant: c.variant,
                bg: c.bg.clone(),
                tint: c.tint.clone(),
            };
            let fallback_icon = c
                .icon
                .clone()
                .or_else(|| c.subcategories.first().map(|s| s.icon.clone()));
            category_style.insert(c.key.clone(), (style.clone(), fallback_icon));
            categories.push(CategoryInfo {
                key: c.key.clone(),
                name: c.name.clone(),
            });
            for s in c.subcategories {
                entries.push(Entry {
                    category: c.key.clone(),
                    key: s.key.trim().to_string(),
                    name: s.name,
                    default_on: s.on,
                    icon: Some(s.icon),
                    style: Style {
                        variant: s.variant.unwrap_or(style.variant),
                        bg: s.bg.unwrap_or_else(|| style.bg.clone()),
                        tint: s.tint.or_else(|| style.tint.clone()),
                    },
                });
            }
        }
        Ok(Catalog {
            categories,
            entries,
            category_style,
        })
    }

    pub fn embedded() -> Catalog {
        Catalog::parse(include_str!("../assets/metaforge_catalog.json"))
            .expect("embedded catalogue is valid")
    }

    /// Every icon path the catalogue can reference (subcategory and category icons), unique and sorted.
    pub fn icon_paths(&self) -> Vec<String> {
        let mut set: Vec<String> = self
            .entries
            .iter()
            .filter_map(|e| e.icon.clone())
            .chain(self.category_style.values().filter_map(|(_, i)| i.clone()))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        set.sort();
        set
    }
}

fn title_case(key: &str) -> String {
    key.split(['-', '_', ' '])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub struct Legend {
    pub categories: Vec<CategoryInfo>,
    pub entries: Vec<Entry>,
    index: HashMap<(String, String), EntryId>,
}

impl Legend {
    /// Entries for marker types present in `markers`: per category in MENU_ORDER, catalogue
    /// entries in catalogue order, then dynamic ones (not in the catalogue) A→Z.
    /// Markers of categories not in the catalogue are ignored (logged once per category).
    pub fn build<'a>(cat: &Catalog, markers: impl IntoIterator<Item = &'a Marker>) -> Legend {
        let mut present: HashSet<(String, String)> = HashSet::new();
        let mut unknown_cats: HashSet<String> = HashSet::new();
        for m in markers {
            if cat.category_style.contains_key(&m.category) {
                if m.subcategory.trim().is_empty() {
                    continue;
                }
                present.insert((m.category.clone(), m.subcategory.trim().to_string()));
            } else if unknown_cats.insert(m.category.clone()) {
                log::warn!("ignoring markers of unknown category {:?}", m.category);
            }
        }
        let categories: Vec<CategoryInfo> = MENU_ORDER
            .iter()
            .filter_map(|k| cat.categories.iter().find(|c| c.key == *k).cloned())
            .collect();
        let mut entries = Vec::new();
        for c in &categories {
            let mut known: HashSet<&str> = HashSet::new();
            for e in cat.entries.iter().filter(|e| e.category == c.key) {
                known.insert(e.key.as_str());
                if present.contains(&(c.key.clone(), e.key.clone())) {
                    entries.push(e.clone());
                }
            }
            let mut dynamic: Vec<&String> = present
                .iter()
                .filter(|(pc, pk)| *pc == c.key && !known.contains(pk.as_str()))
                .map(|(_, k)| k)
                .collect();
            dynamic.sort();
            let (style, icon) = &cat.category_style[&c.key];
            for k in dynamic {
                entries.push(Entry {
                    category: c.key.clone(),
                    key: k.clone(),
                    name: title_case(k),
                    default_on: c.key == "quests",
                    icon: icon.clone(),
                    style: style.clone(),
                });
            }
        }
        let index = entries
            .iter()
            .enumerate()
            .map(|(i, e)| ((e.category.clone(), e.key.clone()), i))
            .collect();
        Legend {
            categories,
            entries,
            index,
        }
    }

    pub fn id_of(&self, m: &Marker) -> Option<EntryId> {
        self.index
            .get(&(m.category.clone(), m.subcategory.trim().to_string()))
            .copied()
    }

    pub fn entries_of(&self, category: &str) -> Vec<EntryId> {
        (0..self.entries.len())
            .filter(|&i| self.entries[i].category == category)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markers::Marker;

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

    #[test]
    fn embedded_catalogue_parses() {
        let c = Catalog::embedded();
        assert_eq!(c.categories.len(), 6);
        assert_eq!(c.entries.len(), 104);
        let wc = c.entries.iter().find(|e| e.key == "weapon_case").unwrap();
        assert_eq!(wc.category, "containers");
        assert_eq!(wc.style.variant, Variant::Pin);
        assert_eq!(wc.style.bg, "#51554f");
        assert_eq!(wc.icon.as_deref(), Some("map-icons/weapon_crate_mf.png"));
        let fc = c.entries.iter().find(|e| e.key == "field_crate").unwrap();
        assert_eq!(
            fc.style.variant,
            Variant::Pin,
            "subcategory overrides category variant"
        );
        assert_eq!(fc.style.tint.as_deref(), Some("#ffffff"));
        let ex = c.entries.iter().find(|e| e.key == "extraction").unwrap();
        assert_eq!(ex.style.variant, Variant::Square);
        assert_eq!(
            ex.style.tint.as_deref(),
            Some("#000000"),
            "category tint inherited"
        );
        assert!(
            c.icon_paths()
                .contains(&"map-icons/quest_icon_mf.png".to_string())
        );
    }

    #[test]
    fn blank_subcategories_get_no_entry() {
        let l = Legend::build(&Catalog::embedded(), [mk("containers", " ")].iter());
        assert!(l.entries.is_empty());
    }

    #[test]
    fn legend_orders_categories_and_lists_only_present_entries() {
        let c = Catalog::embedded();
        let ms = [
            mk("arc", "wasp"),
            mk("containers", "weapon_case"),
            mk("containers", "locker"),
            mk("containers", "weapon_case"),
        ];
        let l = Legend::build(&c, ms.iter());
        let keys: Vec<&str> = l.categories.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(keys, MENU_ORDER.to_vec());
        let cont: Vec<&str> = l
            .entries_of("containers")
            .iter()
            .map(|&i| l.entries[i].key.as_str())
            .collect();
        assert_eq!(
            cont,
            vec!["weapon_case", "locker"],
            "catalogue order, deduplicated"
        );
        assert!(l.entries_of("nature").is_empty());
        assert_eq!(
            l.id_of(&mk("containers", "locker")),
            Some(l.entries_of("containers")[1])
        );
    }

    #[test]
    fn trimmed_keys_dynamic_quests_and_unknowns() {
        let c = Catalog::embedded();
        let ms = [
            mk("arc", "hornet "),
            mk("quests", "back-on-top"),
            mk("containers", "new_thing"),
            mk("weird", "x"),
        ];
        let l = Legend::build(&c, ms.iter());
        let h = l.id_of(&mk("arc", "hornet ")).unwrap();
        assert_eq!(l.entries[h].name, "Hornet");
        assert_eq!(l.id_of(&mk("arc", "hornet")), Some(h));
        let q = &l.entries[l.id_of(&mk("quests", "back-on-top")).unwrap()];
        assert_eq!(q.name, "Back On Top");
        assert!(q.default_on, "quests default on");
        assert_eq!(q.icon.as_deref(), Some("map-icons/quest_icon_mf.png"));
        assert_eq!(q.style.bg, "#198eb5");
        let n = &l.entries[l.id_of(&mk("containers", "new_thing")).unwrap()];
        assert_eq!(n.name, "New Thing");
        assert!(!n.default_on, "unknown subcategory default off");
        assert_eq!(
            n.icon.as_deref(),
            Some("map-icons/weapon_crate_mf.png"),
            "first icon of category"
        );
        assert_eq!(l.id_of(&mk("weird", "x")), None);
    }
}
