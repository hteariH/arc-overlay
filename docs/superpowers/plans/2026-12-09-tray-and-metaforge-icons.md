# Tray Menu and MetaForge Icons Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** arc-overlay lives in the system tray with a MetaForge-style filter menu, and draws markers with MetaForge's own icons on MetaForge's coloured pins/squares.

**Architecture:** An embedded MetaForge catalogue (`assets/metaforge_catalog.json`) defines categories, subcategories, icons and styles. A `Legend` built from the catalogue plus the loaded markers gives every marker type a stable `EntryId`; a `Selection` (persisted in `config.toml`) decides what is shown; `Sprites` pre-render one image per entry; the tray menu and hotkeys edit the `Selection`. Icons are downloaded by `arc-overlay-data` into `data/icons/`.

**Tech Stack:** Rust 2024 (MSRV 1.89), tiny-skia 0.12, image 0.25 (png/webp), serde/toml, `tray-icon` 0.28 (new; re-exports `muda` as `tray_icon::menu`), global-hotkey 0.11, windows 0.62.

**Spec:** `docs/superpowers/specs/2026-12-09-tray-and-metaforge-icons-design.md`

## Global Constraints

- Windows only; MSRV `rust-version = "1.89"`; must pass `cargo fmt --check` and `cargo clippy --release --all-targets --locked -- -D warnings`.
- Only new dependency: `tray-icon = "0.28"`. No other crates.
- Icons and map data are MetaForge's: never commit `data/` or icon files; `assets/metaforge_catalog.json` is the only MetaForge-derived file in git.
- Icon base URL: `https://static.metaforge.app/arc-raiders/` + the catalogue `icon` path; saved to `data/icons/<icon path>`.
- Keep the on-screen credit `data: metaforge.app` whenever markers are drawn.
- Menu/category order everywhere: `containers, locations, quests, arc, nature, events`; default hotkeys `ctrl+F6`..`ctrl+F11` in that order; `ctrl+F5` overlay; `ctrl+F12` debug.
- Marker size: `marker_size_px` (default `30.0`) at 2160 px screen height, scaled by `screen_h / 2160`.
- Subcategory keys are compared trimmed (`"hornet "` in MetaForge data).
- All existing tests (incl. `tests/detect_dam.rs`) must keep passing; run the full suite with `cargo test --release`.
- Commit per task on branch `feat/tray-icons`; stage only files you changed.

---

### Task 1: Catalogue and Legend

**Files:**
- Create: `src/catalog.rs`
- Modify: `src/lib.rs` (add `pub mod catalog;`)

**Interfaces:**
- Consumes: `crate::markers::Marker` (`category: String`, `subcategory: String`), `assets/metaforge_catalog.json`.
- Produces:
  - `pub enum Variant { Pin, Square, None }` (Debug, Clone, Copy, PartialEq, Eq, Deserialize, lowercase)
  - `pub struct Style { pub variant: Variant, pub bg: String, pub tint: Option<String> }`
  - `pub struct Entry { pub category: String, pub key: String, pub name: String, pub default_on: bool, pub icon: Option<String>, pub style: Style }`
  - `pub struct CategoryInfo { pub key: String, pub name: String }`
  - `pub type EntryId = usize;`
  - `pub const MENU_ORDER: [&str; 6] = ["containers", "locations", "quests", "arc", "nature", "events"];`
  - `pub struct Catalog { pub categories: Vec<CategoryInfo>, pub entries: Vec<Entry>, category_style: HashMap<String, (Style, Option<String>)> }` with `Catalog::parse(&str) -> anyhow::Result<Catalog>`, `Catalog::embedded() -> Catalog`, `Catalog::icon_paths(&self) -> Vec<String>` (unique, sorted, incl. category icons)
  - `pub struct Legend { pub categories: Vec<CategoryInfo>, pub entries: Vec<Entry>, index: HashMap<(String, String), EntryId> }` with `Legend::build<'a>(cat: &Catalog, markers: impl IntoIterator<Item = &'a Marker>) -> Legend`, `Legend::id_of(&self, m: &Marker) -> Option<EntryId>`, `Legend::entries_of(&self, category: &str) -> Vec<EntryId>`

- [ ] **Step 1: Write the failing tests** (bottom of `src/catalog.rs`)

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::markers::Marker;

    fn mk(cat: &str, sub: &str) -> Marker {
        Marker { id: "x".into(), lat: 0.0, lng: 0.0, category: cat.into(), subcategory: sub.into(),
                 behind_locked_door: false, instance_name: None }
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
        assert_eq!(fc.style.variant, Variant::Pin, "subcategory overrides category variant");
        assert_eq!(fc.style.tint.as_deref(), Some("#ffffff"));
        let ex = c.entries.iter().find(|e| e.key == "extraction").unwrap();
        assert_eq!(ex.style.variant, Variant::Square);
        assert_eq!(ex.style.tint.as_deref(), Some("#000000"), "category tint inherited");
        assert!(c.icon_paths().contains(&"map-icons/quest_icon_mf.png".to_string()));
    }

    #[test]
    fn legend_orders_categories_and_lists_only_present_entries() {
        let c = Catalog::embedded();
        let ms = [mk("arc", "wasp"), mk("containers", "weapon_case"), mk("containers", "locker"),
                  mk("containers", "weapon_case")];
        let l = Legend::build(&c, ms.iter());
        let keys: Vec<&str> = l.categories.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(keys, MENU_ORDER.to_vec());
        let cont: Vec<&str> = l.entries_of("containers").iter().map(|&i| l.entries[i].key.as_str()).collect();
        assert_eq!(cont, vec!["weapon_case", "locker"], "catalogue order, deduplicated");
        assert!(l.entries_of("nature").is_empty());
        assert_eq!(l.id_of(&mk("containers", "locker")), Some(l.entries_of("containers")[1]));
    }

    #[test]
    fn trimmed_keys_dynamic_quests_and_unknowns() {
        let c = Catalog::embedded();
        let ms = [mk("arc", "hornet "), mk("quests", "back-on-top"), mk("containers", "new_thing"),
                  mk("weird", "x")];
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
        assert_eq!(n.icon.as_deref(), Some("map-icons/weapon_crate_mf.png"), "first icon of category");
        assert_eq!(l.id_of(&mk("weird", "x")), None);
    }
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test --release --lib catalog`
Expected: compile error (module/types missing).

- [ ] **Step 3: Implement `src/catalog.rs`** (and add `pub mod catalog;` to `src/lib.rs`)

```rust
//! MetaForge marker catalogue (categories, subcategories, icons, styles) and the per-run
//! `Legend` of marker types actually present in the loaded data.
use crate::markers::Marker;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Variant { Pin, Square, None }

#[derive(Debug, Clone, PartialEq)]
pub struct Style { pub variant: Variant, pub bg: String, pub tint: Option<String> }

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
pub struct CategoryInfo { pub key: String, pub name: String }

pub type EntryId = usize;

pub const MENU_ORDER: [&str; 6] = ["containers", "locations", "quests", "arc", "nature", "events"];

