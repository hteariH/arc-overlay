use crate::{features::{extract, hamming, Features, Pairs}, geom::{Rect, Similarity}};
use image::{imageops, GrayImage};
use std::{collections::HashMap, ops::Range};

pub const WORK_WIDTH: u32 = 1000;
pub const MIN_VOTES: usize = 25;
const MIN_CROP: u32 = 64;
const REF_FEATURES: usize = 8000;
const MAX_HAMMING: u32 = 60;
const RATIO: f32 = 0.8;
const BIN: f32 = 4.0;       // translation vote bin, level pixels
const INLIER_PX: f32 = 6.0; // match counts as inlier if within this of the voted shift

pub struct Level { pub scale: f64, pub feats: Features }
pub struct RefPyramid { pub levels: Vec<Level> }

impl RefPyramid {
    pub fn build(reference: &GrayImage, pairs: &Pairs) -> RefPyramid {
        let mut scales = vec![];
        let mut s = 0.10f64;
        while s <= 1.25 { scales.push(s); s *= 1.15; }
        let levels = std::thread::scope(|sc| {
            let hs: Vec<_> = scales.iter().map(|&s| sc.spawn(move || {
                let (w, h) = ((reference.width() as f64 * s) as u32, (reference.height() as f64 * s) as u32);
                let img = imageops::resize(reference, w, h, imageops::FilterType::Triangle);
                Level { scale: s, feats: extract(&img, REF_FEATURES, pairs) }
            })).collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        RefPyramid { levels }
    }
}

pub struct Found { pub ref_to_work: Similarity, pub votes: usize, pub level: usize }

/// Crop the detect rect (pixels) out of the screen and scale it to WORK_WIDTH wide.
pub fn to_work(screen: &GrayImage, detect: &Rect) -> (GrayImage, Similarity) {
    let (x0, y0) = (detect.x0.max(0.0) as u32, detect.y0.max(0.0) as u32);
    let w = (detect.x1 as u32).min(screen.width()).saturating_sub(x0);
    let h = (detect.y1 as u32).min(screen.height()).saturating_sub(y0);
    if w < MIN_CROP || h < MIN_CROP {
        // Degenerate detect rect (bad config / tiny screen): an empty work image yields no
        // features, so `find` returns None instead of dividing by zero.
        return (GrayImage::new(1, 1), Similarity { s: 1.0, tx: 0.0, ty: 0.0 });
    }
    let crop = imageops::crop_imm(screen, x0, y0, w, h).to_image();
    let k = WORK_WIDTH as f64 / w as f64;
    let work = imageops::resize(&crop, WORK_WIDTH, (h as f64 * k).round() as u32, imageops::FilterType::Triangle);
    (work, Similarity { s: k, tx: -(x0 as f64) * k, ty: -(y0 as f64) * k })
}

/// Ratio-test matches work→level as (work_pt, level_pt).
fn matches(work: &Features, lvl: &Features) -> Vec<((f32, f32), (f32, f32))> {
    let mut out = Vec::new();
    for (wp, wd) in work.pts.iter().zip(&work.desc) {
        let (mut b1, mut b2, mut bi) = (u32::MAX, u32::MAX, 0usize);
        for (i, ld) in lvl.desc.iter().enumerate() {
            let d = hamming(wd, ld);
            if d < b1 { b2 = b1; b1 = d; bi = i; } else if d < b2 { b2 = d; }
        }
        if b1 <= MAX_HAMMING && (b1 as f32) < RATIO * b2 as f32 { out.push((*wp, lvl.pts[bi])); }
    }
    out
}

/// Best shift (level - work) by voting into BIN-sized cells (3×3 neighbourhood smoothing).
fn vote(ms: &[((f32, f32), (f32, f32))]) -> Option<((f32, f32), usize)> {
    let mut votes: HashMap<(i32, i32), usize> = HashMap::new();
    for (w, l) in ms {
        let (cx, cy) = (((l.0 - w.0) / BIN).floor() as i32, ((l.1 - w.1) / BIN).floor() as i32);
        for ox in -1..=1 { for oy in -1..=1 { *votes.entry((cx + ox, cy + oy)).or_default() += 1; } }
    }
    let (&(cx, cy), _) = votes.iter().max_by_key(|(k, v)| (**v, std::cmp::Reverse(**k)))?;
    let shift = ((cx as f32 + 0.5) * BIN, (cy as f32 + 0.5) * BIN);
    let inl = ms.iter().filter(|(w, l)| ((l.0 - w.0) - shift.0).abs() <= INLIER_PX && ((l.1 - w.1) - shift.1).abs() <= INLIER_PX).count();
    Some((shift, inl))
}

pub fn find(work: &Features, pyr: &RefPyramid, levels: Range<usize>) -> Option<Found> {
    let mut best: Option<(usize, (f32, f32), Vec<((f32, f32), (f32, f32))>, usize)> = None;
    for li in levels.start..levels.end.min(pyr.levels.len()) {
        let ms = matches(work, &pyr.levels[li].feats);
        if let Some((shift, inl)) = vote(&ms) {
            if best.as_ref().map_or(true, |b| inl > b.3) { best = Some((li, shift, ms, inl)); }
        }
    }
    let (li, shift, ms, votes) = best?;
    if votes < MIN_VOTES { return None; }
    // Refine: least squares ref = s*work + t on inliers, with level px converted to ref px.
    let sc = pyr.levels[li].scale;
    let pairs: Vec<_> = ms.iter()
        .filter(|(w, l)| ((l.0 - w.0) - shift.0).abs() <= INLIER_PX && ((l.1 - w.1) - shift.1).abs() <= INLIER_PX)
        .map(|(w, l)| ((w.0 as f64, w.1 as f64), (l.0 as f64 / sc, l.1 as f64 / sc)))
        .collect();
    let work_to_ref = Similarity::fit(&pairs)?;
    Some(Found { ref_to_work: work_to_ref.inverse(), votes, level: li })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn degenerate_detect_rect_yields_no_match_instead_of_panicking() {
        let screen = GrayImage::new(200, 100);
        for r in [Rect { x0: 300.0, y0: 0.0, x1: 400.0, y1: 100.0 }, Rect { x0: 10.0, y0: 10.0, x1: 10.0, y1: 90.0 }] {
            let (work, t) = to_work(&screen, &r);
            assert_eq!(work.dimensions(), (1, 1));
            assert!(t.s.is_finite());
        }
    }
}
