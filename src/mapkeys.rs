//! Map-key names and the detection burst that a key press starts. Pure and testable; the
//! Raw Input plumbing lives in `overlay.rs`.
use std::time::{Duration, Instant};

/// How long detection runs at the fast cadence after a map-key press.
pub const BURST: Duration = Duration::from_secs(2);
/// Lower bound for the burst cadence, whatever `detect_interval_ms_open` says.
pub const BURST_MIN_INTERVAL_MS: u64 = 150;

/// Virtual-key code for a key name: `A`-`Z`, `0`-`9`, `F1`-`F24`, `Tab`, `Escape`/`Esc`,
/// `Space` (case-insensitive, surrounding whitespace ignored).
pub fn parse_key(name: &str) -> Option<u16> {
    let n = name.trim().to_ascii_uppercase();
    match n.as_str() {
        "TAB" => return Some(0x09),
        "ESCAPE" | "ESC" => return Some(0x1B),
        "SPACE" => return Some(0x20),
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
