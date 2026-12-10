use crate::geom::Rect;
use image::{GrayImage, imageops};
use std::path::Path;

pub const TAB_W: u32 = 96;
pub const TAB_H: u32 = 48;
const THRESHOLD: f64 = 28.0;
static TEMPLATE_PNG: &[u8] = include_bytes!("../assets/map_tab.png");

pub fn tab_patch(screen: &GrayImage, tab_px: &Rect) -> GrayImage {
    let (x0, y0) = (tab_px.x0.max(0.0), tab_px.y0.max(0.0));
    let (x, y) = (x0 as u32, y0 as u32);
    let w = ((tab_px.x1 - x0).max(0.0) as u32).min(screen.width().saturating_sub(x));
    let h = ((tab_px.y1 - y0).max(0.0) as u32).min(screen.height().saturating_sub(y));
    if w == 0 || h == 0 {
        return GrayImage::new(TAB_W, TAB_H);
    }
    let crop = imageops::crop_imm(screen, x, y, w, h).to_image();
    imageops::resize(&crop, TAB_W, TAB_H, imageops::FilterType::Triangle)
}

fn template() -> &'static GrayImage {
    static T: std::sync::OnceLock<GrayImage> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let img = image::load_from_memory(TEMPLATE_PNG)
            .expect("embedded map_tab.png")
            .to_luma8();
        assert_eq!(
            img.dimensions(),
            (TAB_W, TAB_H),
            "embedded map_tab.png must be {TAB_W}x{TAB_H}"
        );
        img
    })
}

fn mean_diff(screen: &GrayImage, tab_px: &Rect) -> f64 {
    patch_diff(&tab_patch(screen, tab_px), template())
}

fn patch_diff(p: &GrayImage, t: &GrayImage) -> f64 {
    let sum: u64 = p
        .pixels()
        .zip(t.pixels())
        .map(|(a, b)| (a.0[0] as i32 - b.0[0] as i32).unsigned_abs() as u64)
        .sum();
    sum as f64 / (TAB_W * TAB_H) as f64
}

pub fn is_map_open(screen: &GrayImage, tab_px: &Rect) -> bool {
    mean_diff(screen, tab_px) < THRESHOLD
}

/// Like `is_map_open`, but a `learned` template (see `save_learned`) also counts.
pub fn is_map_open_with(screen: &GrayImage, tab_px: &Rect, learned: Option<&GrayImage>) -> bool {
    let p = tab_patch(screen, tab_px);
    patch_diff(&p, template()) < THRESHOLD || learned.is_some_and(|l| patch_diff(&p, l) < THRESHOLD)
}

/// True when the whole tab rect lies inside the screen (a clipped patch is not worth learning).
pub fn tab_inside(screen: &GrayImage, tab_px: &Rect) -> bool {
    tab_px.x0 >= 0.0
        && tab_px.y0 >= 0.0
        && tab_px.x1 > tab_px.x0
        && tab_px.y1 > tab_px.y0
        && tab_px.x1 <= screen.width() as f64
        && tab_px.y1 <= screen.height() as f64
}

/// Loads a learned tab template; `None` if absent, unreadable or not `TAB_W`x`TAB_H`.
pub fn load_learned(path: &Path) -> Option<GrayImage> {
    let img = image::open(path).ok()?.to_luma8();
    (img.dimensions() == (TAB_W, TAB_H)).then_some(img)
}

