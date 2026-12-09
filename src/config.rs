use crate::{geom::Rect, markers::Marker};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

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
    fn default() -> Self {
        Show {
            overlay: true,
            categories: BTreeMap::new(),
            subcategories: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Glyph {
    Circle,
    Square,
    Diamond,
    Triangle,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub name: String,
    pub color: String,
    pub glyph: Glyph,
    pub on: bool,
    pub hotkey: String,
    /// "category/subcategory", "category/*", or "locked" (behindLockedDoor == true).
    pub patterns: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkeys {
    pub toggle_overlay: String,
    pub debug: String,
    /// Category key -> hotkey that toggles the category's master switch.
    pub categories: BTreeMap<String, String>,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Config::default().hotkeys
    }
}

/// All rects are fractions of the screen (0..1), measured on the 16:9 map screen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Regions {
    /// The highlighted "MAP" tab button in the top bar.
    pub tab: Rect,
    /// Where the map image is visible.
    pub viewport: Rect,
    /// Sub-area used for recognition (between the quest panel and the legend).
    pub detect: Rect,
    /// UI panels drawn over the map: no markers here.
    pub panels: Vec<Rect>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub detect_interval_ms_closed: u64,
    pub detect_interval_ms_open: u64,
    pub hotkeys: Hotkeys,
    pub regions: Regions,
    #[serde(rename = "group")]
    pub groups: Vec<Group>,
    /// Marker size at 2160 px screen height; scaled by `screen_h / 2160`.
    pub marker_size_px: f32,
    pub show: Show,
}

fn g(name: &str, color: &str, glyph: Glyph, on: bool, hotkey: &str, patterns: &[&str]) -> Group {
    Group {
        name: name.into(),
        color: color.into(),
        glyph,
        on,
        hotkey: hotkey.into(),
        patterns: patterns.iter().map(|s| s.to_string()).collect(),
    }
}

impl Default for Config {
    fn default() -> Self {
        // Fractions measured on the user's map screenshots (2000×1125 downscale of 3840×2160).
        let r = |x0: f64, y0: f64, x1: f64, y1: f64| Rect {
            x0: x0 / 2000.0,
            y0: y0 / 1125.0,
            x1: x1 / 2000.0,
            y1: y1 / 1125.0,
        };
        Config {
            detect_interval_ms_closed: 500,
            detect_interval_ms_open: 50,
            hotkeys: Hotkeys {
                toggle_overlay: "ctrl+F5".into(),
                debug: "ctrl+F12".into(),
                categories: crate::catalog::MENU_ORDER
                    .iter()
                    .zip([
                        "ctrl+F6", "ctrl+F7", "ctrl+F8", "ctrl+F9", "ctrl+F10", "ctrl+F11",
                    ])
                    .map(|(c, k)| (c.to_string(), k.to_string()))
                    .collect(),
            },
            marker_size_px: 30.0,
            show: Show::default(),
            regions: Regions {
                tab: r(975.0, 24.0, 1063.0, 68.0),
                viewport: r(50.0, 117.0, 1950.0, 1008.0),
                detect: r(540.0, 118.0, 1560.0, 1007.0),
                panels: vec![
                    r(50.0, 117.0, 537.0, 1008.0),
                    r(1568.0, 135.0, 1936.0, 878.0),
                ],
            },
            groups: vec![
                g(
                    "Locked",
                    "#ff3b3b",
                    Glyph::Diamond,
                    true,
                    "ctrl+F7",
                    &["locked", "locations/locked_room", "locations/breach_room"],
                ),
                g(
                    "Loot",
                    "#ffc800",
                    Glyph::Circle,
                    true,
                    "ctrl+F6",
                    &["containers/*"],
                ),
                g(
                    "Quests",
                    "#ff3cff",
                    Glyph::Triangle,
                    true,
                    "ctrl+F8",
                    &["quests/*"],
                ),
                g(
                    "Locations",
                    "#00e5ff",
                    Glyph::Square,
                    true,
                    "ctrl+F9",
                    &["locations/*"],
                ),
                g(
                    "ARC",
                    "#ff7a00",
                    Glyph::Triangle,
                    false,
                    "ctrl+F10",
                    &["arc/*"],
                ),
                g(
                    "Nature",
                    "#5cff5c",
                    Glyph::Circle,
                    false,
                    "ctrl+F11",
                    &["nature/*"],
                ),
                g("Events", "#b0b0ff", Glyph::Square, false, "", &["events/*"]),
            ],
        }
    }
}

fn matches(p: &str, m: &Marker) -> bool {
    if p == "locked" {
        return m.behind_locked_door;
    }
    match p.split_once('/') {
        Some((c, "*")) => c == m.category,
        Some((c, s)) => c == m.category && s == m.subcategory.trim(),
        None => false,
    }
}

impl Config {
    /// Atomic save: write `<path>.tmp`, then rename over `path`.
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        use anyhow::Context;
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, toml::to_string_pretty(self)?)
            .with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))
    }
    /// First group (in config order) with a matching pattern.
    pub fn group_of(&self, m: &Marker) -> Option<usize> {
        self.groups
            .iter()
            .position(|g| g.patterns.iter().any(|p| matches(p, m)))
    }
    pub fn load_or_create(path: &Path) -> anyhow::Result<Config> {
        use anyhow::Context;
        if path.exists() {
            let text = std::fs::read_to_string(path)
                .with_context(|| format!("reading {}", path.display()))?;
            toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))
        } else {
            let c = Config::default();
            std::fs::write(path, toml::to_string_pretty(&c)?)
                .with_context(|| format!("writing default {}", path.display()))?;
            Ok(c)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markers::Marker;
    fn mk(cat: &str, sub: &str, locked: bool) -> Marker {
        Marker {
            id: "x".into(),
            lat: 0.0,
            lng: 0.0,
            category: cat.into(),
            subcategory: sub.into(),
            behind_locked_door: locked,
            instance_name: None,
        }
    }
    #[test]
    fn default_groups_classify_markers() {
        let c = Config::default();
        let name = |m: &Marker| c.group_of(m).map(|i| c.groups[i].name.as_str());
        assert_eq!(name(&mk("containers", "weapon_case", false)), Some("Loot"));
        assert_eq!(name(&mk("containers", "weapon_case", true)), Some("Locked"));
        assert_eq!(name(&mk("locations", "locked_room", false)), Some("Locked"));
        assert_eq!(name(&mk("quests", "espresso", false)), Some("Quests"));
        assert_eq!(
            name(&mk("locations", "extraction", false)),
            Some("Locations")
        );
        assert_eq!(name(&mk("arc", "wasp", false)), Some("ARC"));
        assert_eq!(name(&mk("nature", "moss", false)), Some("Nature"));
        assert_eq!(name(&mk("events", "dig_spot", false)), Some("Events"));
        assert_eq!(name(&mk("weird", "thing", false)), None);
    }
    #[test]
    fn toml_roundtrip_and_load_or_create() {
        let dir = std::env::temp_dir().join(format!("arcov-cfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.toml");
        let _ = std::fs::remove_file(&p);
        let a = Config::load_or_create(&p).unwrap();
        assert!(p.exists());
        let b = Config::load_or_create(&p).unwrap();
        assert_eq!(a, b);
    }
    #[test]
    fn load_error_names_the_file() {
        let dir = std::env::temp_dir().join(format!("arcov-cfg-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.toml");
        std::fs::write(&p, "this is = = not toml").unwrap();
        let e = format!("{:#}", Config::load_or_create(&p).unwrap_err());
        assert!(e.contains(&p.display().to_string()), "{e}");
    }
}