#[derive(Deserialize)]
struct RawFile { categories: Vec<RawCategory> }
#[derive(Deserialize)]
struct RawCategory {
    key: String, name: String, variant: Variant, bg: String,
    #[serde(default)] tint: Option<String>,
    #[serde(default)] icon: Option<String>,
    subcategories: Vec<RawSub>,
}
#[derive(Deserialize)]
struct RawSub {
    key: String, name: String, on: bool, icon: String,
    #[serde(default)] variant: Option<Variant>,
    #[serde(default)] bg: Option<String>,
    #[serde(default)] tint: Option<String>,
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
        let (mut categories, mut entries, mut category_style) = (Vec::new(), Vec::new(), HashMap::new());
        for c in raw.categories {
            let style = Style { variant: c.variant, bg: c.bg.clone(), tint: c.tint.clone() };
            let fallback_icon = c.icon.clone().or_else(|| c.subcategories.first().map(|s| s.icon.clone()));
            category_style.insert(c.key.clone(), (style.clone(), fallback_icon));
            categories.push(CategoryInfo { key: c.key.clone(), name: c.name.clone() });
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
        Ok(Catalog { categories, entries, category_style })
    }

    pub fn embedded() -> Catalog {
        Catalog::parse(include_str!("../assets/metaforge_catalog.json")).expect("embedded catalogue is valid")
    }

    /// Every icon path the catalogue can reference (subcategory and category icons), unique and sorted.
    pub fn icon_paths(&self) -> Vec<String> {
        let mut set: Vec<String> = self.entries.iter().filter_map(|e| e.icon.clone())
            .chain(self.category_style.values().filter_map(|(_, i)| i.clone()))
            .collect::<HashSet<_>>().into_iter().collect();
        set.sort();
        set
    }
}

fn title_case(key: &str) -> String {
    key.split(['-', '_', ' ']).filter(|w| !w.is_empty()).map(|w| {
        let mut c = w.chars();
        c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
    }).collect::<Vec<_>>().join(" ")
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
                present.insert((m.category.clone(), m.subcategory.trim().to_string()));
            } else if unknown_cats.insert(m.category.clone()) {
                log::warn!("ignoring markers of unknown category {:?}", m.category);
            }
        }
        let categories: Vec<CategoryInfo> = MENU_ORDER.iter()
            .filter_map(|k| cat.categories.iter().find(|c| c.key == *k).cloned()).collect();
        let mut entries = Vec::new();
        for c in &categories {
            let mut known: HashSet<&str> = HashSet::new();
            for e in cat.entries.iter().filter(|e| e.category == c.key) {
                known.insert(e.key.as_str());
                if present.contains(&(c.key.clone(), e.key.clone())) { entries.push(e.clone()); }
            }
            let mut dynamic: Vec<&String> = present.iter()
                .filter(|(pc, pk)| *pc == c.key && !known.contains(pk.as_str())).map(|(_, k)| k).collect();
            dynamic.sort();
            let (style, icon) = &cat.category_style[&c.key];
            for k in dynamic {
                entries.push(Entry { category: c.key.clone(), key: k.clone(), name: title_case(k),
                                     default_on: c.key == "quests", icon: icon.clone(), style: style.clone() });
            }
        }
        let index = entries.iter().enumerate()
            .map(|(i, e)| ((e.category.clone(), e.key.clone()), i)).collect();
        Legend { categories, entries, index }
    }

    pub fn id_of(&self, m: &Marker) -> Option<EntryId> {
        self.index.get(&(m.category.clone(), m.subcategory.trim().to_string())).copied()
    }

    pub fn entries_of(&self, category: &str) -> Vec<EntryId> {
        (0..self.entries.len()).filter(|&i| self.entries[i].category == category).collect()
    }
}
```

- [ ] **Step 4: Run tests** — `cargo test --release --lib catalog` → 3 passed. Then `cargo clippy --release --all-targets -- -D warnings` and `cargo fmt`.

- [ ] **Step 5: Commit**

```bash
git add src/catalog.rs src/lib.rs
git commit -m "feat: MetaForge catalogue and legend of present marker types"
```

---

### Task 2: Selection and config fields

**Files:**
- Create: `src/selection.rs`
- Modify: `src/lib.rs` (add `pub mod selection;`), `src/config.rs`

**Interfaces:**
- Consumes: `catalog::{Legend, EntryId, MENU_ORDER}` from Task 1.
- Produces:
  - `config::Show { pub overlay: bool, pub categories: BTreeMap<String, bool>, pub subcategories: BTreeMap<String, Vec<String>> }` (Serialize, Deserialize, Default = overlay true + empty maps, `#[serde(default)]`)
  - `Config` gains `pub marker_size_px: f32` (default 30.0) and `pub show: Show`; `Hotkeys` gains `pub categories: BTreeMap<String, String>` (defaults containers→`ctrl+F6`, locations→`ctrl+F7`, quests→`ctrl+F8`, arc→`ctrl+F9`, nature→`ctrl+F10`, events→`ctrl+F11`). `Config` and `Hotkeys` get `#[serde(default)]` (container level). `Config::save(&self, path: &Path) -> anyhow::Result<()>` (atomic: write `<path>.tmp`, rename). The `groups` field and `Glyph` stay for now (Task 4 removes them).
  - `selection::Selection` with `new(show: &Show, legend: &Legend) -> Selection`, `overlay(&self) -> bool`, `set_overlay(&mut self, bool)`, `category_on(&self, &str) -> bool`, `toggle_category(&mut self, &str)`, `entry_on(&self, EntryId) -> bool`, `set_entry(&mut self, EntryId, bool)`, `set_all(&mut self, category: &str, on: bool)`, `is_shown(&self, EntryId) -> bool` (overlay && category on && entry on), `to_show(&self) -> Show`.

- [ ] **Step 1: Failing tests** in `src/selection.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{catalog::{Catalog, Legend}, config::{Config, Show}, markers::Marker};
    fn mk(cat: &str, sub: &str) -> Marker {
        Marker { id: "x".into(), lat: 0.0, lng: 0.0, category: cat.into(), subcategory: sub.into(),
                 behind_locked_door: false, instance_name: None }
    }
    fn legend() -> Legend {
        let ms = [mk("containers", "weapon_case"), mk("containers", "hurricane_cache"),
                  mk("quests", "espresso"), mk("quests", "back-on-top"), mk("arc", "wasp")];
        Legend::build(&Catalog::embedded(), ms.iter())
    }
    fn id(l: &Legend, c: &str, k: &str) -> usize { l.id_of(&mk(c, k)).unwrap() }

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
        assert!(!s.is_shown(wc) && s.entry_on(wc), "master switch hides but keeps the choice");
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
        assert_eq!(show.categories["arc"], false);
        let mut cfg = Config::default();
        cfg.show = show;
        let back: Config = toml::from_str(&toml::to_string_pretty(&cfg).unwrap()).unwrap();
        let s2 = Selection::new(&back.show, &l);
        for i in 0..l.entries.len() { assert_eq!(s.is_shown(i), s2.is_shown(i)); }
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
        let mut c = Config::default();
        c.marker_size_px = 42.0;
        c.save(&p).unwrap();
        assert!(!dir.join("config.toml.tmp").exists());
        assert_eq!(Config::load_or_create(&p).unwrap().marker_size_px, 42.0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
```

(`old_config_with_groups_still_loads` keeps `groups` from the old file for now; it only checks the new fields get defaults. Note `Config.groups` is `#[serde(rename = "group")]`, so with container-level `#[serde(default)]` a config without `[[group]]` gets the default groups.)

