use super::{DecodedVideoFrame, VideoQueueState, push_frame_with_backpressure};
use eframe::egui::ColorImage;
use image::AnimationDecoder;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use tracing::warn;

pub(super) fn is_animated_image_path(path: &str) -> Option<&'static str> {
    let lower = path.trim().to_ascii_lowercase();
    if lower.ends_with(".gif") {
        Some("gif")
    } else if lower.ends_with(".webp") {
        Some("webp")
    } else {
        None
    }
}

fn decode_animated_image_frames(path: &Path) -> Option<Vec<(u64, ColorImage)>> {
    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) => {
            warn!("Failed opening animated image '{}': {e}", path.display());
            return None;
        }
    };
    let reader = BufReader::new(file);
    let ext = path.extension().and_then(|e| e.to_str())?.to_ascii_lowercase();
    let frames = if ext == "gif" {
        let dec = match image::codecs::gif::GifDecoder::new(reader) {
            Ok(d) => d,
            Err(e) => {
                warn!("Failed decoding GIF '{}': {e}", path.display());
                return None;
            }
        };
        match dec.into_frames().collect_frames() {
            Ok(f) => f,
            Err(e) => {
                warn!("Failed reading GIF frames '{}': {e}", path.display());
                return None;
            }
        }
    } else if ext == "webp" {
        let dec = match image::codecs::webp::WebPDecoder::new(reader) {
            Ok(d) => d,
            Err(e) => {
                warn!("Failed decoding animated WebP '{}': {e}", path.display());
                return None;
            }
        };
        match dec.into_frames().collect_frames() {
            Ok(f) => f,
            Err(e) => {
                warn!("Failed reading WebP frames '{}': {e}", path.display());
                return None;
            }
        }
    } else {
        return None;
    };
    if frames.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(frames.len().min(300));
    for f in frames.into_iter().take(300) {
        let (num, den) = f.delay().numer_denom_ms();
        let delay_ms = (num as u64 / (den.max(1) as u64)).clamp(20, 2000);
        let rgba = f.into_buffer();
        let w = rgba.width() as usize;
        let h = rgba.height() as usize;
        let cimg = ColorImage::from_rgba_unmultiplied([w, h], rgba.as_raw());
        out.push((delay_ms, cimg));
    }
    Some(out)
}

pub(super) fn run_animated_image_worker(
    path_str: String,
    looping: bool,
    queue: &Arc<Mutex<VideoQueueState>>,
    wake: &Arc<Condvar>,
    cancel: &Arc<AtomicBool>,
) {
    let Some(frames) = decode_animated_image_frames(Path::new(&path_str)) else {
        return;
    };
    let mut pts_ms = 0_u64;
    loop {
        for (delay_ms, image) in &frames {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            if !push_frame_with_backpressure(
                DecodedVideoFrame {
                    pts_ms,
                    image: image.clone(),
                },
                queue,
                wake,
                cancel,
            ) {
                return;
            }
            pts_ms = pts_ms.saturating_add(*delay_ms);
        }
        if !looping || frames.len() <= 1 {
            break;
        }
    }
}