/// Atomic save (temp file + rename).
pub fn save_learned(patch: &GrayImage, path: &Path) -> anyhow::Result<()> {
    let tmp = path.with_extension("png.tmp");
    patch.save_with_format(&tmp, image::ImageFormat::Png)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn load(name: &str) -> (image::GrayImage, Rect) {
        let img = image::open(format!("tests/fixtures/{name}"))
            .unwrap()
            .to_luma8();
        let (w, h) = img.dimensions();
        (
            img,
            Config::default().regions.tab.scaled(w as f64, h as f64),
        )
    }

    /// Run once: `cargo test --lib mapopen::tests::make_template -- --ignored`
    #[test]
    #[ignore]
    fn make_template() {
        let (img, tab) = load("dam_mid.png");
        tab_patch(&img, &tab).save("assets/map_tab.png").unwrap();
    }

    #[test]
    fn open_on_all_map_fixtures() {
        for f in ["dam_far.png", "dam_mid.png", "dam_near.png"] {
            let (img, tab) = load(f);
            assert!(
                is_map_open(&img, &tab),
                "{f} (diff={:.2})",
                mean_diff(&img, &tab)
            );
        }
    }

    #[test]
    fn closed_on_other_tabs_and_blank() {
        let (img, tab) = load("dam_mid.png");
        // The un-highlighted "INVENTORY" / "LOGBOOK" labels in the same bar must not match.
        let inventory = Rect {
            x0: tab.x0 - 290.0,
            x1: tab.x1 - 290.0,
            ..tab
        };
        let logbook = Rect {
            x0: tab.x0 + 110.0,
            x1: tab.x1 + 110.0,
            ..tab
        };
        assert!(
            !is_map_open(&img, &inventory),
            "inventory (diff={:.2})",
            mean_diff(&img, &inventory)
        );
        assert!(
            !is_map_open(&img, &logbook),
            "logbook (diff={:.2})",
            mean_diff(&img, &logbook)
        );
        let black = image::GrayImage::new(2000, 1125);
        assert!(
            !is_map_open(&black, &tab),
            "black (diff={:.2})",
            mean_diff(&black, &tab)
        );
    }

    #[test]
    fn learned_template_matches_and_roundtrips() {
        let (img, tab) = load("dam_mid.png");
        // A "foreign" screen: the tab area is a flat mid-grey that the embedded template rejects.
        let mut foreign = img.clone();
        for y in tab.y0 as u32..tab.y1 as u32 {
            for x in tab.x0 as u32..tab.x1 as u32 {
                foreign.put_pixel(x, y, image::Luma([200]));
            }
        }
        assert!(!is_map_open(&foreign, &tab));
        assert!(!is_map_open_with(&foreign, &tab, None));
        let learned = tab_patch(&foreign, &tab);
        assert!(is_map_open_with(&foreign, &tab, Some(&learned)));
        assert!(!is_map_open_with(
            &image::GrayImage::new(2000, 1125),
            &tab,
            Some(&learned)
        ));
        let dir = std::env::temp_dir().join(format!("arcov-learn-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("map_tab_learned.png");
        save_learned(&learned, &p).unwrap();
        assert_eq!(load_learned(&p), Some(learned));
        assert_eq!(load_learned(&dir.join("nope.png")), None);
        assert!(tab_inside(&img, &tab));
        assert!(!tab_inside(&image::GrayImage::new(100, 100), &tab));
    }

    #[test]
    fn degenerate_tab_rects_return_false_without_panicking() {
        let screen = image::GrayImage::new(200, 100);
        for r in [
            Rect {
                x0: 300.0,
                y0: 0.0,
                x1: 400.0,
                y1: 50.0,
            },
            Rect {
                x0: -100.0,
                y0: 0.0,
                x1: -10.0,
                y1: 50.0,
            },
            Rect {
                x0: 50.0,
                y0: 50.0,
                x1: 50.0,
                y1: 90.0,
            },
            Rect {
                x0: 80.0,
                y0: 50.0,
                x1: 40.0,
                y1: 90.0,
            },
        ] {
            assert_eq!(tab_patch(&screen, &r).dimensions(), (TAB_W, TAB_H));
            assert!(!is_map_open(&screen, &r));
        }
        let empty = image::GrayImage::new(0, 0);
        let r = Rect {
            x0: 0.0,
            y0: 0.0,
            x1: 96.0,
            y1: 48.0,
        };
        assert_eq!(tab_patch(&empty, &r).dimensions(), (TAB_W, TAB_H));
        assert!(!is_map_open(&empty, &r));
    }
}
