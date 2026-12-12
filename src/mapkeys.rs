//! Map-key names and the detection burst that a key press starts. Pure and testable; the
//! Raw Input plumbing lives in `overlay.rs`.
use std::time::{Duration, Instant};

/// How long detection runs at the fast cadence after a map-key press.
pub const BURST: Duration = Duration::from_secs(2);
/// Lower bound for the burst cadence, whatever `detect_interval_ms_open` says.
pub const BURST_MIN_INTERVAL_MS: u64 = 150;

/// Virtual-key codes of the mouse side buttons (Mouse4 = back, Mouse5 = forward).
pub const VK_XBUTTON1: u16 = 0x05;
pub const VK_XBUTTON2: u16 = 0x06;

/// Whether `vk` is a mouse button rather than a keyboard key.
pub fn is_mouse_vk(vk: u16) -> bool {
    vk == VK_XBUTTON1 || vk == VK_XBUTTON2
}

/// Virtual-key code for a key name: `A`-`Z`, `0`-`9`, `F1`-`F24`, `Tab`, `Escape`/`Esc`,
/// `Space`, `Mouse4`/`MouseBack`/`XButton1`, `Mouse5`/`MouseForward`/`XButton2`
/// (case-insensitive, surrounding whitespace ignored).
pub fn parse_key(name: &str) -> Option<u16> {
    let n = name.trim().to_ascii_uppercase();
    match n.as_str() {
        "TAB" => return Some(0x09),
        "ESCAPE" | "ESC" => return Some(0x1B),
        "SPACE" => return Some(0x20),
        "MOUSE4" | "MOUSEBACK" | "XBUTTON1" => return Some(VK_XBUTTON1),
        "MOUSE5" | "MOUSEFORWARD" | "XBUTTON2" => return Some(VK_XBUTTON2),
        _ => {}
    }
    let b = n.as_bytes();
    if b.len() == 1 && (b[0].is_ascii_uppercase() || b[0].is_ascii_digit()) {
        return Some(b[0] as u16);
    }
    if let Some(num) = n.strip_prefix('F')
        && !num.is_empty()
        && num.bytes().all(|c| c.is_ascii_digit())
        && let Ok(k) = num.parse::<u16>()
        && (1..=24).contains(&k)
    {
        return Some(0x70 + k - 1);
    }
    None
}

/// Map-key choices offered in the tray: (canonical name written to config, menu label).
pub const PRESETS: [(&str, &str); 3] = [
    ("M", "M"),
    ("Mouse4", "Mouse back (Mouse4)"),
    ("Mouse5", "Mouse forward (Mouse5)"),
];

/// Whether `keys` contains `canonical` (compared by virtual-key code, so aliases count).
pub fn has_key(keys: &[String], canonical: &str) -> bool {
    let Some(vk) = parse_key(canonical) else {
        return false;
    };
    keys.iter().any(|k| parse_key(k) == Some(vk))
}

/// `keys` with `canonical` switched on or off. Off removes every alias of that key; on appends
/// the canonical name unless already present. Other entries (even unparseable ones) are kept; an unparseable `canonical` is
/// removed by case-insensitive name.
pub fn toggle_key(keys: &[String], canonical: &str, on: bool) -> Vec<String> {
    let Some(vk) = parse_key(canonical) else {
        if on {
            return keys.to_vec();
        }
        // Hand-typed name that does not parse: remove the entries spelled the same.
        let name = canonical.trim();
        return keys
            .iter()
            .filter(|k| !k.trim().eq_ignore_ascii_case(name))
            .cloned()
            .collect();
    };
    let mut out: Vec<String> = keys
        .iter()
        .filter(|k| on || parse_key(k) != Some(vk))
        .cloned()
        .collect();
    if on && !has_key(&out, canonical) {
        out.push(canonical.to_string());
    }
    out
}

/// Whether the detector may run feature matching without the tab template matching: only while
/// a key burst is active or a map is already shown (tracking is cheap), and only if enabled.
pub fn blind_allowed(enabled: bool, burst_active: bool, map_shown: bool) -> bool {
    enabled && (burst_active || map_shown)
}

/// Per-key down state, to turn auto-repeated key-downs into a single trigger.
#[derive(Debug, Default)]
pub struct KeyState {
    down: Vec<u16>,
}

impl KeyState {
    pub const fn new() -> KeyState {
        KeyState { down: Vec::new() }
    }

    /// Records a key event; true only for a down transition (not auto-repeat).
    pub fn event(&mut self, vk: u16, down: bool) -> bool {
        let pos = self.down.iter().position(|&k| k == vk);
        match (down, pos) {
            (true, None) => {
                self.down.push(vk);
                true
            }
            (false, Some(i)) => {
                self.down.swap_remove(i);
                false
            }
            _ => false,
        }
    }

    /// Forgets the down state of every key not in `keep`.
    pub fn retain(&mut self, keep: &[u16]) {
        self.down.retain(|k| keep.contains(k));
    }
}

