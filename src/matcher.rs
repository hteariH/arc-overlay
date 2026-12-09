use crate::{
    features::{Features, Pairs, extract, hamming},
    geom::{Rect, Similarity},
};
use image::{GrayImage, imageops};
use std::{
    collections::HashMap,
    ops::Range,
    sync::atomic::{AtomicUsize, Ordering},
};

pub const WORK_WIDTH: u32 = 1000;
pub const MIN_VOTES: usize = 25;
const MIN_CROP: u32 = 64;
const REF_FEATURES: usize = 8000;
const MAX_HAMMING: u32 = 60;
const RATIO: f32 = 0.8;
const BIN: f32 = 4.0; // translation vote bin, level pixels
const INLIER_PX: f32 = 6.0; // match counts as inlier if within this of the voted shift

pub struct Level {
    pub scale: f64,
    pub feats: Features,
}
pub struct RefPyramid {
    pub levels: Vec<Level>,
}

impl RefPyramid {
    pub fn build(reference: &GrayImage, pairs: &Pairs) -> RefPyramid {
        let mut scales = vec![];
        let mut s = 0.10f64;
        while s <= 1.25 {
            scales.push(s);
            s *= 1.15;
        }
        let levels = std::thread::scope(|sc| {
            let hs: Vec<_> = scales
                .iter()
                .map(|&s| {
                    sc.spawn(move || {
                        let (w, h) = (
                            (reference.width() as f64 * s) as u32,
                            (reference.height() as f64 * s) as u32,
                        );
                        let img = imageops::resize(reference, w, h, imageops::FilterType::Triangle);
                        Level {
                            scale: s,
                            feats: extract(&img, REF_FEATURES, pairs),
                        }
                    })
                })
                .collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        RefPyramid { levels }
    }
}

pub struct Found {
    pub ref_to_work: Similarity,
    pub votes: usize,
    pub level: usize,
}

/// Crop the detect rect (pixels) out of the screen and scale it to WORK_WIDTH wide.
/// Samples directly from `screen` with fixed-point bilinear interpolation (no intermediate crop).
pub fn to_work(screen: &GrayImage, detect: &Rect) -> (GrayImage, Similarity) {
    let (x0, y0) = (detect.x0.max(0.0) as u32, detect.y0.max(0.0) as u32);
    let w = (detect.x1 as u32).min(screen.width()).saturating_sub(x0);
    let h = (detect.y1 as u32).min(screen.height()).saturating_sub(y0);
    if w < MIN_CROP || h < MIN_CROP {
        // Degenerate detect rect (bad config / tiny screen): an empty work image yields no
        // features, so `find` returns None instead of dividing by zero.
        return (
            GrayImage::new(1, 1),
            Similarity {
                s: 1.0,
                tx: 0.0,
                ty: 0.0,
            },
        );
    }
    let k = WORK_WIDTH as f64 / w as f64;
    // Nearest integer factor: a 4K screen's detect rect is ~1959 px → f = 2 (box to ~979 px,
    // then a ~1.02× bilinear step). Truncation would give 1 and skip the prefilter.
    let f = ((w as f64 / WORK_WIDTH as f64).round() as u32).max(1);
    if f >= 2 {
        // Box-average first, then bilinear for the remaining < 2× step. Box pixel (i, j)
        // covers screen [x0 + f·i, x0 + f·(i+1)), so screen = f·box + (x0, y0).
        let boxed = box_shrink(screen, x0, y0, w, h, f);
        let (bw, bh) = boxed.dimensions();
        let (work, box_to_work) = to_work(
            &boxed,
            &Rect {
                x0: 0.0,
                y0: 0.0,
                x1: bw as f64,
                y1: bh as f64,
            },
        );
        let screen_to_box = Similarity {
            s: 1.0 / f as f64,
            tx: -(x0 as f64) / f as f64,
            ty: -(y0 as f64) / f as f64,
        };
        return (work, screen_to_box.then(&box_to_work));
    }
    let out_w = WORK_WIDTH as usize;
    let out_h = (h as f64 * k).round().max(1.0) as usize;
    let stride = screen.width() as usize;
    let raw = screen.as_raw();

    let scale_x = w as f64 / out_w as f64;
    let scale_y = h as f64 / out_h as f64;
    let max_x = (w - 1) as f64;
    let max_y = (h - 1) as f64;
    let (x0u, y0u) = (x0 as usize, y0 as usize);

    let xs: Vec<(usize, usize, u32)> = (0..out_w)
        .map(|ox| {
            let fx = ((ox as f64 + 0.5) * scale_x - 0.5).clamp(0.0, max_x);
            let ix = fx as usize;
            let ix1 = (ix + 1).min(w as usize - 1);
            let wx = ((fx - ix as f64) * 256.0 + 0.5) as u32;
            (x0u + ix, x0u + ix1, wx)
        })
        .collect();

    let mut out = vec![0u8; out_w * out_h];
    for oy in 0..out_h {
        let fy = ((oy as f64 + 0.5) * scale_y - 0.5).clamp(0.0, max_y);
        let iy = fy as usize;
        let iy1 = (iy + 1).min(h as usize - 1);
        let wy = ((fy - iy as f64) * 256.0 + 0.5) as u32;
        let wy0 = 256 - wy;
        let r0 = &raw[(y0u + iy) * stride..];
        let r1 = &raw[(y0u + iy1) * stride..];
        let dst_row = &mut out[oy * out_w..(oy + 1) * out_w];
        for (dst, &(sx0, sx1, wx)) in dst_row.iter_mut().zip(&xs) {
            let wx0 = 256 - wx;
            let top = r0[sx0] as u32 * wx0 + r0[sx1] as u32 * wx;
            let bot = r1[sx0] as u32 * wx0 + r1[sx1] as u32 * wx;
            *dst = ((top * wy0 + bot * wy + 32_768) >> 16) as u8;
        }
    }

    let work =
        GrayImage::from_raw(out_w as u32, out_h as u32, out).expect("buffer matches out_w * out_h");
    (
        work,
        Similarity {
            s: k,
            tx: -(x0 as f64) * k,
            ty: -(y0 as f64) * k,
        },
    )
}

type Match = ((f32, f32), (f32, f32));

/// Worker threads for matching: half the logical cores (min 1) so the game keeps headroom
/// while the map is open and we detect every 50 ms.
fn match_threads() -> usize {
    (std::thread::available_parallelism().map_or(1, |n| n.get()) / 2).max(1)
}

/// Average `f`×`f` blocks of the `w`×`h` rect at (`x0`,`y0`) — an anti-aliasing prefilter
/// before the bilinear step when shrinking by 2× or more (e.g. a 4K screen → 1000 px).
fn box_shrink(screen: &GrayImage, x0: u32, y0: u32, w: u32, h: u32, f: u32) -> GrayImage {
    let (bw, bh) = (w / f, h / f);
    let (raw, stride) = (screen.as_raw(), screen.width() as usize);
    let area = f * f;
    let mut out = vec![0u8; (bw * bh) as usize];
    let mut acc = vec![0u32; bw as usize];
    for by in 0..bh {
        acc.iter_mut().for_each(|a| *a = 0);
        for dy in 0..f {
            let row = &raw[(y0 + by * f + dy) as usize * stride + x0 as usize..];
            for (bx, a) in acc.iter_mut().enumerate() {
                let px = &row[bx * f as usize..(bx + 1) * f as usize];
                *a += px.iter().map(|&v| v as u32).sum::<u32>();
            }
        }
        for (o, a) in out[(by * bw) as usize..((by + 1) * bw) as usize]
            .iter_mut()
            .zip(&acc)
        {
            *o = ((a + area / 2) / area) as u8;
        }
    }
    GrayImage::from_raw(bw, bh, out).expect("bw * bh")
}

#[inline(always)]
fn match_slice_body(
    work_pts: &[(f32, f32)],
    work_desc: &[[u128; 2]],
    lvl: &Features,
) -> Vec<Match> {
    let mut out = Vec::new();
    if lvl.desc.is_empty() {
        return out;
    }
    for (&wp, wd) in work_pts.iter().zip(work_desc) {
        let (mut b1, mut b2, mut bi) = (u32::MAX, u32::MAX, 0usize);
        for (i, ld) in lvl.desc.iter().enumerate() {
            let d = hamming(wd, ld);
            if d < b2 {
                if d < b1 {
                    b2 = b1;
                    b1 = d;
                    bi = i;
                } else {
                    b2 = d;
                }
            }
        }
        if b1 <= MAX_HAMMING && (b1 as f32) < RATIO * b2 as f32 {
            out.push((wp, lvl.pts[bi]));
        }
    }
    out
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "popcnt")]
unsafe fn match_slice_popcnt(
    work_pts: &[(f32, f32)],
    work_desc: &[[u128; 2]],
    lvl: &Features,
) -> Vec<Match> {
    match_slice_body(work_pts, work_desc, lvl)
}

fn match_slice(work_pts: &[(f32, f32)], work_desc: &[[u128; 2]], lvl: &Features) -> Vec<Match> {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::arch::is_x86_feature_detected!("popcnt") {
        // SAFETY: `popcnt` support was checked at runtime above.
        return unsafe { match_slice_popcnt(work_pts, work_desc, lvl) };
    }
    match_slice_body(work_pts, work_desc, lvl)
}

/// Ratio-test matches work→level as (work_pt, level_pt), parallelised across work chunks.
fn matches(work: &Features, lvl: &Features) -> Vec<Match> {
    if work.pts.is_empty() || lvl.desc.is_empty() {
        return Vec::new();
    }
    let n_threads = match_threads();
    let n_chunks = n_threads.min(work.pts.len());
    if n_chunks <= 1 {
        return match_slice(&work.pts, &work.desc, lvl);
    }
    let chunk_size = work.pts.len().div_ceil(n_chunks);
    let chunks: Vec<Vec<Match>> = std::thread::scope(|sc| {
        let mut ranges = (0..work.pts.len())
            .step_by(chunk_size)
            .map(|s| (s, (s + chunk_size).min(work.pts.len())));
        let first = ranges.next().unwrap();
        let handles: Vec<_> = ranges
            .map(|(s, e)| sc.spawn(move || match_slice(&work.pts[s..e], &work.desc[s..e], lvl)))
            .collect();
        let mut out = Vec::with_capacity(handles.len() + 1);
        out.push(match_slice(
            &work.pts[first.0..first.1],
            &work.desc[first.0..first.1],
            lvl,
        ));
        for h in handles {
            out.push(h.join().unwrap());
        }
        out
    });
    let total: usize = chunks.iter().map(Vec::len).sum();
    let mut out = Vec::with_capacity(total);
    for c in chunks {
        out.extend(c);
    }
    out
}

/// Best shift (level - work) by voting into BIN-sized cells (3×3 neighbourhood smoothing).
fn vote(ms: &[Match]) -> Option<((f32, f32), usize)> {
    let mut votes: HashMap<(i32, i32), usize> = HashMap::new();
    for (w, l) in ms {
        let (cx, cy) = (
            ((l.0 - w.0) / BIN).floor() as i32,
            ((l.1 - w.1) / BIN).floor() as i32,
        );
        for ox in -1..=1 {
            for oy in -1..=1 {
                *votes.entry((cx + ox, cy + oy)).or_default() += 1;
            }
        }
    }
    let (&(cx, cy), _) = votes
        .iter()
        .max_by_key(|(k, v)| (**v, std::cmp::Reverse(**k)))?;
    let shift = ((cx as f32 + 0.5) * BIN, (cy as f32 + 0.5) * BIN);
    let inl = ms
        .iter()
        .filter(|(w, l)| {
            ((l.0 - w.0) - shift.0).abs() <= INLIER_PX && ((l.1 - w.1) - shift.1).abs() <= INLIER_PX
        })
        .count();
    Some((shift, inl))
}

fn refine(
    pyr: &RefPyramid,
    li: usize,
    shift: (f32, f32),
    ms: &[Match],
    votes: usize,
) -> Option<Found> {
    if votes < MIN_VOTES {
        return None;
    }
    // Refine: least squares ref = s*work + t on inliers, with level px converted to ref px.
    let sc = pyr.levels[li].scale;
    let pairs: Vec<_> = ms
        .iter()
        .filter(|(w, l)| {
            ((l.0 - w.0) - shift.0).abs() <= INLIER_PX && ((l.1 - w.1) - shift.1).abs() <= INLIER_PX
        })
        .map(|(w, l)| ((w.0 as f64, w.1 as f64), (l.0 as f64 / sc, l.1 as f64 / sc)))
        .collect();
    let work_to_ref = Similarity::fit(&pairs)?;
    Some(Found {
        ref_to_work: work_to_ref.inverse(),
        votes,
        level: li,
    })
}

struct MatchTask {
    slot: usize,
    li: usize,
    chunk_idx: usize,
    start: usize,
    end: usize,
    cost: usize,
}

/// Match `work` against the specified pyramid level indices in parallel, returning the best level
/// by inlier count (breaking ties by earliest position in `levels`, identical to sequential scan).
pub fn find_in_levels(work: &Features, pyr: &RefPyramid, levels: &[usize]) -> Option<Found> {
    let valid: Vec<usize> = levels
        .iter()
        .copied()
        .filter(|&li| li < pyr.levels.len())
        .collect();
    if valid.is_empty() || work.pts.is_empty() {
        return None;
    }
    if valid.len() == 1 {
        let li = valid[0];
        let ms = matches(work, &pyr.levels[li].feats);
        let (shift, votes) = vote(&ms)?;
        return refine(pyr, li, shift, &ms, votes);
    }
    let total_ops: usize = valid
        .iter()
        .map(|&li| pyr.levels[li].feats.desc.len() * work.pts.len())
        .sum();
    if total_ops == 0 {
        return None;
    }

    let n_threads = match_threads();
    let target_ops = (total_ops / (n_threads * 4)).max(1);
    let max_chunks = work.pts.len().min(n_threads * 4);

    let mut chunk_counts = vec![0usize; valid.len()];
    let mut tasks = Vec::new();
    for (slot, &li) in valid.iter().enumerate() {
        let lvl_len = pyr.levels[li].feats.desc.len();
        if lvl_len == 0 {
            continue;
        }
        let n_chunks = (lvl_len * work.pts.len())
            .div_ceil(target_ops)
            .clamp(1, max_chunks);
        chunk_counts[slot] = n_chunks;
        let base = work.pts.len() / n_chunks;
        let rem = work.pts.len() % n_chunks;
        let mut start = 0;
        for chunk_idx in 0..n_chunks {
            let len = base + usize::from(chunk_idx < rem);
            let end = start + len;
            tasks.push(MatchTask {
                slot,
                li,
                chunk_idx,
                start,
                end,
                cost: len * lvl_len,
            });
            start = end;
        }
    }

    // Schedule largest chunks first to minimise tail latency across worker threads.
    tasks.sort_by(|a, b| b.cost.cmp(&a.cost));

    let worker_count = n_threads.min(tasks.len());
    let next = AtomicUsize::new(0);
    let run_worker = || {
        let mut local = Vec::new();
        loop {
            let idx = next.fetch_add(1, Ordering::Relaxed);
            if idx >= tasks.len() {
                break;
            }
            let t = &tasks[idx];
            let ms = match_slice(
                &work.pts[t.start..t.end],
                &work.desc[t.start..t.end],
                &pyr.levels[t.li].feats,
            );
            local.push((t.slot, t.chunk_idx, ms));
        }
        local
    };

    let batches: Vec<Vec<(usize, usize, Vec<Match>)>> = if worker_count <= 1 {
        vec![run_worker()]
    } else {
        std::thread::scope(|sc| {
            let handles: Vec<_> = (1..worker_count).map(|_| sc.spawn(run_worker)).collect();
            let mut all = Vec::with_capacity(worker_count);
            all.push(run_worker());
            for h in handles {
                all.push(h.join().unwrap());
            }
            all
        })
    };

    let mut level_chunks: Vec<Vec<Vec<Match>>> =
        chunk_counts.iter().map(|&c| vec![Vec::new(); c]).collect();
    for batch in batches {
        for (slot, chunk_idx, ms) in batch {
            level_chunks[slot][chunk_idx] = ms;
        }
    }

    let mut best: Option<(usize, (f32, f32), Vec<Match>, usize)> = None;
    for (&li, chunks) in valid.iter().zip(level_chunks) {
        let ms = if chunks.is_empty() {
            Vec::new()
        } else if chunks.len() == 1 {
            chunks.into_iter().next().unwrap()
        } else {
            let total: usize = chunks.iter().map(Vec::len).sum();
            let mut merged = Vec::with_capacity(total);
            for c in chunks {
                merged.extend(c);
            }
            merged
        };
        if let Some((shift, inl)) = vote(&ms) {
            if best.as_ref().map_or(true, |b| inl > b.3) {
                best = Some((li, shift, ms, inl));
            }
        }
    }
    let (li, shift, ms, votes) = best?;
    refine(pyr, li, shift, &ms, votes)
}

pub fn find(work: &Features, pyr: &RefPyramid, levels: Range<usize>) -> Option<Found> {
    let end = levels.end.min(pyr.levels.len());
    if levels.start >= end {
        return None;
    }
    let slice: Vec<usize> = (levels.start..end).collect();
    find_in_levels(work, pyr, &slice)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches_seq(work: &Features, lvl: &Features) -> Vec<Match> {
        let mut out = Vec::new();
        for (wp, wd) in work.pts.iter().zip(&work.desc) {
            let (mut b1, mut b2, mut bi) = (u32::MAX, u32::MAX, 0usize);
            for (i, ld) in lvl.desc.iter().enumerate() {
                let d = hamming(wd, ld);
                if d < b1 {
                    b2 = b1;
                    b1 = d;
                    bi = i;
                } else if d < b2 {
                    b2 = d;
                }
            }
            if b1 <= MAX_HAMMING && (b1 as f32) < RATIO * b2 as f32 {
                out.push((*wp, lvl.pts[bi]));
            }
        }
        out
    }

    fn find_in_levels_seq(work: &Features, pyr: &RefPyramid, levels: &[usize]) -> Option<Found> {
        let mut best: Option<(usize, (f32, f32), Vec<Match>, usize)> = None;
        for &li in levels {
            if li >= pyr.levels.len() {
                continue;
            }
            let ms = matches_seq(work, &pyr.levels[li].feats);
            if let Some((shift, inl)) = vote(&ms) {
                if best.as_ref().map_or(true, |b| inl > b.3) {
                    best = Some((li, shift, ms, inl));
                }
            }
        }
        let (li, shift, ms, votes) = best?;
        refine(pyr, li, shift, &ms, votes)
    }

    fn next_u128(state: &mut u64) -> u128 {
        let mut next64 = || {
            *state ^= *state << 13;
            *state ^= *state >> 7;
            *state ^= *state << 17;
            *state
        };
        ((next64() as u128) << 64) | (next64() as u128)
    }

    fn synthetic_features(seed: u64, n: usize) -> Features {
        let mut st = seed;
        let mut pts = Vec::with_capacity(n);
        let mut desc = Vec::with_capacity(n);
        for i in 0..n {
            pts.push(((i * 37 % 900) as f32 + 10.0, (i * 53 % 700) as f32 + 10.0));
            desc.push([next_u128(&mut st), next_u128(&mut st)]);
        }
        Features { pts, desc }
    }

    #[test]
    fn degenerate_detect_rect_yields_no_match_instead_of_panicking() {
        let screen = GrayImage::new(200, 100);
        for r in [
            Rect {
                x0: 300.0,
                y0: 0.0,
                x1: 400.0,
                y1: 100.0,
            },
            Rect {
                x0: 10.0,
                y0: 10.0,
                x1: 10.0,
                y1: 90.0,
            },
        ] {
            let (work, t) = to_work(&screen, &r);
            assert_eq!(work.dimensions(), (1, 1));
            assert!(t.s.is_finite());
        }
    }

    #[test]
    fn to_work_resamples_crop_and_returns_matching_transform() {
        // Horizontal gradient inside a 2400x1200 screen, cropped with an out-of-bounds right edge.
        let screen = GrayImage::from_fn(2400, 1200, |x, _y| image::Luma([(x % 256) as u8]));
        let flat = GrayImage::from_pixel(2400, 1200, image::Luma([173]));
        let rect = Rect {
            x0: 200.0,
            y0: 100.0,
            x1: 2600.0,
            y1: 1100.0,
        };
        let (work, t) = to_work(&flat, &rect);
        assert_eq!(work.width(), WORK_WIDTH);
        assert_eq!(
            work.height(),
            ((1000.0 * WORK_WIDTH as f64) / 2200.0).round() as u32
        );
        assert!(work.pixels().all(|p| p.0[0] == 173));
        // Screen (200, 100) maps to work (0, 0); screen (2400, 1100) maps to work (WORK_WIDTH, out_h).
        let p0 = t.apply((200.0, 100.0));
        assert!(p0.0.abs() < 1e-6 && p0.1.abs() < 1e-6);
        let p1 = t.apply((2400.0, 1100.0));
        assert!((p1.0 - WORK_WIDTH as f64).abs() < 1e-6);
        // Non-constant image exercises all boundary indices without panicking.
        let (grad_work, _) = to_work(&screen, &rect);
        assert_eq!(grad_work.dimensions(), work.dimensions());
    }

    #[test]
    fn parallel_matching_and_find_are_identical_to_sequential() {
        let work = synthetic_features(0x1234_5678_9ABC_DEF0, 260);
        let mut levels = Vec::new();
        for li in 0..5 {
            let mut lvl = synthetic_features(0xCAFE_0000 + li as u64, 500);
            // Plant matches on levels 2 and 3 (level 2 stronger, level 3 also above MIN_VOTES;
            // level 4 ties with level 2 to exercise deterministic tie-breaking).
            let planted = match li {
                2 | 4 => 60,
                3 => 35,
                _ => 5,
            };
            let shift = (42.0 + li as f32 * 3.0, -19.0);
            for k in 0..planted {
                let idx = k * 4;
                lvl.pts[idx] = (work.pts[k].0 + shift.0, work.pts[k].1 + shift.1);
                // Flip a few bits so Hamming distance is non-zero but <= MAX_HAMMING.
                lvl.desc[idx] = [work.desc[k][0] ^ 0xFF, work.desc[k][1]];
            }
            levels.push(Level {
                scale: 0.25 + li as f64 * 0.15,
                feats: lvl,
            });
        }
        let pyr = RefPyramid { levels };

        // 1) Per-level matches(): exact same matches in exact same order.
        for lvl in &pyr.levels {
            assert_eq!(matches(&work, &lvl.feats), matches_seq(&work, &lvl.feats));
        }

        // 2) find_in_levels(): bit-identical Found across full pyramid, subsets, and tie cases.
        let cases: &[&[usize]] = &[
            &[0, 1, 2, 3, 4], // tie between 2 and 4 -> must pick 2
            &[4, 2, 3],       // tie with 4 first -> must pick 4
            &[0, 1, 3],       // only level 3 passes MIN_VOTES
            &[0, 1],          // none pass MIN_VOTES -> None
        ];
        for &subset in cases {
            let par = find_in_levels(&work, &pyr, subset);
            let seq = find_in_levels_seq(&work, &pyr, subset);
            match (par, seq) {
                (None, None) => {}
                (Some(p), Some(s)) => {
                    assert_eq!(p.level, s.level, "subset {subset:?}");
                    assert_eq!(p.votes, s.votes, "subset {subset:?}");
                    assert_eq!(p.ref_to_work.s.to_bits(), s.ref_to_work.s.to_bits());
                    assert_eq!(p.ref_to_work.tx.to_bits(), s.ref_to_work.tx.to_bits());
                    assert_eq!(p.ref_to_work.ty.to_bits(), s.ref_to_work.ty.to_bits());
                }
                (p, s) => panic!(
                    "mismatch for {subset:?}: par={} seq={}",
                    p.is_some(),
                    s.is_some()
                ),
            }
        }
    }
}
