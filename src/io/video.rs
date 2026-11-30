//! Screen recording of a layer to an H.264 `.mp4`.
//!
//! The UI thread only decides when a frame is due and hands a copy of the document to a worker
//! thread. The worker renders the layer with the same offscreen renderer as PNG export and feeds
//! the system encoder (AVFoundation on macOS). When the worker falls behind, frames are dropped
//! and the capture rate steps down instead of stalling the UI.

use crate::model::{Color, Document, NodeId};
use crate::render::gpu::Headless;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

#[cfg(target_os = "macos")]
use super::video_avf::Encoder;

/// Whether this build can encode video.
pub const SUPPORTED: bool = cfg!(target_os = "macos");
/// Why the Record button is disabled when `SUPPORTED` is false.
pub const UNSUPPORTED_HINT: &str = "Video export needs macOS for now";
/// Recordings stop on their own after this long.
pub const MAX_MS: i64 = 60_000;
/// Longest edge of a recorded frame, in pixels.
pub const MAX_EDGE: f64 = 3840.0;
/// Capture rates, best first. A recording starts at the first and steps down under load.
pub const FPS_STEPS: [u32; 5] = [30, 20, 15, 10, 5];
/// Frames the worker may hold before the UI thread starts dropping.
const MAX_IN_FLIGHT: usize = 2;
/// Consecutive on-time frames before the rate steps back up.
const RECOVER_AFTER: u32 = 90;

#[cfg(not(target_os = "macos"))]
struct Encoder;
#[cfg(not(target_os = "macos"))]
impl Encoder {
    fn create(_: &std::path::Path, _: u32, _: u32) -> Result<Self, String> {
        Err(UNSUPPORTED_HINT.into())
    }
    fn append(&mut self, _: &image::RgbaImage, _: i64) -> Result<(), String> {
        Err(UNSUPPORTED_HINT.into())
    }
    fn finish(self, _: i64) -> Result<(), String> {
        Err(UNSUPPORTED_HINT.into())
    }
    fn cancel(self) {}
}

/// Decides when the next frame is due and lowers the rate when the encoder cannot keep up.
#[derive(Debug, Clone)]
pub struct Pacer {
    step: usize,
    next_due_ms: i64,
    on_time: u32,
}

impl Default for Pacer {
    fn default() -> Self {
        Self::new()
    }
}

impl Pacer {
    pub fn new() -> Self {
        Pacer {
            step: 0,
            next_due_ms: 0,
            on_time: 0,
        }
    }
    pub fn fps(&self) -> u32 {
        FPS_STEPS[self.step]
    }
    pub fn interval_ms(&self) -> i64 {
        1000 / self.fps() as i64
    }
    pub fn due(&self, now_ms: i64) -> bool {
        now_ms >= self.next_due_ms
    }
    pub fn next_due_ms(&self) -> i64 {
        self.next_due_ms
    }
    /// A frame was captured at `now_ms`. Schedules the next one without bursting to catch up.
    pub fn captured(&mut self, now_ms: i64) {
        self.next_due_ms += self.interval_ms();
        if self.next_due_ms <= now_ms {
            self.next_due_ms = now_ms + self.interval_ms();
        }
        self.on_time += 1;
        if self.on_time >= RECOVER_AFTER && self.step > 0 {
            self.step -= 1;
            self.on_time = 0;
        }
    }
    /// The worker had no room: skip this frame and capture less often.
    pub fn backlog(&mut self, now_ms: i64) {
        self.on_time = 0;
        if self.step + 1 < FPS_STEPS.len() {
            self.step += 1;
        }
        self.next_due_ms = now_ms + self.interval_ms();
    }
}

/// What the recorder should do at a moment in time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tick {
    Wait,
    Capture,
    /// The length cap is reached: stop and save.
    CapReached,
}

/// Pacing plus the length cap for one recording.
#[derive(Debug, Clone, Default)]
pub struct Timeline {
    pub pacer: Pacer,
}

impl Timeline {
    pub fn tick(&self, now_ms: i64) -> Tick {
        if now_ms >= MAX_MS {
            Tick::CapReached
        } else if self.pacer.due(now_ms) {
            Tick::Capture
        } else {
            Tick::Wait
        }
    }
}

