//! Screen recording of a layer to an H.264 `.mp4`.
//!
//! The UI thread only decides when a frame is due and hands a copy of the document to a worker
//! thread. The worker renders the layer with the same offscreen renderer as PNG export. When the
//! worker falls behind, frames are dropped and the capture rate steps down instead of stalling
//! the UI.
//!
//! Frame size: the layer's draw bounds can change mid-recording (an agent resizes it, a shadow
//! grows), and an H.264 file has one fixed size. The worker therefore spools each frame to a
//! temporary file together with its bounds, and Stop re-encodes: the video is the union of every
//! frame's draw bounds at the capture scale, padded to even numbers, with each frame placed at
//! its own offset on a white canvas. Nothing is scaled to match the first frame. Stop itself
//! returns at once; the re-encode runs on a background thread (see [`Finishing`]).
//!
//! Spool format: one append-only file. Each frame is stored as the byte-wise XOR against the
//! previous frame (a full frame when the size changed) and deflated at the fastest level with
//! `miniz_oxide`, which the app already uses. The XOR is lossless and turns the unchanged
//! pixels of consecutive frames into runs of zeros, so a mostly static layer costs a few
//! hundred bytes a frame where a PNG per frame costs tens of kilobytes. Encoding while
//! recording was rejected: growing bounds would force a re-encode of everything so far, and the
//! union canvas is only known at Stop. The spool is read back in order only. Its size shows
//! beside the timer, and recording stops when free disk drops below [`MIN_FREE_BYTES`].

use crate::geom::Rect;
use crate::model::{Color, Document, NodeId};
use crate::render::gpu::Headless;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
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
/// Recording stops when the disk holding the temporary files has less than this free.
pub const MIN_FREE_BYTES: u64 = 1 << 30;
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
    /// Temporary disk the recording uses so far, for the readout beside the timer.
    pub spool_bytes: u64,
}

/// How a save dialog's answer settled a kept recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Saved {
    /// The file moved to the chosen place.
    Done,
    /// The dialog was cancelled; the file stays and the section offers it again.
    Kept,
}

