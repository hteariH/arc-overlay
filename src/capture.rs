use image::GrayImage;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};
use windows_capture::{
    capture::{CaptureControl, Context, GraphicsCaptureApiHandler},
    frame::Frame,
    graphics_capture_api::InternalCaptureControl,
    monitor::Monitor,
    settings::{
        ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
        MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
    },
};

pub fn bgra_to_gray(buf: &[u8], w: u32, h: u32) -> GrayImage {
    let mut out = GrayImage::new(w, h);
    for (dst, px) in out.as_mut().iter_mut().zip(buf.chunks_exact(4)) {
        // integer BT.601: (77 R + 150 G + 29 B) >> 8
        *dst = ((77 * px[2] as u32 + 150 * px[1] as u32 + 29 * px[0] as u32) >> 8) as u8;
    }
    out
}

struct Shared {
    want: AtomicBool,
    closed: AtomicBool,
    /// A frame arrived while nobody asked for one, so the screen changed after the last frame
    /// we delivered. Cleared when a frame is delivered.
    missed: AtomicBool,
    tx: Mutex<mpsc::SyncSender<GrayImage>>,
}

struct Handler {
    shared: Arc<Shared>,
    scratch: Vec<u8>,
}

impl GraphicsCaptureApiHandler for Handler {
    type Flags = Arc<Shared>;
    type Error = Box<dyn std::error::Error + Send + Sync>;

    fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
        Ok(Handler {
            shared: ctx.flags,
            scratch: Vec::new(),
        })
    }

    fn on_frame_arrived(
        &mut self,
        frame: &mut Frame,
        _c: InternalCaptureControl,
    ) -> Result<(), Self::Error> {
        if !self.shared.want.swap(false, Ordering::AcqRel) {
            self.shared.missed.store(true, Ordering::Release);
            return Ok(());
        }
        self.shared.missed.store(false, Ordering::Release);
        // windows-capture stops the session without calling on_closed when this returns Err,
        // so mark it closed here too.
        let fb = match frame.buffer() {
            Ok(fb) => fb,
            Err(e) => {
                self.shared.closed.store(true, Ordering::Release);
                return Err(e.into());
            }
        };
        let (w, h) = (fb.width(), fb.height());
        let raw = fb.as_nopadding_buffer(&mut self.scratch);
        let gray = bgra_to_gray(raw, w, h);
        let _ = self.shared.tx.lock().unwrap().try_send(gray);
        Ok(())
    }

    fn on_closed(&mut self) -> Result<(), Self::Error> {
        log::warn!("capture closed");
        self.shared.closed.store(true, Ordering::Release);
        Ok(())
    }
}

pub struct Capturer {
    shared: Arc<Shared>,
    rx: mpsc::Receiver<GrayImage>,
    control: Option<CaptureControl<Handler, Box<dyn std::error::Error + Send + Sync>>>,
}

impl Capturer {
    pub fn start_primary() -> anyhow::Result<Capturer> {
        let (tx, rx) = mpsc::sync_channel(1);
        let shared = Arc::new(Shared {
            want: AtomicBool::new(true),
            closed: AtomicBool::new(false),
            missed: AtomicBool::new(false),
            tx: Mutex::new(tx),
        });
        let settings = Settings::new(
            Monitor::primary()?,
            CursorCaptureSettings::WithoutCursor,
            DrawBorderSettings::WithoutBorder,
            SecondaryWindowSettings::Default,
            MinimumUpdateIntervalSettings::Custom(Duration::from_millis(30)),
            DirtyRegionSettings::Default,
            ColorFormat::Bgra8,
            shared.clone(),
        );
        let control = Handler::start_free_threaded(settings)
            .map_err(|e| anyhow::anyhow!("capture start: {e}"))?;
        Ok(Capturer {
            shared,
            rx,
            control: Some(control),
        })
    }

    /// Request the next frame. WGC only delivers frames when the screen changes; on a static
    /// screen this returns None after `timeout`, and the caller keeps its previous result.
    /// Returns None immediately once the capture session has closed (see `is_closed`).
    pub fn grab(&self, timeout: Duration) -> Option<GrayImage> {
        if self.is_closed() {
            return None;
        }
        // No draining: every frame in the channel was requested (the session starts armed so
        // its first frame is kept; a frame that finished converting after a previous timeout is
        // still the newest one, since any later frame would have set `missed`).
        if let Ok(late) = self.rx.try_recv() {
            return Some(late); // a buffered frame would make the armed one hit a full channel
        }
        self.shared.want.store(true, Ordering::Release);
        let got = self.rx.recv_timeout(timeout).ok();
        // Always disarm: on timeout, and also when the frame we got was one already in flight
        // when we armed (then the callback never consumed our request).
        self.shared.want.store(false, Ordering::Release);
        got
    }

    /// True when the screen changed after the last delivered frame but no frame is coming
    /// (WGC sends nothing more on a static screen). The caller should restart the capturer:
    /// a new session always delivers its first frame.
    pub fn is_stale(&self) -> bool {
        self.shared.missed.load(Ordering::Acquire)
    }

    /// True after Windows ended the capture session, or after the capture thread exited by any
    /// other route (e.g. an error without `on_closed`); the caller should restart the capturer.
    pub fn is_closed(&self) -> bool {
        self.shared.closed.load(Ordering::Acquire)
            || self
                .control
                .as_ref()
                .is_none_or(CaptureControl::is_finished)
    }
}

impl Drop for Capturer {
    fn drop(&mut self) {
        if let Some(control) = self.control.take() {
            if let Err(e) = control.stop() {
                log::debug!("capture stop: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_bgra_to_luma() {
        // white, black, pure red (B,G,R,A order)
        let buf = [255, 255, 255, 255, 0, 0, 0, 255, 0, 0, 255, 255];
        let g = bgra_to_gray(&buf, 3, 1);
        assert_eq!(g.get_pixel(0, 0).0[0], 255);
        assert_eq!(g.get_pixel(1, 0).0[0], 0);
        assert_eq!(g.get_pixel(2, 0).0[0], 76); // 0.299*255 ≈ 76
    }

    #[test]
    fn converts_green_blue_and_multidim() {
        // 2x2 image in B,G,R,A order:
        // (0,0)=pure green, (1,0)=pure blue, (0,1)=mid gray, (1,1)=red with zero alpha
        let buf = [
            0, 255, 0, 255, 255, 0, 0, 255, 128, 128, 128, 255, 0, 0, 255, 0,
        ];
        let g = bgra_to_gray(&buf, 2, 2);
        assert_eq!(g.get_pixel(0, 0).0[0], 149); // (150 * 255) >> 8
        assert_eq!(g.get_pixel(1, 0).0[0], 28); // (29 * 255) >> 8
        assert_eq!(g.get_pixel(0, 1).0[0], 128);
        assert_eq!(g.get_pixel(1, 1).0[0], 76); // alpha ignored
    }
}
