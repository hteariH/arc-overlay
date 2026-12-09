use crate::{
    config::{Config, Glyph},
    geom::Rect,
    project::MapView,
    text::Text,
};
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};

pub struct Frame<'a> {
    pub points: &'a [(f32, f32, usize)],
    pub view: Option<&'a MapView>,
    pub viewport: Rect,
    pub debug: Option<String>,
    pub hint: Option<String>,
}

pub fn parse_color(hex: &str) -> Color {
    let v = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0xffffff);
    Color::from_rgba8((v >> 16) as u8, (v >> 8) as u8, v as u8, 255)
}

fn glyph_path(g: Glyph, x: f32, y: f32, r: f32) -> Option<tiny_skia::Path> {
    let mut pb = PathBuilder::new();
    match g {
        Glyph::Circle => pb.push_circle(x, y, r),
        Glyph::Square => pb.push_rect(tiny_skia::Rect::from_xywh(x - r, y - r, 2.0 * r, 2.0 * r)?),
        Glyph::Diamond => {
            pb.move_to(x, y - r * 1.3);
            pb.line_to(x + r * 1.3, y);
            pb.line_to(x, y + r * 1.3);
            pb.line_to(x - r * 1.3, y);
            pb.close();
        }
        Glyph::Triangle => {
            pb.move_to(x, y - r * 1.2);
            pb.line_to(x + r * 1.1, y + r * 0.8);
            pb.line_to(x - r * 1.1, y + r * 0.8);
            pb.close();
        }
    }
    pb.finish()
}

pub fn draw(pm: &mut Pixmap, cfg: &Config, f: &Frame, text: Option<&Text>) {
    pm.fill(Color::TRANSPARENT);
    let k = pm.height() as f32 / 2160.0;
    let r = (7.0 * k).max(3.0);
    let outline = Stroke {
        width: (2.0 * k).max(1.0),
        ..Stroke::default()
    };
    let mut dark = Paint::default();
    dark.set_color_rgba8(0, 0, 0, 220);
    dark.anti_alias = true;
    for &(x, y, g) in f.points {
        let Some(group) = cfg.groups.get(g) else {
            continue;
        };
        let Some(path) = glyph_path(group.glyph, x, y, r) else {
            continue;
        };
        let mut paint = Paint::default();
        paint.set_color(parse_color(&group.color));
        paint.anti_alias = true;
        pm.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
        pm.stroke_path(&path, &dark, &outline, Transform::identity(), None);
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
    use crate::{config::Config, geom::Rect};
    #[test]
    fn draws_glyph_pixels_and_clears() {
        let cfg = Config::default();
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
        draw(&mut pm, &cfg, &frame, None);
        assert!(
            pm.pixel(100, 100).unwrap().alpha() > 200,
            "glyph centre opaque"
        );
        assert_eq!(
            pm.pixel(300, 50).unwrap().alpha(),
            0,
            "background transparent"
        );
        let empty = Frame {
            points: &[],
            ..frame
        };
        draw(&mut pm, &cfg, &empty, None);
        assert_eq!(pm.pixel(100, 100).unwrap().alpha(), 0, "cleared");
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
    fn draws_all_glyph_variants_and_skips_invalid_group() {
        let cfg = Config::default();
        let mut pm = tiny_skia::Pixmap::new(400, 300).unwrap();
        // Default groups: 0=Diamond, 1=Circle, 2=Triangle, 3=Square; 99=out-of-bounds
        let pts = [
            (50.0, 50.0, 0),
            (100.0, 50.0, 1),
            (150.0, 50.0, 2),
            (200.0, 50.0, 3),
            (250.0, 50.0, 99),
        ];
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
        draw(&mut pm, &cfg, &frame, None);
        for x in [50u32, 100, 150, 200] {
            assert!(
                pm.pixel(x, 50).unwrap().alpha() > 200,
                "glyph at x={x} should be opaque"
            );
        }
        assert_eq!(
            pm.pixel(250, 50).unwrap().alpha(),
            0,
            "invalid group index ignored"
        );
    }
    #[test]
    fn draws_debug_viewport_border_and_optional_text() {
        let cfg = Config::default();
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
        draw(&mut pm, &cfg, &frame, Text::load().as_ref());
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