- [ ] **Step 2: Run** `cargo test --release --lib selection` → compile errors.

- [ ] **Step 3: Implement.** In `src/config.rs`:

```rust
use std::collections::BTreeMap;

/// What the user chose to show (tray menu / hotkeys). Empty maps = use catalogue defaults.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Show {
    pub overlay: bool,
    pub categories: BTreeMap<String, bool>,
    /// Enabled subcategory keys per category; "*" = every subcategory present.
    pub subcategories: BTreeMap<String, Vec<String>>,
}
impl Default for Show {
    fn default() -> Self { Show { overlay: true, categories: BTreeMap::new(), subcategories: BTreeMap::new() } }
}
```

Add `#[serde(default)]` to `Hotkeys` and `Config`; add `pub categories: BTreeMap<String, String>` to `Hotkeys` (fill defaults in `Config::default()` from `crate::catalog::MENU_ORDER` zipped with `F6..F11`), add `impl Default for Hotkeys` returning `Config::default().hotkeys`, add fields `pub marker_size_px: f32` (30.0) and `pub show: Show` (Default) to `Config`. Add:

```rust
impl Config {
    /// Atomic save: write `<path>.tmp`, then rename over `path`.
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        use anyhow::Context;
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, toml::to_string_pretty(self)?)
            .with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))
    }
}
```

Create `src/selection.rs`:

```rust
//! What is shown: overlay switch, per-category master switch, per-entry check marks.
use crate::{catalog::{EntryId, Legend, MENU_ORDER}, config::Show};
use std::collections::BTreeMap;

pub struct Selection {
    overlay: bool,
    categories: BTreeMap<String, bool>,
    /// (category, key, on) per legend entry, indexed by EntryId.
    entries: Vec<(String, String, bool)>,
}

impl Selection {
    pub fn new(show: &Show, legend: &Legend) -> Selection {
        let categories = MENU_ORDER.iter()
            .map(|c| (c.to_string(), show.categories.get(*c).copied().unwrap_or(true))).collect();
        let entries = legend.entries.iter().map(|e| {
            let on = match show.subcategories.get(&e.category) {
                Some(list) => list.iter().any(|k| k == "*" || k.trim() == e.key),
                None => e.default_on,
            };
            (e.category.clone(), e.key.clone(), on)
        }).collect();
        Selection { overlay: show.overlay, categories, entries }
    }
    pub fn overlay(&self) -> bool { self.overlay }
    pub fn set_overlay(&mut self, on: bool) { self.overlay = on; }
    pub fn category_on(&self, cat: &str) -> bool { self.categories.get(cat).copied().unwrap_or(true) }
    pub fn toggle_category(&mut self, cat: &str) {
        let v = !self.category_on(cat);
        self.categories.insert(cat.to_string(), v);
    }
    pub fn entry_on(&self, id: EntryId) -> bool { self.entries.get(id).is_some_and(|e| e.2) }
    pub fn set_entry(&mut self, id: EntryId, on: bool) { if let Some(e) = self.entries.get_mut(id) { e.2 = on; } }
    pub fn set_all(&mut self, cat: &str, on: bool) {
        for e in self.entries.iter_mut().filter(|e| e.0 == cat) { e.2 = on; }
    }
    pub fn is_shown(&self, id: EntryId) -> bool {
        self.overlay && self.entries.get(id).is_some_and(|e| e.2 && self.category_on(&e.0))
    }
    /// Serialisable state. A category whose present entries are all on is stored as ["*"] so
    /// subcategories that appear later (new quests) are shown too.
    pub fn to_show(&self) -> Show {
        let mut subcategories = BTreeMap::new();
        for c in MENU_ORDER {
            let of: Vec<&(String, String, bool)> = self.entries.iter().filter(|e| e.0 == c).collect();
            let list = if !of.is_empty() && of.iter().all(|e| e.2) {
                vec!["*".to_string()]
            } else {
                of.iter().filter(|e| e.2).map(|e| e.1.clone()).collect()
            };
            subcategories.insert(c.to_string(), list);
        }
        Show { overlay: self.overlay, categories: self.categories.clone(), subcategories }
    }
}
```

Note: a category with no present entries is stored as `[]`; that only matters if the data later gains entries there — they then start off. Accept (documented in the `to_show` doc comment if you like).

- [ ] **Step 4: Run** `cargo test --release --lib` (all lib tests, incl. existing config tests) → pass; clippy + fmt.

- [ ] **Step 5: Commit**

```bash
git add src/selection.rs src/config.rs src/lib.rs
git commit -m "feat: persisted marker selection and new config fields with serde defaults"
```

---

### Task 3: Sprites (MetaForge-style marker images)

**Files:**
- Create: `src/sprites.rs`
- Modify: `src/lib.rs` (add `pub mod sprites;`)

**Interfaces:**
- Consumes: `catalog::{Legend, Style, Variant, EntryId}` (Task 1); `render::parse_color(&str) -> tiny_skia::Color` (exists).
- Produces:
  - `pub struct Sprite { pub pix: tiny_skia::Pixmap, pub anchor: (f32, f32) }` — anchor = marker position inside the sprite, in sprite pixels.
  - `pub fn build_sprite(style: &Style, icon: Option<&image::RgbaImage>, category: &str, size: f32) -> Sprite`
  - `pub struct Sprites { sprites: Vec<Sprite>, missing: usize }` with `Sprites::build(legend: &Legend, icons_dir: &Path, size: f32) -> Sprites`, `get(&self, id: EntryId) -> Option<&Sprite>`, `missing_icons(&self) -> usize`.

Geometry (size `S`, outline `w = max(1.0, S/20)`, padding `p = w + 1`):
- `Pin`: canvas `(S + 2p) × (1.3·S + 2p)`; circle centre `(p + S/2, p + S/2)`, radius `S/2`; the point: path from the circle's left/right tangent region down to the tip `(p + S/2, p + 1.3·S)` (build as circle ∪ triangle with vertices `(cx − 0.42S, cy + 0.25S)`, `(cx + 0.42S, cy + 0.25S)`, tip); fill `bg`, stroke outline rgba(0,0,0,200) width `w`; icon box `0.64·S` centred on the circle centre; anchor = tip.
- `Square`: canvas `(S + 2p)²`; rounded rect at `p`, side `S`, corner radius `0.2·S`; same fill/stroke; icon box `0.64·S` centred; anchor = centre.
- `None`: canvas `S × S`, icon box `S`, no shape; anchor = centre.
- Icon: resize the `RgbaImage` to fit the icon box (keep aspect, `FilterType::Lanczos3`); if `style.tint` is set, set every pixel's rgb to the tint (alpha unchanged); premultiply and composite with `Pixmap::draw_pixmap` at the box's top-left (rounded).
- Missing icon (`None` passed): draw a white fallback glyph in the icon box — containers/nature: circle; locations/events: square; quests/arc: triangle; else diamond (simple `PathBuilder` paths, radius = box/2·0.8).

