use crate::{
    capture::Capturer,
    config::{Config, Regions},
    detector::{Detection, Detector},
    fetch::{MapMeta, map_dir},
    hotkeys::{Action, Hotkeys},
    maps, markers,
    overlay::Overlay,
    project::{self, MapView, PreparedMap},
    render::{self, Frame},
    text::Text,
};
use std::{
    collections::HashMap,
    path::Path,
    time::{Duration, Instant},
};

const CAPTURE_RESTART_COOLDOWN: Duration = Duration::from_secs(2);
/// Detect interval while the map is open but not recognised (each try scans every map).
const UNKNOWN_RETRY_MS: u64 = 250;
/// Minimum gap between stale-session restarts: short while markers are on screen (a stuck
/// marker set is the visible failure), long otherwise (a blinking caret on a static desktop
/// would otherwise restart the session every detect interval).
const STALE_RESTART_OPEN: Duration = Duration::from_millis(500);
const STALE_RESTART_CLOSED: Duration = Duration::from_secs(5);

fn should_restart_stale(stale: bool, open: bool, last: Option<Instant>, now: Instant) -> bool {
    let gap = if open { STALE_RESTART_OPEN } else { STALE_RESTART_CLOSED };
    stale && last.is_none_or(|t| now.saturating_duration_since(t) >= gap)
}

fn scale_regions(r: &Regions, w: f64, h: f64) -> Regions {
    Regions {
        tab: r.tab.scaled(w, h),
        viewport: r.viewport.scaled(w, h),
        detect: r.detect.scaled(w, h),
        panels: r.panels.iter().map(|p| p.scaled(w, h)).collect(),
    }
}

fn should_attempt_restart(closed: bool, last_restart: Option<Instant>, now: Instant) -> bool {
    closed && last_restart.is_none_or(|t| now.saturating_duration_since(t) >= CAPTURE_RESTART_COOLDOWN)
}

fn load_prepared(root: &Path, id: &str, cfg: &Config) -> anyhow::Result<PreparedMap> {
    let dir = map_dir(root, id);
    let meta: MapMeta = serde_json::from_str(&std::fs::read_to_string(dir.join("meta.json"))?)?;
    let def = maps::by_id(id).ok_or_else(|| anyhow::anyhow!("unknown map {id}"))?;
    Ok(PreparedMap::new(
        &markers::load_markers(&dir.join("markers.json"))?,
        def.coord_map(meta.tile_px),
        cfg,
    ))
}

