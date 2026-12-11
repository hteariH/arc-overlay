use crate::geom::Rect;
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
    /// Run feature matching even when the MAP tab template does not match.
    pub blind_detect: bool,
    /// Keys (e.g. "M", "Tab", "F3") whose press makes map detection run immediately.
    /// Read passively via Raw Input; empty disables the trigger.
    pub map_keys: Vec<String>,
    pub hotkeys: Hotkeys,
    pub regions: Regions,
    /// Marker size at 2160 px screen height; scaled by `screen_h / 2160`.
    pub marker_size_px: f32,
    pub show: Show,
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
            blind_detect: true,
            map_keys: vec!["M".into()],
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
        }
    }
}

impl Config {
    /// Marker size at 2160 px height, clamped so a typo cannot produce an absurd sprite.
    pub fn marker_size(&self) -> f32 {
        if self.marker_size_px.is_finite() {
            self.marker_size_px.clamp(4.0, 256.0)
        } else {
            30.0
        }
    }

    /// Atomic save: write `config.toml.tmp`, then rename over `path`.
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        use anyhow::Context;
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, toml::to_string_pretty(self)?)
            .with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))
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

/// `config.toml` shared by the overlay and the settings window (separate processes).
/// Rule for both: call `refresh()` before applying a user edit, then edit `cfg`, then `save()`.
pub struct SharedConfig {
    pub cfg: Config,
    path: std::path::PathBuf,
    /// (mtime, length) of the file as last read or written by us.
    stamp: Option<(std::time::SystemTime, u64)>,
    /// The file on disk does not parse: never save over it until it does again.
    broken: bool,
}

impl SharedConfig {
    pub fn load(path: &Path) -> anyhow::Result<SharedConfig> {
        let cfg = Config::load_or_create(path)?;
        Ok(SharedConfig {
            cfg,
            path: path.to_path_buf(),
            stamp: stamp_of(path),
            broken: false,
        })
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    /// Re-reads the file if it changed on disk since we last read or wrote it.
    /// Returns true when `cfg` was replaced by a different value.
    pub fn refresh(&mut self) -> bool {
        let now = stamp_of(&self.path);
        if now == self.stamp {
            return false;
        }
        self.stamp = now;
        if self.stamp.is_none() {
            // Deleted: nothing to protect; the next save() recreates it.
            self.broken = false;
            return false;
        }
        let parsed = std::fs::read_to_string(&self.path)
            .map_err(anyhow::Error::from)
            .and_then(|t| toml::from_str::<Config>(&t).map_err(anyhow::Error::from));
        match parsed {
            Ok(c) => {
                self.broken = false;
                if c != self.cfg {
                    self.cfg = c;
                    return true;
                }
                false
            }
            Err(e) => {
                if !self.broken {
                    log::warn!(
                        "{} changed but does not parse ({e:#}); keeping the previous settings",
                        self.path.display()
                    );
                }
                self.broken = true;
                false
            }
        }
    }
    pub fn save(&mut self) -> anyhow::Result<()> {
        anyhow::ensure!(
            !self.broken,
            "{} does not parse; not overwriting it (fix or delete it)",
            self.path.display()
        );
        self.cfg.save(&self.path)?;
        self.stamp = stamp_of(&self.path);
        Ok(())
    }
}

fn stamp_of(path: &Path) -> Option<(std::time::SystemTime, u64)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn marker_size_is_clamped() {
        let at = |v: f32| Config {
            marker_size_px: v,
            ..Config::default()
        };
        assert_eq!(at(30.0).marker_size(), 30.0);
        assert_eq!(at(1e9).marker_size(), 256.0);
        assert_eq!(at(0.0).marker_size(), 4.0);
        assert_eq!(at(f32::NAN).marker_size(), 30.0);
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
    fn old_config_without_new_fields_gets_defaults() {
        let c: Config = toml::from_str("detect_interval_ms_open = 40\n").unwrap();
        assert!(c.blind_detect);
        assert_eq!(c.map_keys, vec!["M".to_string()]);
        assert_eq!(c.detect_interval_ms_open, 40);
        assert_eq!(c.detect_interval_ms_closed, 500);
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
    fn tmp_cfg(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("arcov-shared-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("config.toml")
    }
    #[test]
    fn shared_config_ignores_own_save_and_sees_external_write() {
        let p = tmp_cfg("echo");
        let mut a = SharedConfig::load(&p).unwrap();
        assert!(!a.refresh(), "fresh load: nothing changed");
        a.cfg.map_keys = vec!["Mouse4".into()];
        a.save().unwrap();
        assert!(!a.refresh(), "own save must not echo back");
        // another process edits the file
        let mut b = SharedConfig::load(&p).unwrap();
        assert_eq!(b.cfg.map_keys, vec!["Mouse4".to_string()]);
        b.cfg.map_keys = vec!["M".into(), "Mouse5".into()];
        b.save().unwrap();
        assert!(a.refresh());
        assert_eq!(a.cfg.map_keys, vec!["M".to_string(), "Mouse5".to_string()]);
        assert!(!a.refresh());
    }
    #[test]
    fn shared_config_does_not_overwrite_a_broken_file() {
        let p = tmp_cfg("broken");
        let mut a = SharedConfig::load(&p).unwrap();
        std::fs::write(&p, "map_keys = [ broken").unwrap();
        assert!(!a.refresh(), "unparsable file is not applied");
        assert!(a.save().is_err(), "must not clobber a hand edit");
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "map_keys = [ broken");
        std::fs::write(&p, "map_keys = [\"Mouse5\"]\n").unwrap();
        assert!(a.refresh());
        assert_eq!(a.cfg.map_keys, vec!["Mouse5".to_string()]);
        a.save().unwrap();
    }
}
