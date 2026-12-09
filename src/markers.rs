use serde::Deserialize;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Marker {
    pub id: String,
    pub lat: f64,
    pub lng: f64,
    pub category: String,
    pub subcategory: String,
    #[serde(rename = "behindLockedDoor", default)]
    pub behind_locked_door: bool,
    #[serde(rename = "instanceName", default)]
    pub instance_name: Option<String>,
}

#[derive(Deserialize)]
struct Payload {
    #[serde(rename = "allData")]
    all_data: Vec<Marker>,
}

pub fn parse_markers(json: &str) -> anyhow::Result<Vec<Marker>> {
    Ok(serde_json::from_str::<Payload>(json)?.all_data)
}

pub fn load_markers(path: &Path) -> anyhow::Result<Vec<Marker>> {
    use anyhow::Context;
    let json =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    parse_markers(&json).with_context(|| format!("parsing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_metaforge_payload() {
        let json = r#"{"allData":[{"id":"a","lat":2040.55,"lng":3657.3,"zlayers":1,"mapID":"dam",
          "category":"containers","subcategory":"base_container","instanceName":"Generator",
          "behindLockedDoor":false,"lootAreas":null},
          {"id":"b","lat":1,"lng":2,"mapID":"dam","category":"locations","subcategory":"hatch",
          "instanceName":null,"behindLockedDoor":true}]}"#;
        let m = parse_markers(json).unwrap();
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].instance_name.as_deref(), Some("Generator"));
        assert!(m[1].behind_locked_door);
    }
    #[test]
    fn load_error_names_the_file() {
        let p = std::env::temp_dir()
            .join("arcov-no-such-dir")
            .join("markers.json");
        let e = format!("{:#}", load_markers(&p).unwrap_err());
        assert!(e.contains(&p.display().to_string()), "{e}");
    }
}
