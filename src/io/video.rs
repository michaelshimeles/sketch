//! Screen recording of a layer to an H.264 `.mp4`.
//!
//! The UI thread only decides when a frame is due and hands a copy of the document to a worker
//! thread. The worker renders the layer with the same offscreen renderer as PNG export. When the
//! worker falls behind, frames are dropped and the capture rate steps down instead of stalling
//! the UI.
//!
//! Frame size: the layer's draw bounds can change mid-recording (an agent resizes it, a shadow
//! grows), and an H.264 file has one fixed size. The worker therefore spools each frame to a
//! temporary PNG together with its bounds, and Stop re-encodes: the video is the union of every
//! frame's draw bounds at the capture scale, padded to even numbers, with each frame placed at
//! its own offset on a white canvas. Nothing is scaled to match the first frame. Stop itself
//! returns at once; the re-encode runs on a background thread (see [`Finishing`]).

use crate::geom::Rect;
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
/// Recordings stop on their own after this long, unless the length menu says otherwise.
pub const MAX_MS: i64 = 60_000;
/// The length menu: label and cap in milliseconds.
pub const LENGTHS: [(&str, i64); 3] = [("15 s", 15_000), ("60 s", 60_000), ("5 min", 300_000)];
/// The frame rate menu.
pub const FPS_CHOICES: [u32; 3] = [24, 30, 60];
/// Longest edge of a recorded frame, in pixels.
pub const MAX_EDGE: f64 = 3840.0;
/// Rates a recording steps down to under load, after the chosen rate. Only those below the
/// chosen rate are used.
pub const FPS_FALLBACKS: [u32; 5] = [30, 20, 15, 10, 5];
/// The default frame rate.
pub const DEFAULT_FPS: u32 = 30;
/// Frames the worker may hold before the UI thread starts dropping.
const MAX_IN_FLIGHT: usize = 2;
/// Consecutive on-time frames before the rate steps back up.
const RECOVER_AFTER: u32 = 90;

