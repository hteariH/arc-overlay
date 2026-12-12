//! egui key/button -> canonical names understood by [`crate::mapkeys::parse_key`].

use eframe::egui::{Key, PointerButton};

/// Canonical config name of a key the map-key setting supports (`A`-`Z`, `0`-`9`, `F1`-`F24`,
/// `Tab`, `Space`); `None` for everything else (including `Escape`, which cancels recording).
pub fn key_name(k: Key) -> Option<&'static str> {
    use Key::*;
    Some(match k {
        A => "A",
        B => "B",
        C => "C",
        D => "D",
        E => "E",
        F => "F",
        G => "G",
        H => "H",
        I => "I",
        J => "J",
        K => "K",
        L => "L",
        M => "M",
        N => "N",
        O => "O",
        P => "P",
        Q => "Q",
        R => "R",
        S => "S",
        T => "T",
        U => "U",
        V => "V",
        W => "W",
        X => "X",
        Y => "Y",
        Z => "Z",
        Num0 => "0",
        Num1 => "1",
        Num2 => "2",
        Num3 => "3",
        Num4 => "4",
        Num5 => "5",
        Num6 => "6",
        Num7 => "7",
        Num8 => "8",
        Num9 => "9",
        F1 => "F1",
        F2 => "F2",
        F3 => "F3",
        F4 => "F4",
        F5 => "F5",
        F6 => "F6",
        F7 => "F7",
        F8 => "F8",
        F9 => "F9",
        F10 => "F10",
        F11 => "F11",
        F12 => "F12",
        F13 => "F13",
        F14 => "F14",
        F15 => "F15",
        F16 => "F16",
        F17 => "F17",
        F18 => "F18",
        F19 => "F19",
        F20 => "F20",
        F21 => "F21",
        F22 => "F22",
        F23 => "F23",
        F24 => "F24",
        Tab => "Tab",
        Space => "Space",
        _ => return None,
    })
}

/// Canonical config name of an extra mouse button; `None` for the main three.
pub fn button_name(b: PointerButton) -> Option<&'static str> {
    match b {
        PointerButton::Extra1 => Some("Mouse4"),
        PointerButton::Extra2 => Some("Mouse5"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mapkeys::parse_key;

    #[test]
    fn supported_keys() {
        assert_eq!(key_name(Key::A), Some("A"));
        assert_eq!(key_name(Key::Z), Some("Z"));
        assert_eq!(key_name(Key::Num0), Some("0"));
        assert_eq!(key_name(Key::Num9), Some("9"));
        assert_eq!(key_name(Key::F1), Some("F1"));
        assert_eq!(key_name(Key::F24), Some("F24"));
        assert_eq!(key_name(Key::Tab), Some("Tab"));
        assert_eq!(key_name(Key::Space), Some("Space"));
    }

    #[test]
    fn unsupported_keys() {
        assert_eq!(key_name(Key::Escape), None);
        assert_eq!(key_name(Key::F25), None);
        assert_eq!(key_name(Key::ArrowUp), None);
    }

    #[test]
    fn buttons() {
        assert_eq!(button_name(PointerButton::Extra1), Some("Mouse4"));
        assert_eq!(button_name(PointerButton::Extra2), Some("Mouse5"));
        assert_eq!(button_name(PointerButton::Primary), None);
        assert_eq!(button_name(PointerButton::Secondary), None);
        assert_eq!(button_name(PointerButton::Middle), None);
    }

    #[test]
    fn names_round_trip_through_parse_key() {
        for &k in Key::ALL {
            if let Some(n) = key_name(k) {
                assert!(parse_key(n).is_some(), "{k:?} -> {n}");
            }
        }
        for b in [PointerButton::Extra1, PointerButton::Extra2] {
            assert!(parse_key(button_name(b).unwrap()).is_some());
        }
    }
}
