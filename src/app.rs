use crate::{
    capture::Capturer,
    catalog::{Catalog, Legend},
    config::{Regions, SharedConfig},
    detector::{Detection, Detector},
    fetch::{self, HttpTileSource},
    geom::{CoordMap, Rect},
    hotkeys::Hotkeys,
    ipc,
    mapkeys::{self, Burst},
    maps, markers,
    overlay::Overlay,
    project::{self, MapView, PreparedMap},
    render::{self, Frame},
    selection::Selection,
    sprites::Sprites,
    text::Text,
    tray::{Tray, TrayAction},
};
use anyhow::Context;
use std::{
    collections::HashMap,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

const CAPTURE_RESTART_COOLDOWN: Duration = Duration::from_secs(2);
/// Detect interval while the map is open but not recognised (each try scans every map):
/// starts at `UNKNOWN_RETRY_MS` and doubles per consecutive `Unknown` up to the cap.
const UNKNOWN_RETRY_MS: u64 = 250;
const UNKNOWN_RETRY_MAX_MS: u64 = 2000;
/// A new detection only replaces the shown view when it moves a viewport corner by more than
/// this many screen pixels or changes the scale by more than `REDRAW_MIN_SCALE` (relative).
/// Refits of a static map differ by sub-pixel amounts; redrawing them costs a full-window
/// update and makes markers shimmer.
const REDRAW_MIN_PX: f64 = 1.0;
const REDRAW_MIN_SCALE: f64 = 0.001;

/// Retry interval after `consecutive` `Unknown` results in a row (1 = the first one).
fn unknown_retry_ms(consecutive: u32) -> u64 {
    let doublings = consecutive.saturating_sub(1).min(16);
    (UNKNOWN_RETRY_MS << doublings).min(UNKNOWN_RETRY_MAX_MS)
}

/// True when `new` should replace `old` on screen: the map appeared, vanished or changed, or
/// the transform moved a viewport corner by more than `REDRAW_MIN_PX` / the scale by more than
/// `REDRAW_MIN_SCALE`.
fn view_changed(old: Option<&MapView>, new: Option<&MapView>, viewport: &Rect) -> bool {
    match (old, new) {
        (None, None) => false,
        (Some(a), Some(b)) if a.map_id == b.map_id => {
            let (sa, sb) = (&a.ref_to_screen, &b.ref_to_screen);
            if (sb.s / sa.s - 1.0).abs() > REDRAW_MIN_SCALE {
                return true;
            }
            // Where each viewport corner's map point lands under the new transform.
            let old_to_new = sa.inverse().then(sb);
            [
                (viewport.x0, viewport.y0),
                (viewport.x1, viewport.y0),
                (viewport.x0, viewport.y1),
                (viewport.x1, viewport.y1),
            ]
            .into_iter()
            .any(|p| {
                let q = old_to_new.apply(p);
                (q.0 - p.0).hypot(q.1 - p.1) > REDRAW_MIN_PX
            })
        }
        _ => true,
    }
}
/// Minimum gap between stale-session restarts: short while markers are on screen (a stuck
/// marker set is the visible failure), long otherwise (a blinking caret on a static desktop
/// would otherwise restart the session every detect interval).
const STALE_RESTART_OPEN: Duration = Duration::from_millis(500);
const STALE_RESTART_CLOSED: Duration = Duration::from_secs(5);

fn should_restart_stale(stale: bool, open: bool, last: Option<Instant>, now: Instant) -> bool {
    let gap = if open {
        STALE_RESTART_OPEN
    } else {
        STALE_RESTART_CLOSED
    };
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
    closed
        && last_restart.is_none_or(|t| now.saturating_duration_since(t) >= CAPTURE_RESTART_COOLDOWN)
}

/// Messages from the background data download to the main loop.
enum DownloadMsg {
    Progress(String, usize, usize),
    Done(fetch::FetchAllStats),
}

struct Download {
    rx: mpsc::Receiver<DownloadMsg>,
    /// Set on exit so the thread stops before starting another map.
    cancel: Arc<AtomicBool>,
}

/// Starts `fetch_all` on a background thread; messages arrive on the returned receiver.
fn start_download(data: &Path) -> Download {
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let data = data.to_path_buf();
    let spawned = std::thread::Builder::new()
        .name("data-download".into())
        .spawn({
            let tx = tx.clone();
            let cancel = cancel.clone();
            move || {
                let src = HttpTileSource::new();
                let stats =
                    fetch::fetch_all_cancellable(&data, &src, false, &cancel, &mut |id, i, n| {
                        let _ = tx.send(DownloadMsg::Progress(id.to_string(), i, n));
                    });
                let _ = tx.send(DownloadMsg::Done(stats));
            }
        });
    if let Err(e) = spawned {
        log::error!("cannot start the download thread: {e}");
        // Dropping `tx` here disconnects the receiver, which the main loop treats as a failure.
    }
    Download { rx, cancel }
}

/// Tooltip text once a download finished without anything new.
fn download_tooltip(stats: &fetch::FetchAllStats, total_maps: usize) -> &'static str {
    if stats.maps_failed >= total_maps {
        "arc-overlay \u{2014} data update failed (see log)"
    } else if stats.maps_failed > 0 || stats.icons.failed > 0 {
        "arc-overlay \u{2014} map data update incomplete (see log)"
    } else {
        "arc-overlay \u{2014} map data is up to date"
    }
}

