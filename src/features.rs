use image::GrayImage;
use imageproc::{
    binary_descriptors::brief::{TestPair, brief},
    corners::corners_fast9,
    point::Point,
};
use std::collections::HashMap;

pub type Pairs = Vec<TestPair>;

const FAST_THRESHOLD: u8 = 20;
const CELL: u32 = 12; // one corner per 12×12 cell (spreads features over the image)
const MARGIN: u32 = 20; // BRIEF needs a 31×31 patch + smoothing radius

pub struct Features {
    pub pts: Vec<(f32, f32)>,
    pub desc: Vec<[u128; 2]>,
}

/// 256 test pairs in a 31×31 patch (0..=30), Gaussian around the centre (sigma 6.6), fixed seed.
/// Screen and reference MUST use the same pairs.
pub fn test_pairs() -> Pairs {
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as f64 / (1u64 << 53) as f64
    };
    let mut gauss = || {
        let (u1, u2) = (next().max(1e-12), next());
        (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
    };
    let mut coord = || (15.0 + 6.6 * gauss()).round().clamp(0.0, 30.0) as u32;
    (0..256)
        .map(|_| TestPair {
            p0: Point::new(coord(), coord()),
            p1: Point::new(coord(), coord()),
        })
        .collect()
}

pub fn extract(img: &GrayImage, max: usize, pairs: &Pairs) -> Features {
    let (w, h) = img.dimensions();
    if w <= 2 * MARGIN || h <= 2 * MARGIN {
        return Features {
            pts: vec![],
            desc: vec![],
        };
    }
    let mut best: HashMap<(u32, u32), imageproc::corners::Corner> = HashMap::new();
    for c in corners_fast9(img, FAST_THRESHOLD) {
        if c.x < MARGIN || c.y < MARGIN || c.x + MARGIN >= w || c.y + MARGIN >= h {
            continue;
        }
        let e = best.entry((c.x / CELL, c.y / CELL)).or_insert(c);
        if c.score > e.score {
            *e = c;
        }
    }
    let mut corners: Vec<_> = best.into_values().collect();
    corners.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then((a.y, a.x).cmp(&(b.y, b.x)))
    });
    corners.truncate(max);
    if corners.is_empty() {
        return Features {
            pts: vec![],
            desc: vec![],
        };
    }
    let kps: Vec<Point<u32>> = corners.iter().map(|c| Point::new(c.x, c.y)).collect();
    let (descs, _) =
        brief(img, &kps, 256, Some(pairs)).expect("brief: keypoints are inside margins");
    let pts = descs
        .iter()
        .map(|d| (d.corner.x as f32, d.corner.y as f32))
        .collect();
    let desc = descs.iter().map(|d| [d.bits[0], d.bits[1]]).collect();
    Features { pts, desc }
}

#[inline]
pub fn hamming(a: &[u128; 2], b: &[u128; 2]) -> u32 {
    (a[0] ^ b[0]).count_ones() + (a[1] ^ b[1]).count_ones()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{GrayImage, Luma};

    /// Grid of bright blocks on a dark background (FAST-9 detects L-corners, not X-junction checkerboards).
    fn blocks() -> GrayImage {
        GrayImage::from_fn(200, 160, |x, y| {
            let on = (x % 13) < 6 && (y % 9) < 5 && ((x / 13) * 3 + (y / 9) * 5) % 3 != 0;
            Luma([if on { 220 } else { 30 }])
        })
    }

    #[test]
    fn pairs_are_deterministic_and_in_patch() {
        let a = test_pairs();
        assert_eq!(a, test_pairs());
        assert_eq!(a.len(), 256);
        assert!(
            a.iter()
                .all(|p| p.p0.x < 31 && p.p0.y < 31 && p.p1.x < 31 && p.p1.y < 31)
        );
    }

    #[test]
    fn extract_finds_corners_and_same_patch_matches_itself() {
        let pairs = test_pairs();
        let img = blocks();
        let f = extract(&img, 500, &pairs);
        assert!(f.pts.len() > 20, "got {}", f.pts.len());
        assert_eq!(f.pts.len(), f.desc.len());
        assert_eq!(hamming(&f.desc[0], &f.desc[0]), 0);
        assert!(f.desc.iter().any(|d| hamming(&f.desc[0], d) > 0));
        // shifted copy: descriptors of the same physical corner must be identical
        let shifted = image::imageops::crop_imm(&img, 26, 18, 174, 142).to_image();
        let g = extract(&shifted, 500, &pairs);
        let hit = f.pts.iter().zip(&f.desc).any(|(p, d)| {
            g.pts.iter().zip(&g.desc).any(|(q, e)| {
                (p.0 - 26.0 - q.0).abs() < 0.5
                    && (p.1 - 18.0 - q.1).abs() < 0.5
                    && hamming(d, e) == 0
            })
        });
        assert!(hit);
    }

    #[test]
    fn extract_edge_cases_and_max_limit() {
        let pairs = test_pairs();
        let tiny = GrayImage::from_pixel(40, 40, Luma([128]));
        assert!(extract(&tiny, 100, &pairs).pts.is_empty());

        let flat = GrayImage::from_pixel(120, 120, Luma([128]));
        assert!(extract(&flat, 100, &pairs).pts.is_empty());

        let img = blocks();
        assert!(extract(&img, 0, &pairs).pts.is_empty());
        let capped = extract(&img, 10, &pairs);
        assert_eq!(capped.pts.len(), 10);
        assert_eq!(capped.desc.len(), 10);
    }

    #[test]
    fn hamming_counts_differing_bits() {
        assert_eq!(hamming(&[0, 0], &[0, 0]), 0);
        assert_eq!(hamming(&[0, 0], &[u128::MAX, u128::MAX]), 256);
        assert_eq!(hamming(&[0b1010, 0b0011], &[0b1100, 0b1011]), 3);
    }
}
