use crate::{catalog::EntryId, geom::Rect, project::MapView, sprites::Sprites, text::Text};
use tiny_skia::{Color, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform};

pub struct Frame<'a> {
    pub points: &'a [(f32, f32, EntryId)],
    pub view: Option<&'a MapView>,
    pub viewport: Rect,
    pub debug: Option<String>,
    pub hint: Option<String>,
}

pub fn parse_color(hex: &str) -> Color {
    let v = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0xffffff);
    Color::from_rgba8((v >> 16) as u8, (v >> 8) as u8, v as u8, 255)
}

pub fn draw(pm: &mut Pixmap, sprites: &Sprites, f: &Frame, text: Option<&Text>) {
    pm.fill(Color::TRANSPARENT);
    let k = pm.height() as f32 / 2160.0;
    for &(x, y, id) in f.points {
        let Some(sp) = sprites.get(id) else {
            continue;
        };
        pm.draw_pixmap(
            (x - sp.anchor.0).round() as i32,
            (y - sp.anchor.1).round() as i32,
            sp.pix.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
    }
    let fs = (22.0 * k).max(11.0);
    if let Some(t) = text {
        if !f.points.is_empty() {
            t.draw(
                pm,
                "data: metaforge.app",
                f.viewport.x1 as f32 - 260.0 * k,
                f.viewport.y1 as f32 - 10.0 * k,
                fs,
                [230, 230, 230, 200],
            );
        }
        if let Some(h) = &f.hint {
            t.draw(
                pm,
                h,
                f.viewport.x0 as f32 + 560.0 * k,
                f.viewport.y1 as f32 - 10.0 * k,
                fs,
                [255, 200, 0, 230],
            );
        }
        if let Some(d) = &f.debug {
            t.draw(pm, d, 20.0 * k, 40.0 * k, fs, [0, 255, 120, 255]);
        }
    }
    if f.debug.is_some() {
        let vr = f.viewport;
        if let Some(rect) =
            tiny_skia::Rect::from_ltrb(vr.x0 as f32, vr.y0 as f32, vr.x1 as f32, vr.y1 as f32)
        {
            let mut green = Paint::default();
            green.set_color_rgba8(0, 255, 120, 255);
            pm.stroke_path(
                &PathBuilder::from_rect(rect),
                &green,
                &Stroke {
                    width: 2.0,
                    ..Stroke::default()
                },
                Transform::identity(),
                None,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        catalog::{Catalog, Legend},
        geom::Rect,
        markers::Marker,
    };
    fn sprites() -> Sprites {
        let m = Marker {
            id: "x".into(),
            lat: 0.0,
            lng: 0.0,
            category: "containers".into(),
            subcategory: "weapon_case".into(),
            behind_locked_door: false,
            instance_name: None,
        };
        let legend = Legend::build(&Catalog::embedded(), [&m]);
        Sprites::build(&legend, std::path::Path::new("no-such-icons-dir"), 30.0)
    }
    #[test]
    fn draws_sprite_at_anchor_and_clears() {
        let sprites = sprites();
        let sp = sprites.get(0).unwrap();
        let mut pm = tiny_skia::Pixmap::new(400, 300).unwrap();
        let pts = [(100.0f32, 100.0f32, 0usize)];
        let frame = Frame {
            points: &pts,
            view: None,
            viewport: Rect {
                x0: 0.0,
                y0: 0.0,
                x1: 400.0,
                y1: 300.0,
            },
            debug: None,
            hint: None,
        };
        draw(&mut pm, &sprites, &frame, None);
        let (ox, oy) = (
            (100.0 - sp.anchor.0).round() as u32,
            (100.0 - sp.anchor.1).round() as u32,
        );
        let mut opaque = 0;
        for y in 0..sp.pix.height() {
            for x in 0..sp.pix.width() {
                let a = sp.pix.pixel(x, y).unwrap().alpha();
                if a == 255 {
                    opaque += 1;
                    assert_eq!(pm.pixel(ox + x, oy + y).unwrap().alpha(), 255);
                }
            }
        }
        assert!(opaque > 0, "sprite has opaque pixels");
        assert_eq!(
            pm.pixel(300, 50).unwrap().alpha(),
            0,
            "background transparent"
        );
        let empty = Frame {
            points: &[],
            ..frame
        };
        draw(&mut pm, &sprites, &empty, None);
        assert!(pm.pixels().iter().all(|p| p.alpha() == 0), "cleared");
    }
    #[test]
    fn parses_colors() {
        let c = parse_color("#ff8000");
        assert!(
            (c.red() - 1.0).abs() < 1e-6
                && (c.green() - 128.0 / 255.0).abs() < 1e-3
                && c.blue() == 0.0
        );
        let fallback = parse_color("not-a-hex");
        assert_eq!(fallback, Color::WHITE);
    }
    #[test]
    fn skips_unknown_entry_ids() {
        let sprites = sprites();
        let mut pm = tiny_skia::Pixmap::new(400, 300).unwrap();
        let pts = [(250.0, 150.0, 99usize)];
        let frame = Frame {
            points: &pts,
            view: None,
            viewport: Rect {
                x0: 10.0,
                y0: 10.0,
                x1: 390.0,
                y1: 290.0,
            },
            debug: None,
            hint: None,
        };
        draw(&mut pm, &sprites, &frame, None);
        assert!(pm.pixels().iter().all(|p| p.alpha() == 0));
    }
    #[test]
    fn draws_debug_viewport_border_and_optional_text() {
        let sprites = sprites();
        let mut pm = tiny_skia::Pixmap::new(400, 300).unwrap();
        let vp = Rect {
            x0: 20.0,
            y0: 30.0,
            x1: 380.0,
            y1: 270.0,
        };
        let frame = Frame {
            points: &[],
            view: None,
            viewport: vp,
            debug: Some("dam votes=10 s=1.000".into()),
            hint: Some("hint".into()),
        };
        draw(&mut pm, &sprites, &frame, Text::load().as_ref());
        // Top border of debug viewport rectangle at (200, 30) should be green
        let p = pm.pixel(200, 30).unwrap();
        assert!(
            p.green() > 200 && p.alpha() > 200,
            "debug viewport border should be green, got {p:?}"
        );
        // Credit text must not be drawn when points is empty (check bottom-right region inside viewport)
        let credit_px = (260..375u32)
            .flat_map(|x| (250..268u32).map(move |y| (x, y)))
            .filter(|&(x, y)| pm.pixel(x, y).unwrap().alpha() > 0)
            .count();
        assert_eq!(
            credit_px, 0,
            "credit text should not render when points is empty"
        );
    }
}