- [ ] **Step 1: Failing tests** (`src/sprites.rs`):

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{Style, Variant};
    fn style(v: Variant, tint: Option<&str>) -> Style {
        Style { variant: v, bg: "#51554f".into(), tint: tint.map(String::from) }
    }
    fn white_icon() -> image::RgbaImage { image::RgbaImage::from_pixel(64, 64, image::Rgba([255, 255, 255, 255])) }

    #[test]
    fn pin_anchor_is_the_tip_and_centre_shows_icon() {
        let s = build_sprite(&style(Variant::Pin, None), Some(&white_icon()), "containers", 30.0);
        let (w, h) = (s.pix.width() as f32, s.pix.height() as f32);
        assert!(h > w * 1.15, "pin is taller than wide: {w}x{h}");
        assert!((s.anchor.0 - w / 2.0).abs() < 1.0 && s.anchor.1 > h * 0.85, "anchor {:?}", s.anchor);
        let c = s.pix.pixel((w / 2.0) as u32, (s.anchor.1 - 1.3 * 30.0 + 15.0) as u32).unwrap();
        assert!(c.red() > 240 && c.green() > 240 && c.alpha() > 240, "white icon in the circle: {c:?}");
        let edge = s.pix.pixel((w / 2.0) as u32, (s.anchor.1 - 1.3 * 30.0 + 2.5) as u32).unwrap();
        assert!(edge.alpha() > 200 && edge.red() < 120, "bg colour near the circle top: {edge:?}");
    }

    #[test]
    fn square_and_none_are_centred() {
        let sq = build_sprite(&style(Variant::Square, None), Some(&white_icon()), "locations", 30.0);
        assert_eq!(sq.pix.width(), sq.pix.height());
        assert!((sq.anchor.0 - sq.pix.width() as f32 / 2.0).abs() < 1.0);
        let none = build_sprite(&style(Variant::None, None), Some(&white_icon()), "containers", 30.0);
        assert_eq!((none.pix.width(), none.pix.height()), (30, 30));
        assert_eq!(none.anchor, (15.0, 15.0));
        assert!(none.pix.pixel(15, 15).unwrap().alpha() > 240);
    }

    #[test]
    fn tint_recolours_white_icon() {
        let s = build_sprite(&style(Variant::Square, Some("#000000")), Some(&white_icon()), "locations", 30.0);
        let c = s.pix.pixel(s.anchor.0 as u32, s.anchor.1 as u32).unwrap();
        assert!(c.red() < 20 && c.alpha() > 240, "tinted black: {c:?}");
    }

    #[test]
    fn missing_icon_falls_back_and_build_counts_it() {
        let s = build_sprite(&style(Variant::Pin, None), None, "containers", 30.0);
        let c = s.pix.pixel(s.anchor.0 as u32, (s.anchor.1 - 1.3 * 30.0 + 15.0) as u32).unwrap();
        assert!(c.red() > 240 && c.alpha() > 240, "white fallback glyph");
        use crate::{catalog::{Catalog, Legend}, markers::Marker};
        let m = Marker { id: "x".into(), lat: 0.0, lng: 0.0, category: "containers".into(),
                         subcategory: "weapon_case".into(), behind_locked_door: false, instance_name: None };
        let l = Legend::build(&Catalog::embedded(), [m].iter());
        let sp = Sprites::build(&l, std::path::Path::new("no/such/dir"), 30.0);
        assert_eq!(sp.missing_icons(), 1);
        assert!(sp.get(0).is_some() && sp.get(1).is_none());
    }
}
```

- [ ] **Step 2: Run** `cargo test --release --lib sprites` → compile errors.

- [ ] **Step 3: Implement `src/sprites.rs`** per the geometry above. Skeleton:

```rust
//! One pre-rendered image per legend entry: MetaForge's pin/square shape in the entry colour
//! with MetaForge's icon inside.
use crate::{catalog::{EntryId, Legend, Style, Variant}, render::parse_color};
use image::{RgbaImage, imageops::FilterType};
use std::path::Path;
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform};

pub struct Sprite { pub pix: Pixmap, pub anchor: (f32, f32) }

pub struct Sprites { sprites: Vec<Sprite>, missing: usize }

impl Sprites {
    pub fn build(legend: &Legend, icons_dir: &Path, size: f32) -> Sprites {
        let mut missing = 0;
        let sprites = legend.entries.iter().map(|e| {
            let icon = e.icon.as_ref().and_then(|p| image::open(icons_dir.join(p)).ok()).map(|i| i.to_rgba8());
            if icon.is_none() { missing += 1; }
            build_sprite(&e.style, icon.as_ref(), &e.category, size)
        }).collect();
        if missing > 0 {
            log::warn!("{missing} marker icons missing in {} — run `arc-overlay-data fetch --icons`", icons_dir.display());
        }
        Sprites { sprites, missing }
    }
    pub fn get(&self, id: EntryId) -> Option<&Sprite> { self.sprites.get(id) }
    pub fn missing_icons(&self) -> usize { self.missing }
}