#[cfg(not(target_os = "macos"))]
struct Encoder;
#[cfg(not(target_os = "macos"))]
impl Encoder {
    fn create(_: &std::path::Path, _: u32, _: u32, _: u32) -> Result<Self, String> {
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
    steps: Vec<u32>,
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
        Self::with_fps(DEFAULT_FPS)
    }
    /// Capture at `fps`, stepping down through the slower fallback rates under load.
    pub fn with_fps(fps: u32) -> Self {
        let fps = fps.clamp(1, 120);
        let mut steps = vec![fps];
        steps.extend(FPS_FALLBACKS.iter().copied().filter(|f| *f < fps));
        Pacer {
            steps,
            step: 0,
            next_due_ms: 0,
            on_time: 0,
        }
    }
    pub fn fps(&self) -> u32 {
        self.steps[self.step]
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
        if self.step + 1 < self.steps.len() {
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
#[derive(Debug, Clone)]
pub struct Timeline {
    pub pacer: Pacer,
    pub max_ms: i64,
}

impl Default for Timeline {
    fn default() -> Self {
        Timeline {
            pacer: Pacer::new(),
            max_ms: MAX_MS,
        }
    }
}

impl Timeline {
    pub fn new(fps: u32, max_ms: i64) -> Self {
        Timeline {
            pacer: Pacer::with_fps(fps),
            max_ms,
        }
    }
    pub fn tick(&self, now_ms: i64) -> Tick {
        if now_ms >= self.max_ms {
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
    /// Frames per second to aim for; 0 means the default.
    pub fps: u32,
    /// Length cap in milliseconds; 0 means the default.
    pub max_ms: i64,
    /// Set while recording.
    pub started: Option<Instant>,
    /// The recording is being finished on a background thread (the button reads "Saving…").
    pub saving: bool,
    /// A finished recording whose save dialog was cancelled, kept until a new one starts.
    pub kept: Option<Kept>,
}

impl VideoUi {
    /// Whether the section shows "Save last recording…".
    pub fn offers_save(&self) -> bool {
        self.kept.is_some() && !self.recording() && !self.busy()
    }
}

/// Settle a save dialog's answer for a kept recording. `None` (cancelled) leaves the file in
/// place and returns `Ok(false)`; a destination copies it there, deletes the temporary file
/// and returns `Ok(true)`. A failed copy keeps the file too.
pub fn save_kept(kept: &Kept, out: Option<&std::path::Path>) -> Result<bool, String> {
    let Some(out) = out else { return Ok(false) };
    std::fs::copy(&kept.path, out).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&kept.path);
    Ok(true)
}

/// A finished recording waiting in a temporary file.
#[derive(Debug, Clone)]
pub struct Kept {
    pub path: PathBuf,
    /// Layer name, for the default file name.
    pub name: String,
}

impl VideoUi {
    pub fn scale(&self) -> u8 {
        if self.scale == 2 { 2 } else { 1 }
    }
    pub fn fps(&self) -> u32 {
        if FPS_CHOICES.contains(&self.fps) {
            self.fps
        } else {
            DEFAULT_FPS
        }
    }
    pub fn max_ms(&self) -> i64 {
        LENGTHS
            .iter()
            .map(|l| l.1)
            .find(|m| *m == self.max_ms)
            .unwrap_or(MAX_MS)
    }
    pub fn recording(&self) -> bool {
        self.started.is_some()
    }
    /// The Record button cannot be used while a recording is being finished.
    pub fn busy(&self) -> bool {
        self.saving
    }
    /// The request a press of the Record / Stop button makes.
    pub fn press(&self) -> crate::editor::AppRequest {
        if self.recording() {
            crate::editor::AppRequest::StopVideo
        } else {
            crate::editor::AppRequest::RecordVideo {
                scale: self.scale(),
                fps: self.fps(),
                max_ms: self.max_ms(),
            }
        }
    }
    pub fn elapsed_ms(&self) -> i64 {
        self.started.map_or(0, |s| {
            s.elapsed().as_millis().min(self.max_ms() as u128) as i64
        })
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

/// What a recording needs besides the layer.
#[derive(Debug, Clone, Copy)]
pub struct Settings {
    /// Pixels per layout unit before the `MAX_EDGE` cap.
    pub scale: f64,
    pub fps: u32,
    pub max_ms: i64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            scale: 1.0,
            fps: DEFAULT_FPS,
            max_ms: MAX_MS,
        }
    }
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

/// Pixel scale and even pixel size for recording `b`: capped at `MAX_EDGE`, rounded up to even
/// numbers (H.264 needs them).
pub fn fit(b: Rect, scale: f64) -> (f64, [u32; 2]) {
    let s = scale.min(MAX_EDGE / b.w.max(b.h)).max(1e-3);
    let even = |v: f64| ((v * s).ceil().max(2.0) as u32).div_ceil(2) * 2;
    (s, [even(b.w), even(b.h)])
}

/// Pixel scale and size for recording `roots` as they are now.
pub fn plan(doc: &Document, roots: &[NodeId], scale: f64) -> Option<(f64, [u32; 2])> {
    Some(fit(super::svg::export_bounds(doc, roots)?, scale))
}

/// Where one spooled frame sits in the video: its draw bounds in the layer's world space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Slot {
    pub pts_ms: i64,
    pub bounds: Rect,
}

/// The video's canvas, planned from every frame's bounds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    /// Union of the frames' draw bounds, in world units.
    pub union: Rect,
    pub scale: f64,
    pub size: [u32; 2],
}

impl Layout {
    /// The union of all slots at capture scale `scale`, capped at `MAX_EDGE`.
    pub fn of(slots: &[Slot], scale: f64) -> Option<Layout> {
        let union = Rect::union_all(slots.iter().map(|s| &s.bounds))?;
        let (scale, size) = fit(union, scale);
        Some(Layout { union, scale, size })
    }
    /// Pixel size and canvas offset of a frame with `bounds`.
    pub fn place(&self, bounds: Rect) -> ([u32; 2], [i64; 2]) {
        let px = |v: f64| (v * self.scale).ceil().max(1.0) as u32;
        let off = |a: f64, b: f64| ((a - b) * self.scale).round() as i64;
        (
            [px(bounds.w), px(bounds.h)],
            [off(bounds.x, self.union.x), off(bounds.y, self.union.y)],
        )
    }
}

/// Copy `img` onto a white canvas of `size` at `offset`.
fn compose(img: image::RgbaImage, size: [u32; 2], offset: [i64; 2]) -> image::RgbaImage {
    if img.dimensions() == (size[0], size[1]) && offset == [0, 0] {
        return img;
    }
    let mut canvas = image::RgbaImage::from_pixel(size[0], size[1], image::Rgba([255; 4]));
    image::imageops::replace(&mut canvas, &img, offset[0], offset[1]);
    canvas
}

/// Temporary PNGs of the frames, deleted on drop.
struct Spool {
    dir: PathBuf,
    slots: Vec<Slot>,
}

impl Spool {
    fn new(dir: PathBuf) -> Result<Self, String> {
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        Ok(Spool {
            dir,
            slots: Vec::new(),
        })
    }
    fn file(&self, i: usize) -> PathBuf {
        self.dir.join(format!("{i:06}.png"))
    }
    fn push(&mut self, img: &image::RgbaImage, slot: Slot) -> Result<(), String> {
        use image::codecs::png::{CompressionType, FilterType, PngEncoder};
        let f = std::fs::File::create(self.file(self.slots.len())).map_err(|e| e.to_string())?;
        let enc = PngEncoder::new_with_quality(
            std::io::BufWriter::new(f),
            CompressionType::Fast,
            FilterType::Sub,
        );
        img.write_with_encoder(enc).map_err(|e| e.to_string())?;
        self.slots.push(slot);
        Ok(())
    }
    fn load(&self, i: usize) -> Result<image::RgbaImage, String> {
        image::open(self.file(i))
            .map(|i| i.to_rgba8())
            .map_err(|e| e.to_string())
    }
}

impl Drop for Spool {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Recorder {
    /// Begin recording `root` on page `page` into a temporary file.
    pub fn start(
        gpu: Headless,
        doc: &Document,
        page: usize,
        root: NodeId,
        settings: Settings,
    ) -> Result<Self, String> {
        if !SUPPORTED {
            return Err(UNSUPPORTED_HINT.into());
        }
        let (scale, _) = plan(doc, &[root], settings.scale).ok_or("nothing to record")?;
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let stem = format!(
            "sketch-recording-{}-{}-{}",
            std::process::id(),
            root.0,
            SEQ.fetch_add(1, Ordering::Relaxed)
        );
        let tmp = std::env::temp_dir().join(format!("{stem}.mp4"));
        let spool = Spool::new(std::env::temp_dir().join(format!("{stem}-frames")))?;
        let (tx, rx) = sync_channel(MAX_IN_FLIGHT);
        let in_flight = Arc::new(AtomicUsize::new(0));
        let error = Arc::new(Mutex::new(None));
        let worker = {
            let (tmp, in_flight, error) = (tmp.clone(), in_flight.clone(), error.clone());
            let fps = settings.fps;
            std::thread::Builder::new()
                .name("video-encoder".into())
                .spawn(move || {
                    let r = work(gpu, rx, &tmp, scale, fps, spool, &in_flight);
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
            timeline: Timeline::new(settings.fps, settings.max_ms),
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

    /// Stop capturing and finish the file on a background thread. Returns at once; poll the
    /// [`Finishing`] for the temporary path.
    pub fn stop(self) -> Finishing {
        let end = self.elapsed_ms().max(self.last_pts + 1);
        let (done, rx) = std::sync::mpsc::channel();
        let Recorder {
            tx, worker, tmp, ..
        } = self;
        let spawned = std::thread::Builder::new()
            .name("video-finish".into())
            .spawn(move || {
                let _ = tx.send(Msg::Finish(end));
                drop(tx);
                let r = match worker.join() {
                    Ok(r) => r.map(|()| tmp),
                    Err(_) => Err("encoder thread crashed".to_string()),
                };
                let _ = done.send(r);
            });
        if let Err(e) = spawned {
            let (d, rx) = std::sync::mpsc::channel();
            let _ = d.send(Err(e.to_string()));
            return Finishing { rx };
        }
        Finishing { rx }
    }

    /// Finish the file, waiting for it, and return its temporary path.
    pub fn finish(self) -> Result<PathBuf, String> {
        self.stop().wait()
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

/// A recording being finished off the UI thread.
pub struct Finishing {
    rx: std::sync::mpsc::Receiver<Result<PathBuf, String>>,
}

impl Finishing {
    /// The temporary file once the encoder is done, or the error. `None` while still working.
    pub fn poll(&self) -> Option<Result<PathBuf, String>> {
        match self.rx.try_recv() {
            Ok(r) => Some(r),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(_) => Some(Err("encoder thread crashed".into())),
        }
    }
    pub fn wait(self) -> Result<PathBuf, String> {
        self.rx
            .recv()
            .unwrap_or_else(|_| Err("encoder thread crashed".into()))
    }
}

fn work(
    gpu: Headless,
    rx: Receiver<Msg>,
    path: &std::path::Path,
    scale: f64,
    fps: u32,
    mut spool: Spool,
    in_flight: &AtomicUsize,
) -> Result<(), String> {
    let mut failure: Option<String> = None;
    while let Ok(msg) = rx.recv() {
        match msg {
            Msg::Frame(job) => {
                if failure.is_some() {
                    in_flight.fetch_sub(1, Ordering::AcqRel);
                    continue;
                }
                let r = (|| {
                    let bounds = super::svg::export_bounds(&job.doc, &job.roots)
                        .ok_or("nothing to record")?;
                    let img = crate::io::png::render(
                        &gpu,
                        &job.doc,
                        Some(&job.roots),
                        scale,
                        Some(Color::WHITE),
                    )?;
                    spool.push(
                        &img,
                        Slot {
                            pts_ms: job.pts_ms,
                            bounds,
                        },
                    )
                })();
                in_flight.fetch_sub(1, Ordering::AcqRel);
                if let Err(e) = r {
                    failure = Some(e);
                }
            }
            Msg::Finish(end_ms) => {
                if let Some(e) = failure {
                    return Err(e);
                }
                return reencode(&spool, path, scale, fps, end_ms);
            }
            Msg::Cancel => return Ok(()),
        }
    }
    Ok(())
}

/// Second pass: lay every spooled frame on the union canvas and encode them.
fn reencode(
    spool: &Spool,
    path: &std::path::Path,
    scale: f64,
    fps: u32,
    end_ms: i64,
) -> Result<(), String> {
    let layout = Layout::of(&spool.slots, scale).ok_or("nothing was recorded")?;
    let mut enc = Encoder::create(path, layout.size[0], layout.size[1], fps)?;
    for (i, slot) in spool.slots.iter().enumerate() {
        let r = (|| {
            let mut img = spool.load(i)?;
            let (px, off) = layout.place(slot.bounds);
            if img.dimensions() != (px[0], px[1]) {
                // Rendered at another scale (the layer outgrew the render cap).
                img = image::imageops::resize(
                    &img,
                    px[0],
                    px[1],
                    image::imageops::FilterType::Triangle,
                );
            }
            enc.append(&compose(img, layout.size, off), slot.pts_ms)
        })();
        if let Err(e) = r {
            enc.cancel();
            return Err(e);
        }
    }
    enc.finish(end_ms)
}

/// Encode already-rendered frames (used by tests and tools): `(image, pts_ms)` pairs.
pub fn encode_frames(
    path: &std::path::Path,
    frames: &[(image::RgbaImage, i64)],
    end_ms: i64,
) -> Result<(), String> {
    let first = frames.first().ok_or("no frames")?;
    let mut enc = Encoder::create(path, first.0.width(), first.0.height(), DEFAULT_FPS)?;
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
        assert_eq!(
            ui.press(),
            AppRequest::RecordVideo {
                scale: 1,
                fps: 30,
                max_ms: MAX_MS
            }
        );
        ui.scale = 2;
        ui.fps = 60;
        ui.max_ms = 15_000;
        assert_eq!(
            ui.press(),
            AppRequest::RecordVideo {
                scale: 2,
                fps: 60,
                max_ms: 15_000
            }
        );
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
        let mut rec = Recorder::start(gpu, &doc, 0, id, Settings::default()).unwrap();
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
        // The layer grew from 100 to about 160 wide: the file covers the frames it captured.
        let [w, h] = mp4_size(&bytes);
        assert!((100..=162).contains(&w) && h == 60, "{w}x{h}");
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".artifacts");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(&tmp, dir.join("video-recorder.mp4")).unwrap();
        let _ = std::fs::remove_file(tmp);
    }

    /// Width and height from the `avc1` sample entry of an mp4.
    #[cfg(target_os = "macos")]
    fn mp4_size(bytes: &[u8]) -> [u32; 2] {
        let i = bytes.windows(4).position(|w| w == b"avc1").unwrap();
        let u16at = |o: usize| u16::from_be_bytes([bytes[i + o], bytes[i + o + 1]]) as u32;
        [u16at(28), u16at(30)]
    }

    #[cfg(target_os = "macos")]
    fn layer(id: NodeId, w: f64, h: f64) -> crate::model::Node {
        crate::model::Node::new(
            id,
            crate::model::NodeKind::Frame { clip: true },
            crate::geom::Rect {
                x: 0.0,
                y: 0.0,
                w,
                h,
            },
        )
    }

    #[cfg(target_os = "macos")]
    fn record(doc: &Document, id: NodeId, settings: Settings, ms: u128) -> Recorder {
        let gpu = Headless::new().unwrap();
        let mut rec = Recorder::start(gpu, doc, 0, id, settings).unwrap();
        let t0 = Instant::now();
        while t0.elapsed().as_millis() < ms {
            rec.tick(doc);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        rec
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn two_x_recording_of_a_100_by_80_layer_is_200_by_160() {
        if Headless::new().is_err() {
            return;
        }
        let mut doc = Document::default();
        let id = doc.alloc_id();
        doc.nodes.insert(id, layer(id, 100.0, 80.0));
        doc.root.push(id);
        let settings = Settings {
            scale: 2.0,
            ..Settings::default()
        };
        let rec = record(&doc, id, settings, 400);
        let tmp = rec.finish().unwrap();
        let bytes = std::fs::read(&tmp).unwrap();
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(&bytes[4..8], b"ftyp");
        assert_eq!(mp4_size(&bytes), [200, 160]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn stop_returns_at_once_and_the_file_arrives_later() {
        if Headless::new().is_err() {
            return;
        }
        let mut doc = Document::default();
        let id = doc.alloc_id();
        doc.nodes.insert(id, layer(id, 100.0, 80.0));
        doc.root.push(id);
        let rec = record(&doc, id, Settings::default(), 500);
        let t = Instant::now();
        let fin = rec.stop();
        let call = t.elapsed();
        assert!(call.as_millis() < 16, "stop took {call:?}");
        let path = fin.wait().unwrap();
        assert!(std::fs::metadata(&path).unwrap().len() > 100);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn pacer_follows_the_chosen_rate() {
        let mut p = Pacer::with_fps(60);
        assert_eq!((p.fps(), p.interval_ms()), (60, 16));
        p.backlog(0);
        assert_eq!(p.fps(), 30);
        assert_eq!(Pacer::with_fps(24).fps(), 24);
        let mut p = Pacer::with_fps(24);
        p.backlog(0);
        assert_eq!(p.fps(), 20);
        // Slower than the fallbacks: nothing to step to.
        let mut p = Pacer::with_fps(5);
        p.backlog(0);
        assert_eq!(p.fps(), 5);
    }

    #[test]
    fn length_cap_follows_the_setting() {
        let t = Timeline::new(30, 15_000);
        assert_eq!(t.tick(14_999), Tick::Capture);
        assert_eq!(t.tick(15_000), Tick::CapReached);
        let ui = VideoUi {
            max_ms: 300_000,
            ..VideoUi::default()
        };
        assert_eq!(ui.max_ms(), 300_000);
        // An unknown value falls back to the default.
        let ui = VideoUi {
            max_ms: 7,
            fps: 31,
            ..VideoUi::default()
        };
        assert_eq!((ui.max_ms(), ui.fps()), (MAX_MS, DEFAULT_FPS));
    }

    #[test]
    fn layout_uses_the_union_of_frame_bounds() {
        let r = |x, y, w, h| Rect { x, y, w, h };
        let slots = [
            Slot {
                pts_ms: 0,
                bounds: r(0.0, 0.0, 100.0, 80.0),
            },
            Slot {
                pts_ms: 50,
                bounds: r(-10.0, 0.0, 130.0, 81.0),
            },
        ];
        let l = Layout::of(&slots, 2.0).unwrap();
        assert_eq!(l.union, r(-10.0, 0.0, 130.0, 81.0));
        assert_eq!(l.size, [260, 162]);
        // The first frame sits 10 units (20 px) in from the left edge, with its own size.
        assert_eq!(l.place(slots[0].bounds), ([200, 160], [20, 0]));
        assert_eq!(l.place(slots[1].bounds), ([260, 162], [0, 0]));
        // Odd sizes pad up to even.
        let one = Layout::of(&slots[..1], 1.0).unwrap();
        assert_eq!(one.size, [100, 80]);
        let odd = Layout::of(
            &[Slot {
                pts_ms: 0,
                bounds: r(0.0, 0.0, 101.0, 51.0),
            }],
            1.0,
        )
        .unwrap();
        assert_eq!(odd.size, [102, 52]);
    }

    #[test]
    fn compose_pads_a_small_frame_with_white() {
        let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([0, 0, 0, 255]));
        let out = compose(img, [6, 4], [2, 1]);
        assert_eq!(out.dimensions(), (6, 4));
        assert_eq!(out.get_pixel(0, 0).0, [255; 4]);
        assert_eq!(out.get_pixel(2, 1).0, [0, 0, 0, 255]);
        assert_eq!(out.get_pixel(5, 3).0, [255; 4]);
    }

    #[test]
    fn a_cancelled_save_keeps_the_file_and_offers_the_button() {
        let dir = std::env::temp_dir().join(format!("sketch-kept-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rec.mp4");
        std::fs::write(&path, b"data").unwrap();
        let mut ui = VideoUi::default();
        assert!(!ui.offers_save());
        let kept = Kept {
            path: path.clone(),
            name: "Card".into(),
        };
        ui.kept = Some(kept.clone());
        assert!(ui.offers_save());
        // Cancel: the file stays and the button stays.
        assert_eq!(save_kept(&kept, None), Ok(false));
        assert!(path.exists() && ui.offers_save());
        // The button hides while a new recording runs or saves.
        ui.started = Some(Instant::now());
        assert!(!ui.offers_save());
        ui.started = None;
        // Save: the file moves to the chosen place.
        let out = dir.join("out.mp4");
        assert_eq!(save_kept(&kept, Some(&out)), Ok(true));
        assert_eq!(std::fs::read(&out).unwrap(), b"data");
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