/// Recorder state shown by the Style panel.
#[derive(Debug, Clone, Default)]
pub struct VideoUi {
    /// 1 or 2: pixels per layout unit, as for PNG export.
    pub scale: u8,
    /// Set while recording.
    pub started: Option<Instant>,
}

impl VideoUi {
    pub fn scale(&self) -> u8 {
        if self.scale == 2 { 2 } else { 1 }
    }
    pub fn recording(&self) -> bool {
        self.started.is_some()
    }
    /// The request a press of the Record / Stop button makes.
    pub fn press(&self) -> crate::editor::AppRequest {
        if self.recording() {
            crate::editor::AppRequest::StopVideo
        } else {
            crate::editor::AppRequest::RecordVideo {
                scale: self.scale(),
            }
        }
    }
    pub fn elapsed_ms(&self) -> i64 {
        self.started
            .map_or(0, |s| s.elapsed().as_millis().min(MAX_MS as u128) as i64)
    }
}

/// `m:ss` for the elapsed timer.
pub fn clock(ms: i64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

enum Msg {
    Frame(Box<Job>),
    Finish(i64),
    Cancel,
}

struct Job {
    doc: Document,
    roots: Vec<NodeId>,
    pts_ms: i64,
}

/// A recording in progress.
pub struct Recorder {
    tx: SyncSender<Msg>,
    worker: JoinHandle<Result<(), String>>,
    in_flight: Arc<AtomicUsize>,
    pub timeline: Timeline,
    started: Instant,
    pub page: usize,
    pub root: NodeId,
    scale: f64,
    tmp: PathBuf,
    last_pts: i64,
    error: Arc<Mutex<Option<String>>>,
}

/// Pixel scale and size for recording `roots`: capped at `MAX_EDGE`, rounded up to even
/// numbers (H.264 needs them).
pub fn plan(doc: &Document, roots: &[NodeId], scale: f64) -> Option<(f64, [u32; 2])> {
    let b = super::svg::export_bounds(doc, roots)?;
    let s = scale.min(MAX_EDGE / b.w.max(b.h)).max(1e-3);
    let even = |v: f64| ((v * s).ceil().max(2.0) as u32).div_ceil(2) * 2;
    Some((s, [even(b.w), even(b.h)]))
}

impl Recorder {
    /// Begin recording `root` on page `page` into a temporary file.
    pub fn start(
        gpu: Headless,
        doc: &Document,
        page: usize,
        root: NodeId,
        scale: f64,
    ) -> Result<Self, String> {
        if !SUPPORTED {
            return Err(UNSUPPORTED_HINT.into());
        }
        let (scale, size) = plan(doc, &[root], scale).ok_or("nothing to record")?;
        let tmp = std::env::temp_dir().join(format!(
            "sketch-recording-{}-{}.mp4",
            std::process::id(),
            root.0
        ));
        let (tx, rx) = sync_channel(MAX_IN_FLIGHT);
        let in_flight = Arc::new(AtomicUsize::new(0));
        let error = Arc::new(Mutex::new(None));
        let worker = {
            let (tmp, in_flight, error) = (tmp.clone(), in_flight.clone(), error.clone());
            std::thread::Builder::new()
                .name("video-encoder".into())
                .spawn(move || {
                    let r = work(gpu, rx, &tmp, scale, size, &in_flight);
                    if let Err(e) = &r {
                        *error.lock().unwrap() = Some(e.clone());
                    }
                    r
                })
                .map_err(|e| e.to_string())?
        };
        Ok(Recorder {
            tx,
            worker,
            in_flight,
            timeline: Timeline::default(),
            started: Instant::now(),
            page,
            root,
            scale,
            tmp,
            last_pts: -1,
            error,
        })
    }

    pub fn elapsed_ms(&self) -> i64 {
        self.started.elapsed().as_millis() as i64
    }

    /// When the UI loop should wake for the next frame.
    pub fn next_wake(&self) -> Instant {
        self.started
            + std::time::Duration::from_millis(self.timeline.pacer.next_due_ms().max(0) as u64)
    }

    /// A failure on the worker thread, if any.
    pub fn failed(&self) -> Option<String> {
        self.error.lock().unwrap().clone()
    }

    /// Capture a frame if one is due. `doc` is the page being recorded.
    pub fn tick(&mut self, doc: &Document) -> Tick {
        let now = self.elapsed_ms();
        let t = self.timeline.tick(now);
        if t != Tick::Capture {
            return t;
        }
        if self.in_flight.load(Ordering::Acquire) >= MAX_IN_FLIGHT || now <= self.last_pts {
            self.timeline.pacer.backlog(now);
            return Tick::Wait;
        }
        let job = Job {
            doc: doc.clone(),
            roots: vec![self.root],
            pts_ms: now,
        };
        self.in_flight.fetch_add(1, Ordering::AcqRel);
        if self.tx.try_send(Msg::Frame(Box::new(job))).is_ok() {
            self.last_pts = now;
            self.timeline.pacer.captured(now);
        } else {
            self.in_flight.fetch_sub(1, Ordering::AcqRel);
            self.timeline.pacer.backlog(now);
        }
        Tick::Wait
    }

    /// Finish the file and return its temporary path.
    pub fn finish(self) -> Result<PathBuf, String> {
        let end = self.elapsed_ms().max(self.last_pts + 1);
        let _ = self.tx.send(Msg::Finish(end));
        drop(self.tx);
        self.worker.join().map_err(|_| "encoder thread crashed")??;
        Ok(self.tmp)
    }

    /// Throw the recording away.
    pub fn cancel(self) {
        let _ = self.tx.send(Msg::Cancel);
        drop(self.tx);
        let _ = self.worker.join();
        let _ = std::fs::remove_file(&self.tmp);
    }

    pub fn scale(&self) -> f64 {
        self.scale
    }
}

fn work(
    gpu: Headless,
    rx: Receiver<Msg>,
    path: &std::path::Path,
    scale: f64,
    size: [u32; 2],
    in_flight: &AtomicUsize,
) -> Result<(), String> {
    let mut enc: Option<Encoder> = None;
    let mut frames = 0usize;
    let mut failure: Option<String> = None;
    while let Ok(msg) = rx.recv() {
        match msg {
            Msg::Frame(job) => {
                if failure.is_some() {
                    in_flight.fetch_sub(1, Ordering::AcqRel);
                    continue;
                }
                let r = (|| {
                    let mut img = crate::io::png::render(
                        &gpu,
                        &job.doc,
                        Some(&job.roots),
                        scale,
                        Some(Color::WHITE),
                    )?;
                    if img.dimensions() != (size[0], size[1]) {
                        // The layer was resized mid-recording: keep the file's size fixed.
                        img = image::imageops::resize(
                            &img,
                            size[0],
                            size[1],
                            image::imageops::FilterType::Triangle,
                        );
                    }
                    if enc.is_none() {
                        enc = Some(Encoder::create(path, size[0], size[1])?);
                    }
                    enc.as_mut().unwrap().append(&img, job.pts_ms)?;
                    frames += 1;
                    Ok::<(), String>(())
                })();
                in_flight.fetch_sub(1, Ordering::AcqRel);
                if let Err(e) = r {
                    failure = Some(e);
                }
            }
            Msg::Finish(end_ms) => {
                if let Some(e) = failure {
                    if let Some(enc) = enc {
                        enc.cancel();
                    }
                    return Err(e);
                }
                let enc = enc.ok_or("nothing was recorded")?;
                if frames == 0 {
                    enc.cancel();
                    return Err("nothing was recorded".into());
                }
                return enc.finish(end_ms);
            }
            Msg::Cancel => {
                if let Some(enc) = enc {
                    enc.cancel();
                }
                return Ok(());
            }
        }
    }
    if let Some(enc) = enc {
        enc.cancel();
    }
    Ok(())
}

/// Encode already-rendered frames (used by tests and tools): `(image, pts_ms)` pairs.
pub fn encode_frames(
    path: &std::path::Path,
    frames: &[(image::RgbaImage, i64)],
    end_ms: i64,
) -> Result<(), String> {
    let first = frames.first().ok_or("no frames")?;
    let mut enc = Encoder::create(path, first.0.width(), first.0.height())?;
    for (img, pts) in frames {
        enc.append(img, *pts)?;
    }
    enc.finish(end_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pacer_holds_30_fps_without_bursting() {
        let mut p = Pacer::new();
        assert!(p.due(0));
        p.captured(0);
        assert!(!p.due(20));
        assert!(p.due(33));
        // A late frame schedules from now, not a burst of catch-up frames.
        p.captured(200);
        assert!(!p.due(210));
        assert!(p.due(233));
    }

    #[test]
    fn pacer_steps_down_and_recovers() {
        let mut p = Pacer::new();
        p.backlog(100);
        assert_eq!(p.fps(), 20);
        for _ in 0..10 {
            p.backlog(100);
        }
        assert_eq!(p.fps(), 5);
        let mut t = 100;
        for _ in 0..RECOVER_AFTER {
            t += p.interval_ms();
            p.captured(t);
        }
        assert_eq!(p.fps(), 10);
    }

    #[test]
    fn timeline_caps_the_recording() {
        let mut t = Timeline::default();
        assert_eq!(t.tick(0), Tick::Capture);
        t.pacer.captured(0);
        assert_eq!(t.tick(10), Tick::Wait);
        assert_eq!(t.tick(40), Tick::Capture);
        assert_eq!(t.tick(MAX_MS), Tick::CapReached);
    }

    #[test]
    fn record_then_stop() {
        use crate::editor::AppRequest;
        let mut ui = VideoUi::default();
        assert_eq!(ui.press(), AppRequest::RecordVideo { scale: 1 });
        ui.scale = 2;
        assert_eq!(ui.press(), AppRequest::RecordVideo { scale: 2 });
        ui.started = Some(Instant::now());
        assert!(ui.recording());
        assert_eq!(ui.press(), AppRequest::StopVideo);
    }

    #[test]
    fn clock_formats_minutes_and_seconds() {
        assert_eq!(clock(0), "0:00");
        assert_eq!(clock(61_500), "1:01");
    }

    #[test]
    fn plan_rounds_up_to_even_and_caps() {
        let mut doc = Document::default();
        let id = doc.alloc_id();
        let n = crate::model::Node::new(
            id,
            crate::model::NodeKind::Frame { clip: true },
            crate::geom::Rect {
                x: 0.0,
                y: 0.0,
                w: 101.0,
                h: 51.0,
            },
        );
        doc.nodes.insert(id, n);
        doc.root.push(id);
        let (s, size) = plan(&doc, &[id], 1.0).unwrap();
        assert_eq!(s, 1.0);
        assert_eq!(size, [102, 52]);
        let (_, big) = plan(&doc, &[id], 100.0).unwrap();
        assert!(big[0] <= MAX_EDGE as u32 + 2);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn writes_an_mp4_on_macos() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".artifacts");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("video-test.mp4");
        let colors = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0]];
        let frames: Vec<_> = colors
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let img =
                    image::RgbaImage::from_pixel(160, 90, image::Rgba([c[0], c[1], c[2], 255]));
                (img, i as i64 * 100)
            })
            .collect();
        encode_frames(&path, &frames, 400).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.len() > 100);
        assert_eq!(&bytes[4..8], b"ftyp");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn records_a_layer_while_it_changes() {
        let Ok(gpu) = Headless::new() else { return };
        let mut doc = Document::default();
        let id = doc.alloc_id();
        let mk = |w: f64| {
            crate::model::Node::new(
                id,
                crate::model::NodeKind::Frame { clip: true },
                crate::geom::Rect {
                    x: 0.0,
                    y: 0.0,
                    w,
                    h: 60.0,
                },
            )
        };
        doc.nodes.insert(id, mk(100.0));
        doc.root.push(id);
        let mut rec = Recorder::start(gpu, &doc, 0, id, 1.0).unwrap();
        let t0 = Instant::now();
        while t0.elapsed().as_millis() < 600 {
            // Editing mid-recording changes the frame size; the file keeps its first size.
            doc.nodes
                .insert(id, mk(100.0 + t0.elapsed().as_millis() as f64 / 10.0));
            assert_eq!(rec.tick(&doc), Tick::Wait);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let tmp = rec.finish().unwrap();
        let bytes = std::fs::read(&tmp).unwrap();
        assert_eq!(&bytes[4..8], b"ftyp");
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".artifacts");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(&tmp, dir.join("video-recorder.mp4")).unwrap();
        let _ = std::fs::remove_file(tmp);
    }
}
