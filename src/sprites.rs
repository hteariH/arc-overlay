//! One pre-rendered image per legend entry: MetaForge's pin/square shape in the entry colour
//! with MetaForge's icon inside.
use crate::{
    catalog::{EntryId, Legend, Style, Variant},
    render::parse_color,
};
use image::{RgbaImage, imageops::FilterType};
use std::path::Path;
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform};

pub struct Sprite {
    pub pix: Pixmap,
    /// Marker position inside the sprite, in sprite pixels.
    pub anchor: (f32, f32),
}

pub struct Sprites {
    sprites: Vec<Sprite>,
    missing: usize,
}

impl Sprites {
    pub fn build(legend: &Legend, icons_dir: &Path, size: f32) -> Sprites {
        let mut missing = 0;
        let sprites = legend
            .entries
            .iter()
            .map(|e| {
                let icon = e.icon.as_ref().and_then(|p| {
                    let path = icons_dir.join(p);
                    if !path.exists() {
                        return None;
                    }
                    match image::open(&path) {
                        Ok(i) => Some(i.to_rgba8()),
                        Err(err) => {
                            log::warn!("cannot decode icon {}: {err}", path.display());
                            None
                        }
                    }
                });
                if icon.is_none() {
                    missing += 1;
                }
                build_sprite(&e.style, icon.as_ref(), &e.category, size)
            })
            .collect();
        if missing > 0 {
            log::warn!(
                "{missing} marker icons missing in {} — run `arc-overlay-data fetch --icons`",
                icons_dir.display()
            );
        }
        Sprites { sprites, missing }
    }
    pub fn get(&self, id: EntryId) -> Option<&Sprite> {
        self.sprites.get(id)
    }
    pub fn missing_icons(&self) -> usize {
        self.missing
    }
}

