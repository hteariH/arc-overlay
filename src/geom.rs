/// dst = s * src + (tx, ty). Rotation is always zero for this game's map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Similarity {
    pub s: f64,
    pub tx: f64,
    pub ty: f64,
}

impl Similarity {
    pub fn apply(&self, p: (f64, f64)) -> (f64, f64) {
        (self.s * p.0 + self.tx, self.s * p.1 + self.ty)
    }
    pub fn inverse(&self) -> Similarity {
        Similarity {
            s: 1.0 / self.s,
            tx: -self.tx / self.s,
            ty: -self.ty / self.s,
        }
    }
    /// Apply `self` first, then `next`.
    pub fn then(&self, next: &Similarity) -> Similarity {
        Similarity {
            s: next.s * self.s,
            tx: next.s * self.tx + next.tx,
            ty: next.s * self.ty + next.ty,
        }
    }
    /// Least-squares fit of dst = s*src + t. Needs >= 2 distinct points.
    pub fn fit(pairs: &[((f64, f64), (f64, f64))]) -> Option<Similarity> {
        if pairs.len() < 2 {
            return None;
        }
        let n = pairs.len() as f64;
        let (mut sx, mut sy, mut dx, mut dy) = (0.0, 0.0, 0.0, 0.0);
        for &((a, b), (c, d)) in pairs {
            sx += a;
            sy += b;
            dx += c;
            dy += d;
        }
        let (sx, sy, dx, dy) = (sx / n, sy / n, dx / n, dy / n);
        let (mut num, mut den) = (0.0, 0.0);
        for &((a, b), (c, d)) in pairs {
            let (u, v) = (a - sx, b - sy);
            num += u * (c - dx) + v * (d - dy);
            den += u * u + v * v;
        }
        if den < 1e-9 {
            return None;
        }
        let s = num / den;
        Some(Similarity {
            s,
            tx: dx - s * sx,
            ty: dy - s * sy,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AxisMap {
    pub scale: f64,
    pub offset: f64,
}
impl AxisMap {
    pub fn apply(&self, v: f64) -> f64 {
        self.scale * v + self.offset
    }
}

/// MetaForge (lat, lng) → pixels of our stitched reference image.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoordMap {
    pub x: AxisMap,
    pub y: AxisMap,
}

impl CoordMap {
    /// `world`/`tile` are `[lat0, lng0, lat1, lng1]` from the MetaForge map config
    /// (tile extent in zoom-0 units of `tile_size`). `tile_px` is the real pixel size of the
    /// downloaded tiles at `zoom` (MetaForge serves 512-px tiles even when tileSize is 256).
    pub fn from_extents(
        world: [f64; 4],
        tile: [f64; 4],
        tile_size: f64,
        zoom: u32,
        tile_px: f64,
    ) -> CoordMap {
        let f = 2f64.powi(zoom as i32) * tile_px / tile_size;
        let axis = |w0: f64, w1: f64, t0: f64, t1: f64| {
            let k = (t1 - t0) / (w1 - w0);
            AxisMap {
                scale: k * f,
                offset: (t0 - k * w0) * f,
            }
        };
        CoordMap {
            y: axis(world[0], world[2], tile[0], tile[2]),
            x: axis(world[1], world[3], tile[1], tile[3]),
        }
    }
    pub fn to_ref(&self, lng: f64, lat: f64) -> (f64, f64) {
        (self.x.apply(lng), self.y.apply(lat))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Rect {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}
impl Rect {
    pub fn contains(&self, p: (f64, f64)) -> bool {
        p.0 >= self.x0 && p.0 < self.x1 && p.1 >= self.y0 && p.1 < self.y1
    }
    pub fn scaled(&self, w: f64, h: f64) -> Rect {
        Rect {
            x0: self.x0 * w,
            y0: self.y0 * h,
            x1: self.x1 * w,
            y1: self.y1 * h,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, eps: f64) -> bool {
        (a - b).abs() <= eps
    }

    #[test]
    fn similarity_apply_inverse_then() {
        let a = Similarity {
            s: 2.0,
            tx: 10.0,
            ty: -4.0,
        };
        let p = a.apply((3.0, 5.0));
        assert_eq!(p, (16.0, 6.0));
        let back = a.inverse().apply(p);
        assert!(close(back.0, 3.0, 1e-9) && close(back.1, 5.0, 1e-9));
        let b = Similarity {
            s: 0.5,
            tx: 1.0,
            ty: 1.0,
        };
        let c = a.then(&b);
        assert_eq!(c.apply((3.0, 5.0)), b.apply(a.apply((3.0, 5.0))));
    }

    #[test]
    fn similarity_fit_recovers_transform() {
        let t = Similarity {
            s: 0.47,
            tx: -120.0,
            ty: 33.0,
        };
        let pairs: Vec<_> = [(0.0, 0.0), (100.0, 0.0), (0.0, 80.0), (55.0, 21.0)]
            .iter()
            .map(|&p| (p, t.apply(p)))
            .collect();
        let f = Similarity::fit(&pairs).unwrap();
        assert!(close(f.s, 0.47, 1e-9) && close(f.tx, -120.0, 1e-6) && close(f.ty, 33.0, 1e-6));
        assert!(Similarity::fit(&pairs[..1]).is_none());
    }

    #[test]
    fn coordmap_dam_matches_spike_measurement() {
        // Dam config from MetaForge (tileExtent values are given as N/32 in the site config).
        let world = [
            1634.8691424096007,
            5260.799310066582,
            3292.914501442535,
            2848.1510404315172,
        ];
        let tile = [
            1509.4971770749603 / 32.0,
            4864.125 / 32.0,
            3048.3572746351233 / 32.0,
            2625.3233572578824 / 32.0,
        ];
        let m = CoordMap::from_extents(world, tile, 256.0, 3, 512.0);
        let (x, y) = m.to_ref(3095.0, 1736.0); // Raider Hatch
        assert!(close(x, 1426.0, 3.0), "x={x}");
        assert!(close(y, 801.0, 3.0), "y={y}");
        assert!(close(m.x.scale, 0.4640, 0.001));
    }

    #[test]
    fn rect_contains_and_scaled() {
        let r = Rect {
            x0: 0.25,
            y0: 0.5,
            x1: 0.75,
            y1: 1.0,
        }
        .scaled(200.0, 100.0);
        assert_eq!(
            r,
            Rect {
                x0: 50.0,
                y0: 50.0,
                x1: 150.0,
                y1: 100.0
            }
        );
        assert!(r.contains((50.0, 99.0)) && !r.contains((150.0, 60.0)));
    }
}
