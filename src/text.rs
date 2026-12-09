use tiny_skia::Pixmap;

pub struct Text {
    font: fontdue::Font,
}

impl Text {
    pub fn load() -> Option<Text> {
        let bytes = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf").ok()?;
        let font = fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).ok()?;
        Some(Text { font })
    }

    /// Draws `s` with its baseline at `y`. Pixmap is premultiplied RGBA.
    pub fn draw(&self, pm: &mut Pixmap, s: &str, x: f32, y: f32, px: f32, rgba: [u8; 4]) {
        let (w, h) = (pm.width() as i32, pm.height() as i32);
        let data = pm.data_mut();
        let mut pen = x;
        for ch in s.chars() {
            let (m, cov) = self.font.rasterize(ch, px);
            let gx = pen as i32 + m.xmin;
            let gy = y as i32 - m.height as i32 - m.ymin;
            for row in 0..m.height as i32 {
                for col in 0..m.width as i32 {
                    let (dx, dy) = (gx + col, gy + row);
                    if dx < 0 || dy < 0 || dx >= w || dy >= h {
                        continue;
                    }
                    let a =
                        cov[(row * m.width as i32 + col) as usize] as u32 * rgba[3] as u32 / 255;
                    if a == 0 {
                        continue;
                    }
                    let i = ((dy * w + dx) * 4) as usize;
                    for c in 0..3 {
                        let src = rgba[c] as u32 * a / 255;
                        data[i + c] = (src + data[i + c] as u32 * (255 - a) / 255) as u8;
                    }
                    data[i + 3] = (a + data[i + 3] as u32 * (255 - a) / 255) as u8;
                }
            }
            pen += m.advance_width;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_system_font_and_draws_clipped_text() {
        let Some(text) = Text::load() else { return };
        let mut pm = Pixmap::new(120, 40).unwrap();
        text.draw(
            &mut pm,
            "data: metaforge.app",
            -5.0,
            25.0,
            18.0,
            [255, 255, 255, 255],
        );
        let opaque = pm.pixels().iter().filter(|p| p.alpha() > 0).count();
        assert!(opaque > 20, "expected rasterized text pixels, got {opaque}");
    }
}