#[derive(Debug, Default)]
pub struct Burst {
    last: Option<Instant>,
}

impl Burst {
    pub fn trigger(&mut self, now: Instant) {
        self.last = Some(now);
    }

    pub fn active(&self, now: Instant) -> bool {
        self.last
            .is_some_and(|t| now.saturating_duration_since(t) < BURST)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_names() {
        assert_eq!(parse_key("m"), Some(0x4D));
        assert_eq!(parse_key(" F12 "), Some(0x7B));
        assert_eq!(parse_key("F24"), Some(0x87));
        assert_eq!(parse_key("esc"), Some(0x1B));
        assert_eq!(parse_key("Escape"), Some(0x1B));
        assert_eq!(parse_key("tab"), Some(0x09));
        assert_eq!(parse_key("5"), Some(0x35));
        assert_eq!(parse_key("space"), Some(0x20));
        assert_eq!(parse_key("F25"), None);
        assert_eq!(parse_key("F0"), None);
        assert_eq!(parse_key("ctrl+M"), None);
        assert_eq!(parse_key(""), None);
    }

    #[test]
    fn parses_mouse_buttons() {
        for n in ["mouse4", "Mouse4", " MouseBack ", "xbutton1"] {
            assert_eq!(parse_key(n), Some(0x05), "{n}");
        }
        for n in ["MOUSE5", "mouseforward", "XButton2"] {
            assert_eq!(parse_key(n), Some(0x06), "{n}");
        }
        assert_eq!(parse_key("mouse3"), None);
        assert!(is_mouse_vk(0x05) && is_mouse_vk(0x06));
        assert!(!is_mouse_vk(0x4D) && !is_mouse_vk(0x07));
    }

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn toggle_adds_canonical_once() {
        assert_eq!(toggle_key(&v(&["M"]), "Mouse4", true), v(&["M", "Mouse4"]));
        assert_eq!(toggle_key(&v(&[]), "M", true), v(&["M"]));
        assert_eq!(toggle_key(&v(&["m"]), "M", true), v(&["m"]));
        assert_eq!(
            toggle_key(&v(&["MouseBack"]), "Mouse4", true),
            v(&["MouseBack"])
        );
    }

    #[test]
    fn toggle_removes_all_aliases_and_keeps_others() {
        assert_eq!(
            toggle_key(&v(&["F9", "mouseback", "M", "XButton1"]), "Mouse4", false),
            v(&["F9", "M"])
        );
        assert_eq!(toggle_key(&v(&["M"]), "M", false), v(&[]));
        assert_eq!(toggle_key(&v(&["bogus", "M"]), "M", false), v(&["bogus"]));
        assert_eq!(toggle_key(&v(&["bogus"]), "Mouse5", false), v(&["bogus"]));
    }

    #[test]
    fn toggle_off_removes_unparseable_entry_by_name() {
        assert_eq!(toggle_key(&v(&["M", " Ctrl "]), "ctrl", false), v(&["M"]));
        assert_eq!(toggle_key(&v(&["bogus"]), "bogus", false), v(&[]));
        assert_eq!(toggle_key(&v(&["bogus"]), "bogus", true), v(&["bogus"]));
    }

    #[test]
    fn has_key_by_vk() {
        assert!(has_key(&v(&["mouseback"]), "Mouse4"));
        assert!(has_key(&v(&["m"]), "M"));
        assert!(!has_key(&v(&["M"]), "Mouse5"));
        assert!(!has_key(&v(&[]), "M"));
        assert!(PRESETS.iter().all(|(c, _)| parse_key(c).is_some()));
    }

    #[test]
    fn key_state_retain() {
        let mut k = KeyState::default();
        k.event(0x4D, true);
        k.event(0x05, true);
        k.retain(&[0x4D]);
        assert!(!k.event(0x4D, true));
        assert!(k.event(0x05, true));
    }

    #[test]
    fn blind_decision() {
        assert!(!blind_allowed(true, false, false));
        assert!(blind_allowed(true, true, false));
        assert!(blind_allowed(true, false, true));
        assert!(!blind_allowed(false, true, true));
    }

    #[test]
    fn auto_repeat_is_one_trigger() {
        let mut k = KeyState::default();
        assert!(k.event(0x4D, true));
        assert!(!k.event(0x4D, true));
        assert!(!k.event(0x4D, true));
        assert!(!k.event(0x4D, false));
        assert!(k.event(0x4D, true));
    }

    #[test]
    fn burst_window() {
        let t = Instant::now();
        let mut b = Burst::default();
        assert!(!b.active(t));
        b.trigger(t);
        assert!(b.active(t));
        assert!(b.active(t + Duration::from_millis(1900)));
        assert!(!b.active(t + Duration::from_millis(2100)));
        b.trigger(t + Duration::from_millis(1900));
        assert!(b.active(t + Duration::from_millis(3000)));
    }
}