/// Tooltip while a download step runs.
fn progress_tooltip(id: &str, i: usize, n: usize) -> String {
    if id == "icons" {
        "arc-overlay \u{2014} downloading icons".to_string()
    } else {
        format!("arc-overlay \u{2014} downloading {id} ({i}/{n})")
    }
}

/// Parses `map_keys` and (re-)registers Raw Input for them; failure only warns.
fn apply_map_keys(overlay: &Overlay, map_keys: &[String], startup: bool) {
    let vks: Vec<u16> = map_keys
        .iter()
        .filter_map(|n| {
            let vk = mapkeys::parse_key(n);
            if vk.is_none() {
                log::warn!("map_keys: unknown key name {n:?}, ignored");
            }
            vk
        })
        .collect();
    if vks.is_empty() && startup {
        return;
    }
    match overlay.register_raw_input(&vks) {
        Ok((kb, mouse)) => log::info!(
            "raw input registered: keyboard={kb} mouse={mouse} ({} keys)",
            vks.len()
        ),
        Err(e) => log::warn!("raw input unavailable: {e:#} (map key trigger disabled)"),
    }
}

pub fn run(exe_dir: &Path) -> anyhow::Result<()> {
    let mut shared = SharedConfig::load(&exe_dir.join("config.toml"))?;
    let data = exe_dir.join("data");
    log::info!(
        "loading map data from {} (takes a few seconds)...",
        data.display()
    );
    let t_load = Instant::now();
    let mut auto_download = false;
    let mut detector = match Detector::load(&data) {
        Ok(d) => d,
        Err(e) => {
            log::debug!("{e:#}");
            log::warn!(
                "no map data in {}; starting without it and downloading it now",
                data.display()
            );
            auto_download = true;
            Detector::empty()
        }
    };
    let mut loaded: Vec<(&'static str, Vec<markers::Marker>, CoordMap)> = Vec::new();
    for id in detector.loaded_maps() {
        match maps::load_map(&data, id) {
            Ok((ms, coord)) => loaded.push((id, ms, coord)),
            Err(e) => log::error!("{id}: markers: {e:#}"),
        }
    }
    let catalog = Catalog::embedded();
    let legend = Legend::build(&catalog, loaded.iter().flat_map(|(_, ms, _)| ms.iter()));
    let prepared: HashMap<&'static str, PreparedMap> = loaded
        .iter()
        .map(|(id, ms, coord)| {
            let p = PreparedMap::new(ms, *coord, &legend);
            log::info!("{id}: {} markers", p.markers.len());
            (*id, p)
        })
        .collect();
    log::info!("legend: {} marker types", legend.entries.len());
    log::info!("map data loaded in {:.1?}", t_load.elapsed());
    let mut overlay = Overlay::new()?;
    let (w, h) = overlay.size();
    let regions = scale_regions(&shared.cfg.regions, w as f64, h as f64);
    let hotkeys = Hotkeys::register(&shared.cfg)?;
    // Without maps nothing can be detected, so don't capture the screen at all.
    let has_maps = !detector.loaded_maps().is_empty();
    let mut capturer: Option<Capturer> = if has_maps {
        Some(Capturer::start_primary()?)
    } else {
        None
    };
    let mut last_restart: Option<Instant> = None;
    let mut last_stale_restart: Option<Instant> = None;
    let text = Text::load();
    let mut pix = tiny_skia::Pixmap::new(w, h).ok_or_else(|| anyhow::anyhow!("pixmap {w}x{h}"))?;
    let sprites = Sprites::build(
        &legend,
        &data.join("icons"),
        shared.cfg.marker_size() * h as f32 / 2160.0,
    );
    let mut sel = Selection::new(&shared.cfg.show, &legend);
    let mut debug = false;
    let mut view: Option<MapView> = None;
    let mut hint: Option<String> = None;
    let mut dirty = true;
    let mut next = Instant::now();
    let mut last_ms = 0u128;
    let mut unknown_streak = 0u32;
    // Created on this thread: `overlay.pump()` dispatches the tray window's messages.
    let tray = match Tray::new(
        &legend,
        &sel,
        debug,
        &shared.cfg.hotkeys,
        &shared.cfg.map_keys,
    ) {
        Ok(t) => Some(t),
        Err(e) => {
            log::warn!("tray unavailable: {e:#} (hotkeys still work)");
            None
        }
    };
    detector.enable_tab_learning(data.join("map_tab_learned.png"));
    let mut burst = Burst::default();
    log::info!("map keys: {:?}", shared.cfg.map_keys);
    apply_map_keys(&overlay, &shared.cfg.map_keys, true);
    let mut tip_map: Option<&'static str> = None;
    let mut download: Option<Download> = None;
    let mut relaunch = false;
    if auto_download {
        download = Some(start_download(&data));
        if let Some(t) = &tray {
            t.set_updating(true);
        }
    }
    let update_event = match ipc::NamedEvent::create(ipc::UPDATE_EVENT) {
        Ok(e) => Some(e),
        Err(e) => {
            log::warn!("settings update event unavailable: {e:#}");
            None
        }
    };
    let mut last_cfg_check = Instant::now();
    log::info!("running: {}x{}, maps {:?}", w, h, detector.loaded_maps());

    while overlay.pump() {
        if last_cfg_check.elapsed() >= CONFIG_POLL {
            last_cfg_check = Instant::now();
            if apply_external_config(
                &mut shared,
                &legend,
                &mut sel,
                &overlay,
                tray.as_ref(),
                debug,
            ) {
                dirty = true;
                next = Instant::now();
            }
        }
        if update_event.as_ref().is_some_and(ipc::NamedEvent::take) {
            log::info!("settings window: updating map data");
            begin_update(&mut download, &data, tray.as_ref());
        }
        let actions: Vec<TrayAction> = hotkeys
            .poll()
            .into_iter()
            .map(TrayAction::from)
            .chain(tray.as_ref().map(Tray::poll).unwrap_or_default())
            .collect();
        if !actions.is_empty()
            && apply_external_config(
                &mut shared,
                &legend,
                &mut sel,
                &overlay,
                tray.as_ref(),
                debug,
            )
        {
            dirty = true;
            next = Instant::now();
        }
        let mut exit = false;
        for a in actions {
            let mut changed = true;
            match a {
                TrayAction::ToggleOverlay => {
                    sel.set_overlay(!sel.overlay());
                    next = Instant::now(); // re-detect right away instead of showing a stale view
                }
                TrayAction::ToggleDebug => {
                    debug = !debug;
                    changed = false;
                }
                TrayAction::ToggleCategory(c) => sel.toggle_category(&c),
                TrayAction::SetEntry(i, on) => sel.set_entry(i, on),
                TrayAction::SetAll(c, on) => sel.set_all(&c, on),
                TrayAction::SetMapKey(k, on) => {
                    shared.cfg.map_keys = mapkeys::toggle_key(&shared.cfg.map_keys, &k, on);
                    log::info!("map keys: {:?}", shared.cfg.map_keys);
                    apply_map_keys(&overlay, &shared.cfg.map_keys, false);
                }
                TrayAction::UpdateData => {
                    changed = false;
                    log::info!("tray: updating map data");
                    begin_update(&mut download, &data, tray.as_ref());
                }
                TrayAction::OpenSettings => {
                    changed = false;
                    if let Err(e) = ipc::spawn_settings(exe_dir) {
                        log::warn!("cannot open settings: {e:#}");
                        if let Some(t) = &tray {
                            t.set_tooltip("arc-overlay \u{2014} cannot open settings");
                        }
                    }
                }
                TrayAction::OpenDataFolder => {
                    changed = false;
                    if let Err(e) = std::process::Command::new("explorer").arg(&data).spawn() {
                        log::warn!("cannot open {}: {e}", data.display());
                    }
                }
                TrayAction::Exit => {
                    changed = false;
                    exit = true;
                }
            }
            if changed {
                shared.cfg.show = sel.to_show();
                if let Err(e) = shared.save() {
                    log::warn!("cannot save {}: {e:#}", shared.path().display());
                }
            }
            if let Some(t) = &tray {
                t.sync(&sel, debug, &shared.cfg.map_keys);
            }
            dirty = true;
        }
        if exit {
            break;
        }
        if let Some(dl) = &download {
            let mut finished = None;
            loop {
                match dl.rx.try_recv() {
                    Ok(DownloadMsg::Progress(id, i, n)) => {
                        if let Some(t) = &tray {
                            t.set_tooltip(&progress_tooltip(&id, i, n));
                        }
                    }
                    Ok(DownloadMsg::Done(stats)) => {
                        finished = Some(Some(stats));
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        log::error!("data download thread ended unexpectedly");
                        finished = Some(None);
                        break;
                    }
                }
            }
            if let Some(result) = finished {
                download = None;
                if let Some(t) = &tray {
                    t.set_updating(false);
                }
                match result {
                    Some(stats) if stats.changed() => {
                        log::info!("map data updated ({stats:?}); relaunching");
                        relaunch = true;
                        break;
                    }
                    Some(stats) => {
                        log::info!("map data download finished, nothing new ({stats:?})");
                        if let Some(t) = &tray {
                            t.set_tooltip(download_tooltip(&stats, maps::MAPS.len()));
                        }
                    }
                    None => {
                        if let Some(t) = &tray {
                            t.set_tooltip("arc-overlay \u{2014} data update failed (see log)");
                        }
                    }
                }
            }
        }
        let now = Instant::now();
        let closed = capturer.as_ref().is_none_or(Capturer::is_closed);
        if should_attempt_restart(closed && has_maps, last_restart, now) {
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
        let shown = sel.overlay();
        if overlay.take_key_trigger() && shown {
            // A press while a map is shown is most likely a close: re-check now, no burst.
            if view.is_none() {
                burst.trigger(now);
            }
            next = now;
        }
        if shown && has_maps && Instant::now() >= next {
            let open_before = view.is_some() || hint.is_some();
            let mut grabbed = capturer
                .as_ref()
                .and_then(|c| c.grab(Duration::from_millis(100)));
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
                let (v, hnt) = match detector.detect(
                    &screen,
                    &regions,
                    mapkeys::blind_allowed(
                        shared.cfg.blind_detect,
                        burst.active(Instant::now()),
                        view.is_some(),
                    ),
                ) {
                    Detection::Found(v) => {
                        unknown_streak = 0;
                        (Some(v), None)
                    }
                    Detection::Unknown => {
                        unknown_streak = unknown_streak.saturating_add(1);
                        (None, Some("arc-overlay: map not recognised".to_string()))
                    }
                    Detection::Closed => {
                        unknown_streak = 0;
                        (None, None)
                    }
                };
                last_ms = t.elapsed().as_millis();
                if view_changed(view.as_ref(), v.as_ref(), &regions.viewport) {
                    view = v;
                    dirty = true;
                } else if let (Some(old), Some(new)) = (view.as_mut(), v) {
                    old.votes = new.votes; // keep the shown transform; votes only feed debug text
                }
                if hnt != hint || debug {
                    dirty = true;
                }
                hint = hnt;
            }
            // Unrecognised map: a full scan of every map; retry at a slower pace than tracking,
            // backing off while it stays unrecognised (e.g. underground layers).
            let interval = if burst.active(Instant::now()) && view.is_none() {
                shared
                    .cfg
                    .detect_interval_ms_open
                    .max(mapkeys::BURST_MIN_INTERVAL_MS)
            } else if view.is_some() || (open_before && hint.is_none()) {
                shared.cfg.detect_interval_ms_open
            } else if hint.is_some() {
                unknown_retry_ms(unknown_streak).max(shared.cfg.detect_interval_ms_open)
            } else {
                shared.cfg.detect_interval_ms_closed
            };
            next = Instant::now() + Duration::from_millis(interval);
        }
        let shown_map = view.as_ref().map(|v| v.map_id);
        // Keep the download progress / result tooltip visible while a download runs.
        if shown_map != tip_map && download.is_none() {
            tip_map = shown_map;
            if let Some(t) = &tray {
                t.set_tooltip(&match shown_map {
                    Some(id) => format!("arc-overlay \u{2014} {id}"),
                    None => "arc-overlay \u{2014} map closed".to_string(),
                });
            }
        }
        if dirty {
            let points = match (shown, &view) {
                (true, Some(v)) => prepared
                    .get(v.map_id)
                    .map(|p| project::visible(p, v, &regions, &sel))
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
                panels: &regions.panels,
                debug: dbg,
                hint: if shown { hint.clone() } else { None },
            };
            render::draw(&mut pix, &sprites, &frame, text.as_ref());
            overlay.present(&pix);
            dirty = false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    if let Some(dl) = &download {
        dl.cancel.store(true, Ordering::Relaxed);
    }
    // Edits are saved as they happen; this only catches stragglers. Never overwrite a newer
    // external edit (from the settings window) with our stale selection.
    if !shared.refresh() {
        shared.cfg.show = sel.to_show();
        if let Err(e) = shared.save() {
            log::warn!("cannot save {}: {e:#}", shared.path().display());
        }
    }
    if relaunch {
        // Release the overlay window, tray icon, hotkeys and capture session first so the new
        // instance can take them.
        drop(overlay);
        drop(tray);
        drop(hotkeys);
        drop(capturer);
        relaunch_self(exe_dir).map_err(|e| {
            anyhow::anyhow!("map data was updated but arc-overlay could not restart itself: {e:#}")
        })?;
    }
    Ok(())
}

/// How often `config.toml` is checked for edits by another process.
const CONFIG_POLL: Duration = Duration::from_millis(500);

/// Starts a map-data download unless one is already running.
fn begin_update(download: &mut Option<Download>, data: &Path, tray: Option<&Tray>) {
    if download.is_none() {
        *download = Some(start_download(data));
        if let Some(t) = tray {
            t.set_updating(true);
        }
    }
}

/// Picks up `config.toml` changes made by another process (the settings window): the shown
/// selection and map keys. True when something was applied.
fn apply_external_config(
    shared: &mut SharedConfig,
    legend: &Legend,
    sel: &mut Selection,
    overlay: &Overlay,
    tray: Option<&Tray>,
    debug: bool,
) -> bool {
    let old_keys = shared.cfg.map_keys.clone();
    if !shared.refresh() {
        return false;
    }
    *sel = Selection::new(&shared.cfg.show, legend);
    if shared.cfg.map_keys != old_keys {
        log::info!("map keys: {:?}", shared.cfg.map_keys);
        apply_map_keys(overlay, &shared.cfg.map_keys, false);
    }
    if let Some(t) = tray {
        t.sync(sel, debug, &shared.cfg.map_keys);
    }
    log::info!("config.toml changed on disk; applied show + map_keys");
    true
}

fn relaunch_self(exe_dir: &Path) -> anyhow::Result<()> {
    let exe = std::env::current_exe().context("current_exe")?;
    let child = std::process::Command::new(&exe)
        .current_dir(exe_dir)
        .spawn()
        .with_context(|| format!("starting {}", exe.display()))?;
    log::info!("relaunched {} (pid {})", exe.display(), child.id());
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn download_tooltips() {
        let stats = |maps_failed, icons_failed| fetch::FetchAllStats {
            maps_updated: 0,
            maps_skipped: 7 - maps_failed,
            maps_failed,
            icons: fetch::IconStats {
                downloaded: 0,
                skipped: 0,
                failed: icons_failed,
            },
        };
        assert!(download_tooltip(&stats(0, 0), 7).ends_with("up to date"));
        assert!(download_tooltip(&stats(2, 0), 7).contains("incomplete"));
        assert!(download_tooltip(&stats(0, 3), 7).contains("incomplete"));
        assert!(download_tooltip(&stats(7, 0), 7).contains("failed"));
        assert_eq!(
            progress_tooltip("icons", 7, 7),
            "arc-overlay \u{2014} downloading icons"
        );
        assert!(progress_tooltip("dam", 1, 7).ends_with("dam (1/7)"));
    }

    #[test]
    fn stale_restart_is_throttled_harder_while_closed() {
        let t0 = Instant::now();
        assert!(should_restart_stale(true, false, None, t0));
        assert!(!should_restart_stale(false, true, None, t0));
        let t1 = t0 + Duration::from_secs(1);
        assert!(should_restart_stale(true, true, Some(t0), t1));
        assert!(!should_restart_stale(true, false, Some(t0), t1));
        assert!(should_restart_stale(
            true,
            false,
            Some(t0),
            t0 + STALE_RESTART_CLOSED
        ));
    }

    use super::*;
    use crate::config::Config;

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
    fn unknown_retry_backs_off_to_cap() {
        let got: Vec<u64> = (1..=6).map(unknown_retry_ms).collect();
        assert_eq!(got, vec![250, 500, 1000, 2000, 2000, 2000]);
        assert_eq!(unknown_retry_ms(0), 250);
        assert_eq!(unknown_retry_ms(u32::MAX), 2000);
    }

    fn mv(map_id: &'static str, s: f64, tx: f64, ty: f64) -> MapView {
        MapView {
            map_id,
            ref_to_screen: crate::geom::Similarity { s, tx, ty },
            votes: 100,
        }
    }

    #[test]
    fn view_change_ignores_subpixel_refits() {
        let vp = crate::geom::Rect {
            x0: 400.0,
            y0: 200.0,
            x1: 3400.0,
            y1: 2000.0,
        };
        let a = mv("dam", 1.8, -300.0, 100.0);
        assert!(view_changed(None, Some(&a), &vp));
        assert!(view_changed(Some(&a), None, &vp));
        assert!(!view_changed(None, None, &vp));
        // tiny refit: 0.3 px shift and 0.005 % scale change
        assert!(!view_changed(
            Some(&a),
            Some(&mv("dam", 1.80009, -299.7, 100.2)),
            &vp
        ));
        // pan by 2 px
        assert!(view_changed(
            Some(&a),
            Some(&mv("dam", 1.8, -298.0, 100.0)),
            &vp
        ));
        // 0.2 % zoom
        assert!(view_changed(
            Some(&a),
            Some(&mv("dam", 1.8036, -300.0, 100.0)),
            &vp
        ));
        // other map, same transform
        assert!(view_changed(
            Some(&a),
            Some(&mv("spaceport", 1.8, -300.0, 100.0)),
            &vp
        ));
    }

    #[test]
    fn restart_throttle_enforces_cooldown() {
        let t0 = Instant::now();
        assert!(!should_attempt_restart(false, None, t0));
        assert!(should_attempt_restart(true, None, t0));
        assert!(!should_attempt_restart(
            true,
            Some(t0),
            t0 + Duration::from_millis(1999)
        ));
        assert!(should_attempt_restart(
            true,
            Some(t0),
            t0 + Duration::from_secs(2)
        ));
    }
}