impl VideoUi {
    /// Recording began.
    pub fn start(&mut self) {
        self.started = Some(Instant::now());
        self.spool_bytes = 0;
    }
    /// Stop pressed (or the cap, a gone layer or low disk): the file is being finished.
    pub fn stop(&mut self) {
        self.started = None;
        self.spool_bytes = 0;
        self.saving = true;
    }
    /// The recording ended without a file to save (a failure or a discard).
    pub fn abandon(&mut self) {
        self.started = None;
        self.spool_bytes = 0;
        self.saving = false;
    }
    /// The background finish is done. On success the file is kept, ready to save.
    pub fn finished(
        &mut self,
        result: Result<PathBuf, String>,
        name: String,
    ) -> Result<(), String> {
        self.saving = false;
        result.map(|path| self.kept = Some(Kept { path, name }))
    }
    /// Apply a save dialog's answer (`None` is a cancel) to the kept recording.
    pub fn settle(&mut self, out: Option<&std::path::Path>) -> Result<Saved, String> {
        let Some(kept) = self.kept.as_ref() else {
            return Err("no recording to save".into());
        };
        if save_kept(kept, out)? {
            self.kept = None;
            Ok(Saved::Done)
        } else {
            Ok(Saved::Kept)
        }
    }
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
    spool_bytes: Arc<AtomicU64>,
    tmp_dir: PathBuf,
    disk_checked: Option<Instant>,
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

/// Free bytes on the disk that holds `path`, where the platform can say.
pub fn free_bytes(path: &std::path::Path) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
        let mut st = std::mem::MaybeUninit::<libc::statvfs>::zeroed();
        // SAFETY: `c` is a valid C string and `st` is a writable statvfs.
        if unsafe { libc::statvfs(c.as_ptr(), st.as_mut_ptr()) } != 0 {
            return None;
        }
        // SAFETY: statvfs returned 0, so it filled the struct.
        let st = unsafe { st.assume_init() };
        // The field types differ between platforms.
        #[allow(clippy::unnecessary_cast, clippy::useless_conversion)]
        Some(u64::from(st.f_bavail).saturating_mul(st.f_frsize as u64))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

/// Whether `free` bytes is too little to keep recording.
pub fn disk_low(free: Option<u64>) -> bool {
    free.is_some_and(|f| f < MIN_FREE_BYTES)
}

/// `12 KB`, `3.4 MB`, `1.2 GB` for the temporary disk use.
pub fn size_label(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b < KB * KB {
        format!("{} KB", (b / KB).ceil() as u64)
    } else if b < KB * KB * KB {
        format!("{:.1} MB", b / (KB * KB))
    } else {
        format!("{:.1} GB", b / (KB * KB * KB))
    }
}

/// Where one frame sits in the spool file.
#[derive(Debug, Clone, Copy)]
struct Entry {
    offset: u64,
    len: u64,
    size: [u32; 2],
    /// Stored as the XOR against the previous frame.
    delta: bool,
}

/// Temporary file of the compressed frames, deleted on drop.
struct Spool {
    dir: PathBuf,
    file: std::io::BufWriter<std::fs::File>,
    entries: Vec<Entry>,
    slots: Vec<Slot>,
    /// The previous frame's pixels, for the delta.
    prev: Vec<u8>,
    prev_size: [u32; 2],
    end: u64,
    /// Bytes written so far, shared with the UI for the disk readout.
    bytes: Arc<AtomicU64>,
}

impl Spool {
    fn new(dir: PathBuf, bytes: Arc<AtomicU64>) -> Result<Self, String> {
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let f = std::fs::File::create(dir.join("frames.bin")).map_err(|e| e.to_string())?;
        Ok(Spool {
            dir,
            file: std::io::BufWriter::new(f),
            entries: Vec::new(),
            slots: Vec::new(),
            prev: Vec::new(),
            prev_size: [0, 0],
            end: 0,
            bytes,
        })
    }
    fn push(&mut self, img: &image::RgbaImage, slot: Slot) -> Result<(), String> {
        use std::io::Write;
        let size = [img.width(), img.height()];
        let delta = self.prev_size == size && self.prev.len() == img.as_raw().len();
        let packed = if delta {
            let x: Vec<u8> = img
                .as_raw()
                .iter()
                .zip(&self.prev)
                .map(|(a, b)| a ^ b)
                .collect();
            miniz_oxide::deflate::compress_to_vec(&x, 1)
        } else {
            miniz_oxide::deflate::compress_to_vec(img.as_raw(), 1)
        };
        self.file.write_all(&packed).map_err(|e| e.to_string())?;
        self.entries.push(Entry {
            offset: self.end,
            len: packed.len() as u64,
            size,
            delta,
        });
        self.end += packed.len() as u64;
        self.bytes.store(self.end, Ordering::Relaxed);
        self.prev.clear();
        self.prev.extend_from_slice(img.as_raw());
        self.prev_size = size;
        self.slots.push(slot);
        Ok(())
    }
    fn flush(&mut self) -> Result<(), String> {
        use std::io::Write;
        self.file.flush().map_err(|e| e.to_string())
    }
    /// Reader over the frames in order. Call [`Self::flush`] first.
    fn reader(&self) -> Result<SpoolReader<'_>, String> {
        let file = std::fs::File::open(self.dir.join("frames.bin")).map_err(|e| e.to_string())?;
        Ok(SpoolReader {
            file,
            entries: &self.entries,
            prev: Vec::new(),
        })
    }
}

/// Reads spooled frames back in order, undoing the delta against the previous one.
struct SpoolReader<'a> {
    file: std::fs::File,
    entries: &'a [Entry],
    prev: Vec<u8>,
}

impl SpoolReader<'_> {
    /// Frame `i`. Frames must be read in order, starting at 0.
    fn load(&mut self, i: usize) -> Result<image::RgbaImage, String> {
        use std::io::{Read, Seek, SeekFrom};
        let e = self.entries[i];
        let mut packed = vec![0u8; e.len as usize];
        self.file
            .seek(SeekFrom::Start(e.offset))
            .and_then(|_| self.file.read_exact(&mut packed))
            .map_err(|e| e.to_string())?;
        let want = e.size[0] as usize * e.size[1] as usize * 4;
        let mut raw = miniz_oxide::inflate::decompress_to_vec_with_limit(&packed, want)
            .map_err(|e| format!("spool frame {i}: {e:?}"))?;
        if e.delta {
            if self.prev.len() != raw.len() {
                return Err(format!("spool frame {i} has no base frame"));
            }
            for (a, b) in raw.iter_mut().zip(&self.prev) {
                *a ^= b;
            }
        }
        self.prev.clone_from(&raw);
        image::RgbaImage::from_raw(e.size[0], e.size[1], raw)
            .ok_or_else(|| format!("spool frame {i} has the wrong size"))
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
        let spool_bytes = Arc::new(AtomicU64::new(0));
        let tmp_dir = std::env::temp_dir();
        let spool = Spool::new(tmp_dir.join(format!("{stem}-frames")), spool_bytes.clone())?;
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
            spool_bytes,
            tmp_dir,
            disk_checked: None,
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

    /// Bytes of temporary disk the spooled frames use so far.
    pub fn spool_bytes(&self) -> u64 {
        self.spool_bytes.load(Ordering::Relaxed)
    }

    /// Whether free disk has dropped below [`MIN_FREE_BYTES`]. Looks at most once a second.
    pub fn disk_low(&mut self) -> bool {
        if self
            .disk_checked
            .is_some_and(|t| t.elapsed().as_millis() < 1000)
        {
            return false;
        }
        self.disk_checked = Some(Instant::now());
        disk_low(free_bytes(&self.tmp_dir))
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
                return reencode(&mut spool, path, scale, fps, end_ms);
            }
            Msg::Cancel => return Ok(()),
        }
    }
    Ok(())
}

