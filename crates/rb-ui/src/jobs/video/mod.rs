mod animated_image;
mod ffmpeg;

#[cfg(test)]
pub(crate) use ffmpeg::{parse_ffprobe_dimensions, scale_video_dimensions};

use animated_image::{is_animated_image_path, run_animated_image_worker};
use eframe::egui::ColorImage;
use ffmpeg::run_ffmpeg_video_worker;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

const MAX_BUFFERED_VIDEO_FRAMES: usize = 12;

pub(crate) struct DecodedVideoFrame {
    pub(crate) pts_ms: u64,
    pub(crate) image: ColorImage,
}

#[derive(Default)]
pub(crate) struct VideoQueueState {
    pub(crate) frames: VecDeque<DecodedVideoFrame>,
    pub(crate) eof: bool,
}

pub(super) fn push_frame_with_backpressure(
    frame: DecodedVideoFrame,
    queue: &Arc<Mutex<VideoQueueState>>,
    wake: &Arc<Condvar>,
    cancel: &Arc<AtomicBool>,
) -> bool {
    let mut guard = queue.lock().unwrap_or_else(|p| p.into_inner());
    while guard.frames.len() >= MAX_BUFFERED_VIDEO_FRAMES && !cancel.load(Ordering::Relaxed) {
        let (next_guard, _) = wake
            .wait_timeout(guard, Duration::from_millis(25))
            .unwrap_or_else(|p| p.into_inner());
        guard = next_guard;
    }
    if cancel.load(Ordering::Relaxed) {
        return false;
    }
    guard.frames.push_back(frame);
    true
}

pub(crate) fn spawn_video_decoder(
    input: String,
    start_ms: u64,
    looping: bool,
    queue: Arc<Mutex<VideoQueueState>>,
    wake: Arc<Condvar>,
    cancel: Arc<AtomicBool>,
) {
    let q_err = Arc::clone(&queue);
    let w_err = Arc::clone(&wake);
    if let Err(e) = std::thread::Builder::new()
        .name("rb-video-decode".into())
        .spawn(move || {
            if is_animated_image_path(&input).is_some() {
                run_animated_image_worker(input, looping, &queue, &wake, &cancel);
            } else {
                run_ffmpeg_video_worker(input, start_ms, looping, &queue, &wake, &cancel);
            }
            let mut guard = queue.lock().unwrap_or_else(|p| p.into_inner());
            guard.eof = true;
            wake.notify_all();
        })
    {
        tracing::error!("Failed to spawn video decoder thread: {e}");
        let mut guard = q_err.lock().unwrap_or_else(|p| p.into_inner());
        guard.eof = true;
        w_err.notify_all();
    }
}