pub fn build_sprite(style: &Style, icon: Option<&RgbaImage>, category: &str, size: f32) -> Sprite {
    let s = size.max(4.0);
    let w = (s / 20.0).max(1.0); // outline width
    let p = w + 1.0; // padding so the outline isn't clipped
    // (canvas w, canvas h, shape paths, icon centre, icon box side, anchor)
    let (cw, ch, shapes, icon_c, icon_box, anchor) = match style.variant {
        Variant::Pin => {
            let (cx, cy) = (p + s / 2.0, p + s / 2.0);
            let tip = (cx, p + 1.3 * s);
            let mut circle = PathBuilder::new();
            circle.push_circle(cx, cy, s / 2.0);
            let mut point = PathBuilder::new();
            point.move_to(cx - 0.42 * s, cy + 0.25 * s);
            point.line_to(cx + 0.42 * s, cy + 0.25 * s);
            point.line_to(tip.0, tip.1);
            point.close();
            let shapes: Vec<_> = [circle.finish(), point.finish()].into_iter().flatten().collect();
            (s + 2.0 * p, 1.3 * s + 2.0 * p, shapes, (cx, cy), 0.64 * s, tip)
        }
        Variant::Square => {
            let c = p + s / 2.0;
            let shapes: Vec<_> = rounded_rect(p, p, s, 0.2 * s).into_iter().collect();
            (s + 2.0 * p, s + 2.0 * p, shapes, (c, c), 0.64 * s, (c, c))
        }
        Variant::None => (s, s, Vec::new(), (s / 2.0, s / 2.0), s, (s / 2.0, s / 2.0)),
    };
    let mut pix = Pixmap::new(cw.ceil().max(1.0) as u32, ch.ceil().max(1.0) as u32).expect("non-zero sprite");
    let mut bg = Paint::default();
    bg.set_color(parse_color(&style.bg));
    bg.anti_alias = true;
    let mut dark = Paint::default();
    dark.set_color_rgba8(0, 0, 0, 200);
    dark.anti_alias = true;
    // Stroke every part at double width first, then fill all parts on top: the outer half of the
    // stroke stays visible as the outline and the seam between circle and point is covered.
    let stroke = Stroke { width: 2.0 * w, ..Stroke::default() };
    for path in &shapes {
        pix.stroke_path(path, &dark, &stroke, Transform::identity(), None);
    }
    for path in &shapes {
        pix.fill_path(path, &bg, FillRule::Winding, Transform::identity(), None);
    }
    let box_px = icon_box.round().max(1.0) as u32;
    match icon.and_then(|i| icon_pixmap(i, box_px, style.tint.as_deref())) {
        Some(ip) => {
            let x = (icon_c.0 - ip.width() as f32 / 2.0).round() as i32;
            let y = (icon_c.1 - ip.height() as f32 / 2.0).round() as i32;
            pix.draw_pixmap(x, y, ip.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        }
        None => {
            if let Some(path) = fallback_path(category, icon_c.0, icon_c.1, icon_box / 2.0 * 0.8) {
                let mut white = Paint::default();
                white.set_color_rgba8(255, 255, 255, 255);
                white.anti_alias = true;
                pix.fill_path(&path, &white, FillRule::Winding, Transform::identity(), None);
            }
        }
    }
    Sprite { pix, anchor }
}

/// Resize `icon` to fit a `box_px` square (aspect kept), optionally recolour (rgb := tint,
/// alpha kept — MetaForge icons are white glyphs), premultiply.
fn icon_pixmap(icon: &RgbaImage, box_px: u32, tint: Option<&str>) -> Option<Pixmap> {
    let (iw, ih) = icon.dimensions();
    if iw == 0 || ih == 0 {
        return None;
    }
    let k = box_px as f32 / iw.max(ih) as f32;
    let (w, h) = (((iw as f32 * k).round() as u32).max(1), ((ih as f32 * k).round() as u32).max(1));
    let small = image::imageops::resize(icon, w, h, FilterType::Lanczos3);
    let tint = tint.map(parse_color);
    let mut pm = Pixmap::new(w, h)?;
    for (dst, px) in pm.pixels_mut().iter_mut().zip(small.pixels()) {
        let [mut r, mut g, mut b, a] = px.0;
        if let Some(t) = tint {
            r = (t.red() * 255.0).round() as u8;
            g = (t.green() * 255.0).round() as u8;
            b = (t.blue() * 255.0).round() as u8;
        }
        *dst = tiny_skia::ColorU8::from_rgba(r, g, b, a).premultiply();
    }
    Some(pm)
}

fn rounded_rect(x: f32, y: f32, s: f32, r: f32) -> Option<tiny_skia::Path> {
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + s - r, y);
    pb.quad_to(x + s, y, x + s, y + r);
    pb.line_to(x + s, y + s - r);
    pb.quad_to(x + s, y + s, x + s - r, y + s);
    pb.line_to(x + r, y + s);
    pb.quad_to(x, y + s, x, y + s - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    pb.finish()
}

/// White stand-in glyph used until the icons are downloaded.
fn fallback_path(category: &str, cx: f32, cy: f32, r: f32) -> Option<tiny_skia::Path> {
    let mut pb = PathBuilder::new();
    match category {
        "containers" | "nature" => pb.push_circle(cx, cy, r),
        "locations" | "events" => pb.push_rect(tiny_skia::Rect::from_xywh(cx - r, cy - r, 2.0 * r, 2.0 * r)?),
        "quests" | "arc" => {
            pb.move_to(cx, cy - r);
            pb.line_to(cx + r, cy + r * 0.8);
            pb.line_to(cx - r, cy + r * 0.8);
            pb.close();
        }
        _ => {
            pb.move_to(cx, cy - r);
            pb.line_to(cx + r, cy);
            pb.line_to(cx, cy + r);
            pb.line_to(cx - r, cy);
            pb.close();
        }
    }
    pb.finish()
}
```

(Check the exact tiny-skia 0.12 names while compiling: `ColorU8::from_rgba(..).premultiply()`, `Pixmap::pixels_mut()`, `PathBuilder::push_circle`/`quad_to`; adjust if a name differs and note it in the report.)

- [ ] **Step 4: Run** `cargo test --release --lib sprites` → 4 passed; clippy + fmt.

- [ ] **Step 5: Commit**

```bash
git add src/sprites.rs src/lib.rs
git commit -m "feat: MetaForge-style marker sprites (pin/square/none, tint, fallback)"
```

---

### Task 4: Switch the app from groups to legend, selection and sprites

**Files:**
- Modify: `src/config.rs` (remove `Group`, `Glyph`, `groups`, `g()`, `matches`, `group_of` and their tests), `src/project.rs`, `src/render.rs`, `src/hotkeys.rs`, `src/app.rs`, `examples/render_fixture.rs`

**Interfaces:**
- Consumes: Tasks 1–3.
- Produces:
  - `project::PreparedMap { pub coord: CoordMap, pub markers: Vec<(f64, f64, EntryId)> }`, `PreparedMap::new(markers: &[Marker], coord: CoordMap, legend: &Legend) -> PreparedMap` (markers without an entry are skipped).
  - `project::visible(pm: &PreparedMap, view: &MapView, regions_px: &Regions, sel: &Selection) -> Vec<(f32, f32, EntryId)>` (filters `sel.is_shown`).
  - `render::Frame { pub points: &[(f32, f32, EntryId)], ..unchanged }`; `render::draw(pm: &mut Pixmap, sprites: &Sprites, f: &Frame, text: Option<&Text>)` — blits `sprites.get(id)` at `(x − anchor.0, y − anchor.1)` rounded, via `pm.draw_pixmap(..., &PixmapPaint::default(), Transform::identity(), None)`; unknown ids skipped. Credit/hint/debug unchanged.
  - `hotkeys::Action { ToggleOverlay, ToggleDebug, ToggleCategory(String) }` (derive `Debug, Clone, PartialEq, Eq`; no longer `Copy`); `build_table` reads `cfg.hotkeys.categories` (skip empty strings; iterate `MENU_ORDER` order for determinism).
  - `app.rs`: builds `Legend` from all loaded maps' markers, `Selection::new(&cfg.show, &legend)`, `Sprites::build(&legend, &data.join("icons"), cfg.marker_size_px * h as f32 / 2160.0)`; `ToggleOverlay` → `sel.set_overlay(!sel.overlay())`, `ToggleCategory(c)` → `sel.toggle_category(&c)`; after any selection change `cfg.show = sel.to_show(); cfg.save(&cfg_path)` (warn on error). Replace `shown` with `sel.overlay()`.

- [ ] **Step 1: Update tests first.**
  - `src/project.rs` test: build a `Legend` from the test markers (use real catalogue keys, e.g. `containers/weapon_case`, `arc/wasp`), a `Selection` from `Show::default()` then `set_entry` as needed; assert viewport/panel filtering and that a hidden entry is filtered out.
  - `src/render.rs` tests: replace `cfg` with `Sprites` built from a one-entry legend (icons dir missing → fallback sprite is fine); `draws_glyph_pixels_and_clears` asserts the sprite's opaque pixels appear at the anchor-adjusted position and clear on the empty frame; replace `draws_all_glyph_variants_and_skips_invalid_group` with `skips_unknown_entry_ids` (id 99 draws nothing). Keep `parses_colors` and `draws_debug_viewport_border_and_optional_text`.
  - `src/hotkeys.rs` test `default_config_hotkeys_parse_and_map`: expect `ToggleCategory("containers")` for Ctrl+F6 … `ToggleCategory("events")` for Ctrl+F11, plus overlay/debug; drop group assertions.
  - `src/config.rs`: delete `default_groups_classify_markers`; keep the other config tests.

- [ ] **Step 2: Run** `cargo test --release --lib` → compile errors / failures (expected).

- [ ] **Step 3: Implement** the interface changes above in each file; remove `Glyph`/groups code from `config.rs`, `render.rs` (`glyph_path`), and `app.rs` (`enabled`). In `app.rs`, load markers per map first:

```rust
let mut loaded: Vec<(&'static str, Vec<markers::Marker>, geom::CoordMap)> = Vec::new();
// for each id: read meta.json + markers.json (same errors/context as load_prepared today)
let catalog = Catalog::embedded();
let legend = Legend::build(&catalog, loaded.iter().flat_map(|(_, ms, _)| ms.iter()));
let prepared: HashMap<&'static str, PreparedMap> = loaded.iter()
    .map(|(id, ms, coord)| (*id, PreparedMap::new(ms, *coord, &legend))).collect();
log::info!("legend: {} marker types", legend.entries.len());
```

(`CoordMap` is `Copy`; if not, clone.) `load_prepared` becomes `load_map(root, id) -> anyhow::Result<(Vec<Marker>, CoordMap)>`.
  `examples/render_fixture.rs`: build legend from the fixture map's markers, `Selection::new(&Show::default(), &legend)`, sprites from `data/icons`, size `30.0 * h / 2160.0`.

- [ ] **Step 4: Verify**
  - `cargo test --release` (full suite) → all pass.
  - `cargo clippy --release --all-targets --locked -- -D warnings`, `cargo fmt --check`.
  - `cargo run --release --example render_fixture -- tests/fixtures/dam_mid.png target/render_mid.png` → prints marker count > 0; open `target/render_mid.png` and check pins sit on the map (fallback glyphs until Task 5 fetches icons).

- [ ] **Step 5: Commit**

```bash
git add src/config.rs src/project.rs src/render.rs src/hotkeys.rs src/app.rs examples/render_fixture.rs
git commit -m "feat: draw MetaForge marker types with sprites; category hotkeys; persisted selection"
```

---

### Task 5: Icon download

**Files:**
- Modify: `src/fetch.rs`, `src/bin/arc-overlay-data.rs`, `README.md` (data step)

**Interfaces:**
- Consumes: `fetch::TileSource` (`fn tile(&self, url: &str) -> anyhow::Result<Option<Vec<u8>>>`, `Ok(None)` on 404/403), `catalog::Catalog::embedded().icon_paths()`.
- Produces: `pub const ICON_BASE: &str = "https://static.metaforge.app/arc-raiders/";` and `pub fn fetch_icons(paths: &[String], src: &dyn TileSource, root: &Path, force: bool) -> IconStats` where `pub struct IconStats { pub downloaded: usize, pub skipped: usize, pub failed: usize }` (Debug, PartialEq). Files go to `root/icons/<path>` (create parent dirs), written atomically (`.tmp` + rename). Existing file + `!force` → skipped. `Ok(None)` or `Err` → `log::warn!` + failed (never aborts).
- CLI: `arc-overlay-data fetch (--map <id> | --all | --icons) [--force] [--out <dir>]`; `--map`/`--all` fetch maps then icons; `--icons` only icons. Usage string updated. Exit code stays 0 (existing behaviour).

- [ ] **Step 1: Failing test** in `src/fetch.rs` tests module:

```rust
#[test]
fn fetch_icons_downloads_skips_and_tolerates_failures() {
    struct Fake;
    impl TileSource for Fake {
        fn tile(&self, url: &str) -> anyhow::Result<Option<Vec<u8>>> {
            assert!(url.starts_with(ICON_BASE));
            if url.ends_with("missing.png") { Ok(None) }
            else if url.ends_with("boom.png") { anyhow::bail!("network down") }
            else { Ok(Some(url.as_bytes().to_vec())) }
        }
    }
    let root = std::env::temp_dir().join(format!("arcov-icons-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let paths = vec!["map-icons/a.png".to_string(), "icons/b.webp".to_string(),
                     "map-icons/missing.png".to_string(), "map-icons/boom.png".to_string()];
    let s = fetch_icons(&paths, &Fake, &root, false);
    assert_eq!(s, IconStats { downloaded: 2, skipped: 0, failed: 2 });
    assert_eq!(std::fs::read(root.join("icons/map-icons/a.png")).unwrap(),
               format!("{ICON_BASE}map-icons/a.png").into_bytes());
    assert!(root.join("icons/icons/b.webp").exists());
    assert!(!root.join("icons/map-icons/a.png.tmp").exists());
    let again = fetch_icons(&paths[..2], &Fake, &root, false);
    assert_eq!(again, IconStats { downloaded: 0, skipped: 2, failed: 0 });
    let forced = fetch_icons(&paths[..1], &Fake, &root, true);
    assert_eq!(forced.downloaded, 1);
    let _ = std::fs::remove_dir_all(&root);
}
```

- [ ] **Step 2: Run** `cargo test --release --lib fetch_icons` → compile error.

- [ ] **Step 3: Implement** `ICON_BASE`, `IconStats`, `fetch_icons` in `src/fetch.rs` (sequential loop; per path: `let dst = root.join("icons").join(p)`; skip if exists && !force; `src.tile(&format!("{ICON_BASE}{p}"))`; write `dst.with_extension(<ext>.tmp)` then rename; log a summary `info!` line). Update the data CLI: parse `--icons`; after the maps loop (when `--map`/`--all`) and for `--icons`, call `fetch::fetch_icons(&catalog::Catalog::embedded().icon_paths(), &src, &out, force)` and log the stats. README install step 2: mention icons are included in `fetch --all` and `fetch --icons` refreshes only icons.

- [ ] **Step 4: Verify** `cargo test --release` (full) + clippy + fmt. Real run (network, ~100 small files): `cargo run --release --bin arc-overlay-data -- fetch --icons` → summary shows ~100 downloaded, ≤ 2 failed; then `cargo run --release --example render_fixture -- tests/fixtures/dam_mid.png target/render_mid.png` and look at the image: MetaForge icons on pins.

- [ ] **Step 5: Commit**

```bash
git add src/fetch.rs src/bin/arc-overlay-data.rs README.md
git commit -m "feat: download MetaForge marker icons (fetch --icons, included in --map/--all)"
```

---

### Task 6: Tray icon and menu

**Files:**
- Create: `src/tray.rs`
- Modify: `Cargo.toml` (add `tray-icon = "0.28"`), `src/lib.rs` (`pub mod tray;`), `src/app.rs`, `README.md`, `CHANGELOG.md`

**Interfaces:**
- Consumes: `catalog::{Legend, EntryId}`, `selection::Selection`, `config::Hotkeys` (Tasks 1–2, 4).
- Produces:
  - `pub enum TrayAction { ToggleOverlay, ToggleDebug, ToggleCategory(String), SetEntry(EntryId, bool), SetAll(String, bool), OpenDataFolder, Exit }` (Debug, Clone, PartialEq).
  - Pure, unit-tested: `pub fn menu_id(a: &TrayAction) -> String` and `pub fn parse_menu_id(id: &str, checked: bool) -> Option<TrayAction>`; ids: `overlay`, `debug`, `cat:<key>`, `all:<key>`, `none:<key>`, `entry:<id>`, `open-data`, `exit` (for `entry:` the action is `SetEntry(id, checked)` using the item's new check state; `all:`/`none:` → `SetAll(key, true/false)`).
  - `pub struct Tray` with `Tray::new(legend: &Legend, sel: &Selection, debug: bool, hotkeys: &Hotkeys) -> anyhow::Result<Tray>`, `poll(&self) -> Vec<TrayAction>`, `sync(&self, sel: &Selection, debug: bool)` (sets every check item from state), `set_tooltip(&self, text: &str)`.
  - `pub fn tray_icon_rgba() -> (Vec<u8>, u32, u32)` — 32×32 straight-alpha RGBA of an orange (`#f74b25`) pin with a white dot, drawn with tiny-skia (demultiply before handing to `tray_icon::Icon::from_rgba`).

Menu layout (labels; hotkey text after `\t` from `hotkeys`, omitted when empty):
`✔ Overlay\tCtrl+F5` (check, id `overlay`) · separator · one submenu per `legend.categories` (label = category name): `Show <name>\t<hotkey>` (check, `cat:<key>`), `All` (`all:<key>`), `None` (`none:<key>`), separator, one check item per `legend.entries_of(key)` (`entry:<id>`, label = entry name; submenu disabled-looking but present if empty) · separator · `Debug info\tCtrl+F12` (check, `debug`) · `Open data folder` (`open-data`) · `Exit` (`exit`). Tooltip initially `arc-overlay`.

Implementation notes for `tray-icon` 0.28 (verify names in `~/.cargo/registry/src/*/tray-icon-0.28*/` and its `muda` dependency before coding): `tray_icon::{TrayIconBuilder, Icon, menu::{Menu, Submenu, CheckMenuItem, MenuItem, PredefinedMenuItem, MenuEvent, MenuId}}`; build items with `CheckMenuItem::with_id(MenuId::new(id), text, true, checked, None)`; keep every `CheckMenuItem` in a `Vec<(String, CheckMenuItem)>` for `sync`; events via `MenuEvent::receiver().try_recv()`; read the clicked item's new state with `item.is_checked()` (muda toggles check items itself on click). The tray must be created on the thread that runs `Overlay::pump()`; confirm `pump()` dispatches messages for all windows of the thread (`PeekMessageW` with no hwnd filter) — if it filters by the overlay hwnd, change it to `None`.

- [ ] **Step 1: Failing tests** (`src/tray.rs`):

```rust
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn menu_ids_round_trip() {
        for a in [TrayAction::ToggleOverlay, TrayAction::ToggleDebug, TrayAction::ToggleCategory("arc".into()),
                  TrayAction::SetAll("containers".into(), true), TrayAction::SetAll("containers".into(), false),
                  TrayAction::OpenDataFolder, TrayAction::Exit] {
            assert_eq!(parse_menu_id(&menu_id(&a), false), Some(a));
        }
        assert_eq!(parse_menu_id("entry:17", true), Some(TrayAction::SetEntry(17, true)));
        assert_eq!(parse_menu_id(&menu_id(&TrayAction::SetEntry(17, false)), false), Some(TrayAction::SetEntry(17, false)));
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
}
```

- [ ] **Step 2: Run** `cargo test --release --lib tray` → compile errors.

- [ ] **Step 3: Implement `src/tray.rs`** (pure functions + `Tray`), add the dependency, and wire into `app.rs`:
  - after `Hotkeys::register`: `let tray = match Tray::new(&legend, &sel, debug, &cfg.hotkeys) { Ok(t) => Some(t), Err(e) => { log::warn!("tray unavailable: {e:#} (hotkeys still work)"); None } };`
  - each loop iteration: `for a in tray.as_ref().map(Tray::poll).unwrap_or_default()` → apply (`ToggleOverlay` → `sel.set_overlay(!sel.overlay())` and `next = now`; `ToggleDebug`; `ToggleCategory(c)` → `sel.toggle_category(&c)`; `SetEntry(i, on)` → `sel.set_entry(i, on)`; `SetAll(c, on)` → `sel.set_all(&c, on)`; `OpenDataFolder` → `std::process::Command::new("explorer").arg(&data).spawn()` (warn on error); `Exit` → break out of the loop). Any selection change: save config (as in Task 4), `dirty = true`, and `tray.sync(&sel, debug)` (also after hotkey actions so check marks follow hotkeys).
  - when the shown map changes (view map id differs from last tooltip state): `tray.set_tooltip(&format!("arc-overlay — {}", map_id))` or `"arc-overlay — map closed"`.
  - after the loop: save config once more (ignore error with warn), return `Ok(())`.
  - README: replace the hotkeys section with the tray menu description and the new hotkey table (`Ctrl+F5` overlay; `Ctrl+F6` Containers, `Ctrl+F7` Locations, `Ctrl+F8` Quests, `Ctrl+F9` ARC, `Ctrl+F10` Nature, `Ctrl+F11` Events — category on/off; `Ctrl+F12` debug); exit via tray → Exit; remove "no tray icon" wording. CHANGELOG: add an `## Unreleased` section: tray menu with per-subcategory filters, MetaForge icons, `fetch --icons`, category hotkeys, selection saved in config.toml.

- [ ] **Step 4: Verify**
  - `cargo test --release` (full) + clippy `-D warnings` + `cargo fmt --check`.
  - Smoke run (no game needed): build release into a separate target dir if `target\release\arc-overlay.exe` is running (`$env:CARGO_TARGET_DIR="target/verify"`), start the exe from the repo root, confirm in `arc-overlay.log`: `legend: N marker types`, no tray warning; then stop it with `taskkill /im arc-overlay.exe /f`. (Clicking the menu is part of the user's manual test.)

- [ ] **Step 5: Commit**

```bash
git add Cargo.toml Cargo.lock src/tray.rs src/lib.rs src/app.rs src/overlay.rs README.md CHANGELOG.md
git commit -m "feat: tray icon with MetaForge-style filter menu, open data folder and exit"
```
(`src/overlay.rs` only if `pump()` had to change.)

---

### Task 7: Map key trigger and blind detection

Spec section: "Map-open detection: key trigger and blind matching".

**Files:**
- Modify: `src/config.rs`, `src/detector.rs`, `src/overlay.rs`, `src/app.rs`, `Cargo.toml` (windows feature `Win32_UI_Input` and, if needed, `Win32_UI_Input_KeyboardAndMouse`), `Cargo.lock`, `README.md`, `CHANGELOG.md`
- Create: `src/mapkeys.rs` (key-name parsing + burst timing, pure and testable); register in `src/lib.rs`

**Interfaces:**
- Config: `pub blind_detect: bool` (default `true`), `pub map_keys: Vec<String>` (default `vec!["M".into()]`), `detect_interval_ms_closed` default `1000`. All `#[serde(default)]`-compatible: an old config.toml without these fields loads.
- `mapkeys::parse_key(name: &str) -> Option<u16>` (virtual-key code; `A`–`Z`, `0`–`9`, `F1`–`F24`, `Tab`, `Escape`/`Esc`, `Space`; case-insensitive, trimmed).
- `mapkeys::Burst` — `fn trigger(&mut self, now: Instant)`, `fn active(&self, now: Instant) -> bool` (true for 2 s after the last trigger), `pub const BURST: Duration = 2 s`, `pub const BURST_MIN_INTERVAL_MS: u64 = 150`.
- `Detector::detect(&mut self, screen, regions_px, blind: bool) -> Detection`: tab matches → unchanged behaviour (Found/Unknown). Tab doesn't match → if `!blind` return `Closed` (old behaviour); else run the same scan; Found → `Found`, nothing → `Closed` (never `Unknown`). `last` handling as today.
- Overlay: `Overlay::register_raw_keyboard(&self) -> anyhow::Result<()>` (RAWINPUTDEVICE usage page 1 / usage 6, `RIDEV_INPUTSINK`, target = overlay hwnd); wndproc handles `WM_INPUT`: `GetRawInputData` → keyboard key-down (`WM_KEYDOWN`/`WM_SYSKEYDOWN` in `RAWKEYBOARD.Message`) whose `VKey` is in the configured set → set a process-wide flag. Expose `Overlay::take_key_trigger(&self) -> bool` (swap the flag false). The configured VK set is stored before registration (e.g. a `static` `OnceLock<Vec<u16>>`/`Mutex` set by `register_raw_keyboard(vks: &[u16])` — implementer's choice, keep it simple). Always call `DefWindowProcW` for `WM_INPUT` (required for cleanup). Never consume or alter input.
- App: parse `cfg.map_keys` (warn per unknown name); if any valid, register (warn on error). Each loop: `if overlay.take_key_trigger() { burst.trigger(now); next = now; }`. Interval selection: if `burst.active(now)` and no map is shown → `max(cfg.detect_interval_ms_open, BURST_MIN_INTERVAL_MS)`; otherwise the existing logic. Pass `cfg.blind_detect` to `detect`.

- [ ] **Step 1: Failing tests**
  - `mapkeys`: `parse_key("m") == Some(0x4D)`, `parse_key(" F12 ") == Some(0x7B)`, `parse_key("esc") == Some(0x1B)`, `parse_key("tab") == Some(0x09)`, `parse_key("5") == Some(0x35)`, `parse_key("space") == Some(0x20)`, `parse_key("F25") == None`, `parse_key("ctrl+M") == None`, `parse_key("") == None`; `Burst` inactive by default, active right after `trigger(t)`, active at `t + 1.9 s`, inactive at `t + 2.1 s`, re-trigger extends.
  - `detector`: on a closed-map image (a fixture with the tab area blanked to black — make it in the test by painting the tab rect of `dam_mid.png` black) `detect(.., blind=false) == Closed` and `detect(.., blind=true)` is `Found` for map `dam`; on a pure-noise / black 1920×1080 image `detect(.., blind=true) == Closed`. Data-dependent tests use the existing `skip_without_data()`-style guard used in this module/tests.
  - `config`: an old TOML without `blind_detect`/`map_keys` deserializes with `blind_detect == true`, `map_keys == ["M"]`.
- [ ] **Step 2: Run** → compile errors.
- [ ] **Step 3: Implement** as in Interfaces. Update existing `detect` call sites (app, tests, examples, bins).
- [ ] **Step 4: Verify** full `cargo test --release`, clippy `-D warnings --locked`, fmt; smoke run the exe from the repo root for a few seconds: log shows raw-input registration OK (add an `info!` line `map keys: [...]`), no warnings; kill it. README: "How it works" — map is recognised by matching even without the tab; pressing the map key (default M, `map_keys` in config) makes it appear immediately; config table rows for `blind_detect`, `map_keys`, new closed interval. CHANGELOG Unreleased: entry.
- [ ] **Step 5: Commit** `feat: map key trigger (raw input) and tab-independent map detection`

---

### Task 8: Mouse map keys and tray data download

Spec section: "Mouse buttons as map keys; data download from the tray".

**Files:** `src/mapkeys.rs`, `src/overlay.rs`, `src/fetch.rs`, `src/bin/arc-overlay-data.rs`, `src/bin/arc-overlay.rs`, `src/app.rs`, `src/tray.rs`, `src/detector.rs` (empty detector), `Cargo.toml` (windows features if needed), `README.md`, `CHANGELOG.md`.

**Interfaces:**
- `mapkeys::parse_key`: add `mouse4`/`mouseback`/`xbutton1` → `0x05`, `mouse5`/`mouseforward`/`xbutton2` → `0x06`; `pub fn is_mouse_vk(vk: u16) -> bool`.
- Overlay raw input: register the mouse device only when a mouse VK is configured; in `WM_INPUT` handle `RIM_TYPEMOUSE` with `usButtonFlags & RI_MOUSE_BUTTON_4_DOWN/5_DOWN`. Keep keyboard behaviour unchanged.
- `fetch::fetch_all(root: &Path, src: &dyn TileSource, force: bool, progress: &mut dyn FnMut(&str, usize, usize)) -> FetchAllStats` with `pub struct FetchAllStats { pub maps_updated: usize, pub maps_skipped: usize, pub maps_failed: usize, pub icons: IconStats }` and `fn changed(&self) -> bool` (maps_updated > 0 || icons.downloaded > 0). `fetch_map` returns `anyhow::Result<bool>` (true = written, false = skipped < 24 h). CLI `--all` uses `fetch_all`.
- `Detector::empty()` (no maps; `detect` → `Closed`); `Detector::load` returning the "no map data" error is handled in `app::run` by falling back to `Detector::empty()` + warn + auto-start download.
- Tray: `TrayAction::UpdateData` (menu id `update-data`), `Tray::set_updating(&self, bool)` (disable/enable + label). App: background `std::thread` running `fetch_all` with `HttpTileSource`; progress and result sent over an `mpsc` channel polled each loop iteration; at most one download at a time. On `changed()` → set a `relaunch` flag, break the loop, save config, drop overlay/tray/hotkeys/capturer, then `std::process::Command::new(current_exe).current_dir(exe_dir).spawn()`; `run` returns Ok.
- `bin/arc-overlay.rs`: base dir rule per spec (exe dir unless it lacks `data/` and the cwd has one).

- [ ] **Step 1: Failing tests:** `parse_key` mouse names (incl. case/aliases) and `is_mouse_vk`; `fetch_all` with a fake `TileSource` (progress called once per map with increasing index and total = map count; stats: one map fails, others written; second run within 24 h → all skipped, `changed() == false` when icons also exist); `fetch_map` returns `Ok(false)` when skipped; `Detector::empty().detect(..) == Closed`; tray `menu_id`/`parse_menu_id` round trip for `UpdateData`; base-dir selection as a pure function `fn pick_base(exe_dir, cwd, exists: impl Fn(&Path)->bool) -> PathBuf`.
- [ ] **Step 2: Run** → compile errors.
- [ ] **Step 3: Implement** per Interfaces.
- [ ] **Step 4: Verify** full tests, clippy `-D warnings --locked`, fmt. Smoke runs: (a) normal start from repo root (data present) — no warnings, then kill; (b) copy the built `arc-overlay.exe` alone into an empty temp dir and start it there: the log (in that dir) shows the no-data warning and download progress starting; kill it after it has downloaded at least one map (or ~60 s) and remove the temp dir. README (tray menu, first run downloads data automatically, mouse keys in `map_keys`) and CHANGELOG (Unreleased).
- [ ] **Step 5: Commit** `feat: mouse buttons as map keys; update map data from the tray; first run downloads data`