pub fn run(exe_dir: &Path) -> anyhow::Result<()> {
    let cfg = Config::load_or_create(&exe_dir.join("config.toml"))?;
    let data = exe_dir.join("data");
    let mut detector = Detector::load(&data)?;
    let mut prepared: HashMap<&'static str, PreparedMap> = HashMap::new();
    for id in detector.loaded_maps() {
        match load_prepared(&data, id, &cfg) {
            Ok(p) => {
                log::info!("{id}: {} markers", p.markers.len());
                prepared.insert(id, p);
            }
            Err(e) => log::error!("{id}: markers: {e:#}"),
        }
    }
    let mut overlay = Overlay::new()?;
    let (w, h) = overlay.size();
    let regions = scale_regions(&cfg.regions, w as f64, h as f64);
    let hotkeys = Hotkeys::register(&cfg)?;
    let mut capturer: Option<Capturer> = Some(Capturer::start_primary()?);
    let mut last_restart: Option<Instant> = None;
    let mut last_stale_restart: Option<Instant> = None;
    let text = Text::load();
    let mut pix =
        tiny_skia::Pixmap::new(w, h).ok_or_else(|| anyhow::anyhow!("pixmap {w}x{h}"))?;

    let mut enabled: Vec<bool> = cfg.groups.iter().map(|g| g.on).collect();
    let (mut shown, mut debug) = (true, false);
    let mut view: Option<MapView> = None;
    let mut hint: Option<String> = None;
    let mut dirty = true;
    let mut next = Instant::now();
    let mut last_ms = 0u128;
    log::info!("running: {}x{}, maps {:?}", w, h, detector.loaded_maps());

    while overlay.pump() {
        for a in hotkeys.poll() {
            match a {
                Action::ToggleOverlay => {
                    shown = !shown;
                    next = Instant::now(); // re-detect right away instead of showing a stale view
                }
                Action::ToggleDebug => debug = !debug,
                Action::ToggleGroup(i) => {
                    if let Some(e) = enabled.get_mut(i) {
                        *e = !*e;
                    }
                }
            }
            dirty = true;
        }
        let now = Instant::now();
        let closed = capturer.as_ref().is_none_or(Capturer::is_closed);
        if should_attempt_restart(closed, last_restart, now) {
            // Drop the closed capturer (joining its capture thread via Drop) before restarting.
            capturer = None;
            last_restart = Some(now);
            log::warn!("capture session closed, attempting restart");
            match Capturer::start_primary() {
                Ok(c) => {
                    capturer = Some(c);
                    log::info!("capture session restarted");
                }
                Err(e) => log::warn!("capture restart failed: {e:#}"),
            }
        }
        if capturer.is_none() && (view.is_some() || hint.is_some()) {
            // No capture: we can't tell whether the map is still open, so draw nothing.
            view = None;
            hint = None;
            dirty = true;
        }
        if shown && Instant::now() >= next {
            let open_before = view.is_some() || hint.is_some();
            let mut grabbed = capturer.as_ref().and_then(|c| c.grab(Duration::from_millis(100)));
            let stale = grabbed.is_none() && capturer.as_ref().is_some_and(Capturer::is_stale);
            if should_restart_stale(stale, open_before, last_stale_restart, Instant::now()) {
                last_stale_restart = Some(Instant::now());
                // The screen changed while we weren't looking and is static now, so WGC won't
                // send that frame again. A new session delivers the current screen at once.
                log::debug!("capture stale on a static screen, restarting session");
                capturer = None;
                match Capturer::start_primary() {
                    Ok(c) => {
                        grabbed = c.grab(Duration::from_millis(250));
                        capturer = Some(c);
                    }
                    Err(e) => {
                        // Throttled by the closed-capture path (CAPTURE_RESTART_COOLDOWN).
                        log::warn!("capture restart failed: {e:#}");
                        last_restart = Some(Instant::now());
                        if view.is_some() || hint.is_some() {
                            view = None;
                            hint = None;
                            dirty = true;
                        }
                    }
                }
            }
            if let Some(screen) = grabbed {
                let t = Instant::now();
                let (v, hnt) = match detector.detect(&screen, &regions) {
                    Detection::Found(v) => (Some(v), None),
                    Detection::Unknown => {
                        (None, Some("arc-overlay: map not recognised".to_string()))
                    }
                    Detection::Closed => (None, None),
                };
                last_ms = t.elapsed().as_millis();
                if v != view || hnt != hint || debug {
                    dirty = true;
                }
                view = v;
                hint = hnt;
            }
            // Unrecognised map: a full scan of every map; retry at a slower pace than tracking.
            let interval = if view.is_some() || (open_before && hint.is_none()) {
                cfg.detect_interval_ms_open
            } else if hint.is_some() {
                UNKNOWN_RETRY_MS.max(cfg.detect_interval_ms_open)
            } else {
                cfg.detect_interval_ms_closed
            };
            next = Instant::now() + Duration::from_millis(interval);
        }
        if dirty {
            let points = match (shown, &view) {
                (true, Some(v)) => prepared
                    .get(v.map_id)
                    .map(|p| project::visible(p, v, &regions, &enabled))
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
            let dbg = (shown && debug).then(|| match &view {
                Some(v) => format!(
                    "{} votes={} s={:.3} {}ms markers={}",
                    v.map_id,
                    v.votes,
                    v.ref_to_screen.s,
                    last_ms,
                    points.len()
                ),
                None => format!("no map ({}ms)", last_ms),
            });
            let frame = Frame {
                points: &points,
                view: if shown { view.as_ref() } else { None },
                viewport: regions.viewport,
                debug: dbg,
                hint: if shown { hint.clone() } else { None },
            };
            render::draw(&mut pix, &cfg, &frame, text.as_ref());
            overlay.present(&pix);
            dirty = false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn stale_restart_is_throttled_harder_while_closed() {
        let t0 = Instant::now();
        assert!(should_restart_stale(true, false, None, t0));
        assert!(!should_restart_stale(false, true, None, t0));
        let t1 = t0 + Duration::from_secs(1);
        assert!(should_restart_stale(true, true, Some(t0), t1));
        assert!(!should_restart_stale(true, false, Some(t0), t1));
        assert!(should_restart_stale(true, false, Some(t0), t0 + STALE_RESTART_CLOSED));
    }

    use super::*;

    #[test]
    fn scale_regions_scales_all_rects() {
        let r = Config::default().regions;
        let scaled = scale_regions(&r, 3840.0, 2160.0);
        assert_eq!(scaled.tab, r.tab.scaled(3840.0, 2160.0));
        assert_eq!(scaled.viewport, r.viewport.scaled(3840.0, 2160.0));
        assert_eq!(scaled.detect, r.detect.scaled(3840.0, 2160.0));
        assert_eq!(scaled.panels.len(), r.panels.len());
        for (got, orig) in scaled.panels.iter().zip(r.panels.iter()) {
            assert_eq!(*got, orig.scaled(3840.0, 2160.0));
        }
    }

    #[test]
    fn restart_throttle_enforces_cooldown() {
        let t0 = Instant::now();
        assert!(!should_attempt_restart(false, None, t0));
        assert!(should_attempt_restart(true, None, t0));
        assert!(!should_attempt_restart(true, Some(t0), t0 + Duration::from_millis(1999)));
        assert!(should_attempt_restart(true, Some(t0), t0 + Duration::from_secs(2)));
    }
}