pub fn build_sprite(style: &Style, icon: Option<&RgbaImage>, category: &str, size: f32) -> Sprite {
    let s = size.max(4.0);
    let w = (s / 20.0).max(1.0); // outline width
    let p = w + 1.0; // padding so the outline isn't clipped
    // (canvas w, canvas h, shape paths, icon centre, icon box side, anchor)
    let (cw, ch, shapes, icon_c, icon_box, anchor) = match style.variant {
        Variant::Pin => {
            let (cx, cy) = (p + s / 2.0, p + s / 2.0);
            let tip = (cx, p + 1.3 * s);
            let mut circle = PathBuilder::new();
            circle.push_circle(cx, cy, s / 2.0);
            let mut point = PathBuilder::new();
            point.move_to(cx - 0.42 * s, cy + 0.25 * s);
            point.line_to(cx + 0.42 * s, cy + 0.25 * s);
            point.line_to(tip.0, tip.1);
            point.close();
            let shapes: Vec<_> = [circle.finish(), point.finish()]
                .into_iter()
                .flatten()
                .collect();
            (
                s + 2.0 * p,
                1.3 * s + 2.0 * p,
                shapes,
                (cx, cy),
                0.64 * s,
                tip,
            )
        }
        Variant::Square => {
            let c = p + s / 2.0;
            let shapes: Vec<_> = rounded_rect(p, p, s, 0.2 * s).into_iter().collect();
            (s + 2.0 * p, s + 2.0 * p, shapes, (c, c), 0.64 * s, (c, c))
        }
        Variant::None => (s, s, Vec::new(), (s / 2.0, s / 2.0), s, (s / 2.0, s / 2.0)),
    };
    let mut pix =
        Pixmap::new(cw.ceil().max(1.0) as u32, ch.ceil().max(1.0) as u32).expect("non-zero sprite");
    let mut bg = Paint::default();
    bg.set_color(parse_color(&style.bg));
    bg.anti_alias = true;
    let mut dark = Paint::default();
    dark.set_color_rgba8(0, 0, 0, 200);
    dark.anti_alias = true;
    // Stroke every part at double width first, then fill all parts on top: the outer half of the
    // stroke stays visible as the outline and the seam between circle and point is covered.
    let stroke = Stroke {
        width: 2.0 * w,
        line_join: tiny_skia::LineJoin::Round,
        ..Stroke::default()
    };
    for path in &shapes {
        pix.stroke_path(path, &dark, &stroke, Transform::identity(), None);
    }
    for path in &shapes {
        pix.fill_path(path, &bg, FillRule::Winding, Transform::identity(), None);
    }
    let box_px = icon_box.round().max(1.0) as u32;
    match icon.and_then(|i| icon_pixmap(i, box_px, style.tint.as_deref())) {
        Some(ip) => {
            let x = (icon_c.0 - ip.width() as f32 / 2.0).round() as i32;
            let y = (icon_c.1 - ip.height() as f32 / 2.0).round() as i32;
            pix.draw_pixmap(
                x,
                y,
                ip.as_ref(),
                &PixmapPaint::default(),
                Transform::identity(),
                None,
            );
        }
        None => {
            if let Some(path) = fallback_path(category, icon_c.0, icon_c.1, icon_box / 2.0 * 0.8) {
                let mut white = Paint::default();
                white.set_color_rgba8(255, 255, 255, 255);
                white.anti_alias = true;
                pix.fill_path(
                    &path,
                    &white,
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        }
    }
    Sprite { pix, anchor }
}

/// Resize `icon` to fit a `box_px` square (aspect kept), optionally recolour (rgb := tint,
/// alpha kept — MetaForge icons are white glyphs), premultiply.
fn icon_pixmap(icon: &RgbaImage, box_px: u32, tint: Option<&str>) -> Option<Pixmap> {
    let (iw, ih) = icon.dimensions();
    if iw == 0 || ih == 0 {
        return None;
    }
    let k = box_px as f32 / iw.max(ih) as f32;
    let (w, h) = (
        ((iw as f32 * k).round() as u32).max(1),
        ((ih as f32 * k).round() as u32).max(1),
    );
    // Resize in premultiplied space so transparent pixels' rgb cannot bleed into the edges.
    let mut pre = icon.clone();
    for px in pre.pixels_mut() {
        let a = px.0[3] as u32;
        for c in &mut px.0[..3] {
            *c = ((*c as u32 * a + 127) / 255) as u8;
        }
    }
    let small = image::imageops::resize(&pre, w, h, FilterType::Lanczos3);
    let tint = tint.map(parse_color);
    let mut pm = Pixmap::new(w, h)?;
    for (dst, px) in pm.pixels_mut().iter_mut().zip(small.pixels()) {
        let [mut r, mut g, mut b, a] = px.0;
        if let Some(t) = tint {
            let m = |v: f32| (((v * 255.0).round() as u32 * a as u32 + 127) / 255) as u8;
            r = m(t.red());
            g = m(t.green());
            b = m(t.blue());
        }
        // Lanczos ringing can push a channel above alpha; clamp to a valid premultiplied pixel.
        *dst = tiny_skia::PremultipliedColorU8::from_rgba(r.min(a), g.min(a), b.min(a), a)
            .unwrap_or(tiny_skia::PremultipliedColorU8::TRANSPARENT);
    }
    Some(pm)
}

fn rounded_rect(x: f32, y: f32, s: f32, r: f32) -> Option<tiny_skia::Path> {
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + s - r, y);
    pb.quad_to(x + s, y, x + s, y + r);
    pb.line_to(x + s, y + s - r);
    pb.quad_to(x + s, y + s, x + s - r, y + s);
    pb.line_to(x + r, y + s);
    pb.quad_to(x, y + s, x, y + s - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    pb.finish()
}

/// White stand-in glyph used until the icons are downloaded.
fn fallback_path(category: &str, cx: f32, cy: f32, r: f32) -> Option<tiny_skia::Path> {
    let mut pb = PathBuilder::new();
    match category {
        "containers" | "nature" => pb.push_circle(cx, cy, r),
        "locations" | "events" => pb.push_rect(tiny_skia::Rect::from_xywh(
            cx - r,
            cy - r,
            2.0 * r,
            2.0 * r,
        )?),
        "quests" | "arc" => {
            pb.move_to(cx, cy - r);
            pb.line_to(cx + r, cy + r * 0.8);
            pb.line_to(cx - r, cy + r * 0.8);
            pb.close();
        }
        _ => {
            pb.move_to(cx, cy - r);
            pb.line_to(cx + r, cy);
            pb.line_to(cx, cy + r);
            pb.line_to(cx - r, cy);
            pb.close();
        }
    }
    pb.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{Style, Variant};
    fn style(v: Variant, tint: Option<&str>) -> Style {
        Style {
            variant: v,
            bg: "#51554f".into(),
            tint: tint.map(String::from),
        }
    }
    fn white_icon() -> image::RgbaImage {
        image::RgbaImage::from_pixel(64, 64, image::Rgba([255, 255, 255, 255]))
    }

    #[test]
    fn pin_anchor_is_the_tip_and_centre_shows_icon() {
        let s = build_sprite(
            &style(Variant::Pin, None),
            Some(&white_icon()),
            "containers",
            30.0,
        );
        let (w, h) = (s.pix.width() as f32, s.pix.height() as f32);
        assert!(h > w * 1.15, "pin is taller than wide: {w}x{h}");
        assert!(
            (s.anchor.0 - w / 2.0).abs() < 1.0 && s.anchor.1 > h * 0.85,
            "anchor {:?}",
            s.anchor
        );
        let c = s
            .pix
            .pixel((w / 2.0) as u32, (s.anchor.1 - 1.3 * 30.0 + 15.0) as u32)
            .unwrap();
        assert!(
            c.red() > 240 && c.green() > 240 && c.alpha() > 240,
            "white icon in the circle: {c:?}"
        );
        let edge = s
            .pix
            .pixel((w / 2.0) as u32, (s.anchor.1 - 1.3 * 30.0 + 2.5) as u32)
            .unwrap();
        assert!(
            edge.alpha() > 200 && edge.red() < 120,
            "bg colour near the circle top: {edge:?}"
        );
    }

    #[test]
    fn square_and_none_are_centred() {
        let sq = build_sprite(
            &style(Variant::Square, None),
            Some(&white_icon()),
            "locations",
            30.0,
        );
        assert_eq!(sq.pix.width(), sq.pix.height());
        assert!((sq.anchor.0 - sq.pix.width() as f32 / 2.0).abs() < 1.0);
        let none = build_sprite(
            &style(Variant::None, None),
            Some(&white_icon()),
            "containers",
            30.0,
        );
        assert_eq!((none.pix.width(), none.pix.height()), (30, 30));
        assert_eq!(none.anchor, (15.0, 15.0));
        assert!(none.pix.pixel(15, 15).unwrap().alpha() > 240);
    }

    #[test]
    fn untinted_resize_has_no_dark_fringe() {
        // White disc-ish square with a (0,0,0,0) border, downscaled: edges must stay white.
        let mut img = image::RgbaImage::from_pixel(64, 64, image::Rgba([0, 0, 0, 0]));
        for y in 10..54 {
            for x in 10..54 {
                img.put_pixel(x, y, image::Rgba([255, 255, 255, 255]));
            }
        }
        let s = build_sprite(&style(Variant::None, None), Some(&img), "containers", 30.0);
        let mut seen_partial = false;
        for px in s.pix.pixels() {
            if px.alpha() > 0 {
                let d = px.demultiply();
                assert!(
                    d.red() >= 200 && d.green() >= 200 && d.blue() >= 200,
                    "dark fringe: {d:?}"
                );
                seen_partial |= px.alpha() < 255;
            }
        }
        assert!(seen_partial, "test should include edge pixels");
    }

    #[test]
    fn tint_recolours_white_icon() {
        let s = build_sprite(
            &style(Variant::Square, Some("#000000")),
            Some(&white_icon()),
            "locations",
            30.0,
        );
        let c = s.pix.pixel(s.anchor.0 as u32, s.anchor.1 as u32).unwrap();
        assert!(c.red() < 20 && c.alpha() > 240, "tinted black: {c:?}");
    }

    #[test]
    fn missing_icon_falls_back_and_build_counts_it() {
        let s = build_sprite(&style(Variant::Pin, None), None, "containers", 30.0);
        let c = s
            .pix
            .pixel(s.anchor.0 as u32, (s.anchor.1 - 1.3 * 30.0 + 15.0) as u32)
            .unwrap();
        assert!(c.red() > 240 && c.alpha() > 240, "white fallback glyph");
        use crate::{
            catalog::{Catalog, Legend},
            markers::Marker,
        };
        let m = Marker {
            id: "x".into(),
            lat: 0.0,
            lng: 0.0,
            category: "containers".into(),
            subcategory: "weapon_case".into(),
            behind_locked_door: false,
            instance_name: None,
        };
        let l = Legend::build(&Catalog::embedded(), [m].iter());
        let sp = Sprites::build(&l, std::path::Path::new("no/such/dir"), 30.0);
        assert_eq!(sp.missing_icons(), 1);
        assert!(sp.get(0).is_some() && sp.get(1).is_none());
    }
}
