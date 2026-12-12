//! Marker search in the settings window.

/// Case-insensitive substring match; the query is trimmed, an empty query matches everything.
pub fn matches(name: &str, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    q.is_empty() || name.to_lowercase().contains(&q)
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn matching() {
        assert!(matches("Weapon Case", ""));
        assert!(matches("Weapon Case", "  case "));
        assert!(matches("Weapon Case", "WEAP"));
        assert!(!matches("Weapon Case", "ammo"));
        assert!(matches("Ящик", "ящ"));
    }
}
