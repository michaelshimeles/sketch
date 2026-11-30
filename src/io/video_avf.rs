//! H.264 `.mp4` writer on top of AVFoundation (`AVAssetWriter` plus a pixel buffer adaptor).
//! The system provides the encoder, so nothing patent-encumbered ships in the binary.

#![allow(deprecated)]

use image::RgbaImage;
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_av_foundation::{
    AVAssetWriter, AVAssetWriterInput, AVAssetWriterInputPixelBufferAdaptor, AVFileTypeMPEG4,
    AVMediaTypeVideo,
};
use objc2_core_foundation::CFRetained;
use objc2_core_media::CMTime;
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferCreate, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
    kCVPixelFormatType_32BGRA,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};
use std::path::Path;
use std::ptr::NonNull;
use std::time::{Duration, Instant};

pub struct Encoder {
    writer: Retained<AVAssetWriter>,
    input: Retained<AVAssetWriterInput>,
    adaptor: Retained<AVAssetWriterInputPixelBufferAdaptor>,
    w: u32,
    h: u32,
}

fn dict(pairs: &[(&str, Retained<AnyObject>)]) -> Retained<NSDictionary<NSString, AnyObject>> {
    let keys: Vec<Retained<NSString>> = pairs.iter().map(|(k, _)| NSString::from_str(k)).collect();
    let key_refs: Vec<&NSString> = keys.iter().map(|k| &**k).collect();
    let val_refs: Vec<&AnyObject> = pairs.iter().map(|(_, v)| &**v).collect();
    NSDictionary::from_slices(&key_refs, &val_refs)
}

fn num(n: i64) -> Retained<AnyObject> {
    Retained::into_super(NSNumber::new_i64(n)).into()
}

impl Encoder {
    /// Start a file of `w` x `h` pixels (both even) at `path`, replacing any existing file.
    pub fn create(path: &Path, w: u32, h: u32, fps: u32) -> Result<Self, String> {
        let _ = std::fs::remove_file(path);
        let path_s = path.to_str().ok_or("non-UTF-8 path")?;
        unsafe {
            let url = NSURL::fileURLWithPath(&NSString::from_str(path_s));
            let file_type = AVFileTypeMPEG4.ok_or("AVFileTypeMPEG4 unavailable")?;
            let writer =
                AVAssetWriter::initWithURL_fileType_error(AVAssetWriter::alloc(), &url, file_type)
                    .map_err(|e| e.localizedDescription().to_string())?;
            let bitrate =
                ((w as f64 * h as f64 * fps as f64 * 0.12) as i64).clamp(2_000_000, 80_000_000);
            let compression = dict(&[("AverageBitRate", num(bitrate))]);
            let settings = dict(&[
                (
                    "AVVideoCodecKey",
                    Retained::into_super(Retained::into_super(NSString::from_str("avc1"))),
                ),
                ("AVVideoWidthKey", num(w as i64)),
                ("AVVideoHeightKey", num(h as i64)),
                (
                    "AVVideoCompressionPropertiesKey",
                    Retained::into_super(Retained::into_super(compression)),
                ),
            ]);
            let media = AVMediaTypeVideo.ok_or("AVMediaTypeVideo unavailable")?;
            let input = AVAssetWriterInput::initWithMediaType_outputSettings(
                AVAssetWriterInput::alloc(),
                media,
                Some(&settings),
            );
            input.setExpectsMediaDataInRealTime(false);
            let attrs = dict(&[
                ("PixelFormatType", num(kCVPixelFormatType_32BGRA as i64)),
                ("Width", num(w as i64)),
                ("Height", num(h as i64)),
            ]);
            let adaptor = AVAssetWriterInputPixelBufferAdaptor::initWithAssetWriterInput_sourcePixelBufferAttributes(
                AVAssetWriterInputPixelBufferAdaptor::alloc(),
                &input,
                Some(&attrs),
            );
            if !writer.canAddInput(&input) {
                return Err("the system encoder rejected the video settings".into());
            }
            writer.addInput(&input);
            if !writer.startWriting() {
                return Err(describe(&writer));
            }
            writer.startSessionAtSourceTime(CMTime::new(0, 1000));
            Ok(Encoder {
                writer,
                input,
                adaptor,
                w,
                h,
            })
        }
    }

    /// Append a frame (must be `w` x `h`) shown at `pts_ms` after the start.
    pub fn append(&mut self, img: &RgbaImage, pts_ms: i64) -> Result<(), String> {
        if img.width() != self.w || img.height() != self.h {
            return Err("frame size changed".into());
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while !unsafe { self.input.isReadyForMoreMediaData() } {
            if Instant::now() > deadline {
                return Err("the encoder stopped accepting frames".into());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        unsafe {
            let mut raw: *mut CVPixelBuffer = std::ptr::null_mut();
            let r = CVPixelBufferCreate(
                None,
                self.w as usize,
                self.h as usize,
                kCVPixelFormatType_32BGRA,
                None,
                NonNull::from(&mut raw),
            );
            let nn = NonNull::new(raw)
                .filter(|_| r == 0)
                .ok_or("could not allocate a frame")?;
            let buf: CFRetained<CVPixelBuffer> = CFRetained::from_raw(nn);
            CVPixelBufferLockBaseAddress(&buf, CVPixelBufferLockFlags(0));
            let base = CVPixelBufferGetBaseAddress(&buf) as *mut u8;
            let stride = CVPixelBufferGetBytesPerRow(&buf);
            if !base.is_null() {
                let src = img.as_raw();
                for y in 0..self.h as usize {
                    let row =
                        std::slice::from_raw_parts_mut(base.add(y * stride), self.w as usize * 4);
                    let s = &src[y * self.w as usize * 4..(y + 1) * self.w as usize * 4];
                    for (d, p) in row
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(s.as_chunks::<4>().0)
                    {
                        *d = [p[2], p[1], p[0], p[3]];
                    }
                }
            }
            CVPixelBufferUnlockBaseAddress(&buf, CVPixelBufferLockFlags(0));
            let ok = self
                .adaptor
                .appendPixelBuffer_withPresentationTime(&buf, CMTime::new(pts_ms, 1000));
            if !ok {
                return Err(describe(&self.writer));
            }
        }
        Ok(())
    }

    /// Close the file at `end_ms` (the last frame is held until then).
    pub fn finish(self, end_ms: i64) -> Result<(), String> {
        unsafe {
            self.input.markAsFinished();
            self.writer
                .endSessionAtSourceTime(CMTime::new(end_ms, 1000));
            if self.writer.finishWriting() {
                Ok(())
            } else {
                Err(describe(&self.writer))
            }
        }
    }

    /// Abandon the file.
    pub fn cancel(self) {
        unsafe { self.writer.cancelWriting() }
    }
}

fn describe(w: &AVAssetWriter) -> String {
    unsafe { w.error() }
        .map(|e| e.localizedDescription().to_string())
        .unwrap_or_else(|| "the system encoder failed".into())
}