/// Second pass: lay every spooled frame on the union canvas and encode them.
fn reencode(
    spool: &mut Spool,
    path: &std::path::Path,
    scale: f64,
    fps: u32,
    end_ms: i64,
) -> Result<(), String> {
    let layout = Layout::of(&spool.slots, scale).ok_or("nothing was recorded")?;
    spool.flush()?;
    let mut reader = spool.reader()?;
    let mut enc = Encoder::create(path, layout.size[0], layout.size[1], fps)?;
    for (i, slot) in spool.slots.iter().enumerate() {
        let r = (|| {
            let mut img = reader.load(i)?;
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

    /// A 400x300 frame: a gradient, a static noisy patch (like a photo) and a square that
    /// moves with `t`.
    fn synthetic(t: u32) -> image::RgbaImage {
        let mut img = image::RgbaImage::from_fn(400, 300, |x, y| {
            image::Rgba([(x / 2) as u8, (y / 2) as u8, 200, 255])
        });
        for y in 20..120u32 {
            for x in 20..160u32 {
                let h = x.wrapping_mul(73856093) ^ y.wrapping_mul(19349663);
                let v = (h >> 7) as u8;
                img.put_pixel(x, y, image::Rgba([v, v ^ 0x55, v.wrapping_mul(3), 255]));
            }
        }
        let x0 = 200 + (t % 150);
        for y in 150..190 {
            for x in x0..x0 + 40 {
                img.put_pixel(x, y, image::Rgba([255, 0, 0, 255]));
            }
        }
        img
    }

    fn dir_bytes(dir: &std::path::Path) -> u64 {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().metadata().unwrap().len())
            .sum()
    }

    #[test]
    fn the_spool_round_trips_frames_including_a_size_change() {
        let dir = std::env::temp_dir().join(format!("sketch-spool-rt-{}", std::process::id()));
        let bytes = Arc::new(AtomicU64::new(0));
        let mut spool = Spool::new(dir.clone(), bytes.clone()).unwrap();
        let slot = |i| Slot {
            pts_ms: i,
            bounds: Rect {
                x: 0.0,
                y: 0.0,
                w: 1.0,
                h: 1.0,
            },
        };
        let frames = [
            synthetic(0),
            synthetic(5),
            image::RgbaImage::from_pixel(30, 20, image::Rgba([1, 2, 3, 4])),
            synthetic(9),
        ];
        for (i, f) in frames.iter().enumerate() {
            spool.push(f, slot(i as i64)).unwrap();
        }
        assert!(bytes.load(Ordering::Relaxed) > 0);
        spool.flush().unwrap();
        let mut r = spool.reader().unwrap();
        for (i, f) in frames.iter().enumerate() {
            assert_eq!(&r.load(i).unwrap(), f, "frame {i}");
        }
        drop(r);
        drop(spool);
        assert!(!dir.exists());
    }

    #[test]
    fn spooling_600_frames_uses_a_quarter_of_the_png_disk_or_less() {
        let base = std::env::temp_dir().join(format!("sketch-spool-size-{}", std::process::id()));
        let png_dir = base.join("png");
        std::fs::create_dir_all(&png_dir).unwrap();
        let mut spool = Spool::new(base.join("new"), Arc::new(AtomicU64::new(0))).unwrap();
        let slot = Slot {
            pts_ms: 0,
            bounds: Rect {
                x: 0.0,
                y: 0.0,
                w: 400.0,
                h: 300.0,
            },
        };
        for i in 0..600u32 {
            let img = synthetic(i);
            // The old spool: one fast PNG per frame.
            use image::codecs::png::{CompressionType, FilterType, PngEncoder};
            let f = std::fs::File::create(png_dir.join(format!("{i:06}.png"))).unwrap();
            let enc = PngEncoder::new_with_quality(
                std::io::BufWriter::new(f),
                CompressionType::Fast,
                FilterType::Sub,
            );
            img.write_with_encoder(enc).unwrap();
            spool.push(&img, slot).unwrap();
        }
        spool.flush().unwrap();
        let png = dir_bytes(&png_dir);
        let new = dir_bytes(&base.join("new"));
        eprintln!("spool disk for 600 frames: png {png} bytes, new {new} bytes");
        assert!(new * 4 <= png, "png {png}, new {new}");
        drop(spool);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn disk_readouts() {
        assert!(disk_low(Some(MIN_FREE_BYTES - 1)));
        assert!(!disk_low(Some(MIN_FREE_BYTES)));
        assert!(!disk_low(None));
        assert_eq!(size_label(0), "0 KB");
        assert_eq!(size_label(1500), "2 KB");
        assert_eq!(size_label(3 * 1024 * 1024 + 400_000), "3.4 MB");
        assert_eq!(size_label(5 << 30), "5.0 GB");
        #[cfg(unix)]
        assert!(free_bytes(&std::env::temp_dir()).is_some_and(|b| b > 0));
    }

    fn temp_file(name: &str, data: &[u8]) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("sketch-flow-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rec.mp4");
        std::fs::write(&path, data).unwrap();
        (dir, path)
    }

    #[test]
    fn stop_saving_done() {
        let (dir, path) = temp_file("done", b"mp4");
        let mut ui = VideoUi::default();
        ui.start();
        ui.spool_bytes = 4096;
        assert!(ui.recording() && !ui.busy());
        // Stop: the button reads "Saving…" and the temp readout resets.
        ui.stop();
        assert!(!ui.recording() && ui.busy() && !ui.offers_save());
        assert_eq!(ui.spool_bytes, 0);
        // The background finish has not answered yet.
        let (done, rx) = std::sync::mpsc::channel();
        let fin = Finishing { rx };
        assert!(fin.poll().is_none() && ui.busy());
        done.send(Ok(path.clone())).unwrap();
        let r = fin.poll().unwrap();
        assert!(ui.finished(r, "Card".into()).is_ok());
        // The dialog opens with the file kept; a destination moves it.
        assert!(!ui.busy() && ui.kept.is_some());
        let out = dir.join("out.mp4");
        assert_eq!(ui.settle(Some(&out)), Ok(Saved::Done));
        assert!(ui.kept.is_none() && !ui.offers_save());
        assert_eq!(std::fs::read(&out).unwrap(), b"mp4");
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stop_cancel_keeps_the_recording() {
        let (dir, path) = temp_file("cancel", b"mp4");
        let mut ui = VideoUi::default();
        ui.start();
        ui.stop();
        assert!(ui.finished(Ok(path.clone()), "Card".into()).is_ok());
        // Cancel the dialog: the file and the button stay.
        assert_eq!(ui.settle(None), Ok(Saved::Kept));
        assert!(path.exists() && ui.offers_save());
        // "Save last recording…" asks again and a destination now succeeds.
        let out = dir.join("later.mp4");
        assert_eq!(ui.settle(Some(&out)), Ok(Saved::Done));
        assert!(out.exists() && !ui.offers_save());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_finish_leaves_nothing_to_save() {
        let mut ui = VideoUi::default();
        ui.start();
        ui.stop();
        assert!(ui.finished(Err("boom".into()), "Card".into()).is_err());
        assert!(!ui.busy() && ui.kept.is_none() && !ui.offers_save());
        assert!(ui.settle(None).is_err());
    }

    #[test]
    fn a_failed_copy_keeps_the_file() {
        let (dir, path) = temp_file("copyfail", b"mp4");
        let mut ui = VideoUi {
            kept: Some(Kept {
                path: path.clone(),
                name: "Card".into(),
            }),
            ..VideoUi::default()
        };
        let bad = dir.join("no-such-dir").join("out.mp4");
        assert!(ui.settle(Some(&bad)).is_err());
        assert!(path.exists() && ui.offers_save());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
