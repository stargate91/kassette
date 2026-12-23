use super::{BgJobMsg, DbWriter, MediaJobMsg};
use super::runtime::send_bg;
use crossbeam_channel::Sender;
use eframe::egui::ColorImage;
use image::AnimationDecoder;
use rb_core::{Track, TrackId};
use rb_services::ytdlp::{
    YtdlpConfig, fetch_thumbnail_bytes, fetch_ytdlp_metadata, resolve_ytdlp_streams,
    save_ytdlp_clip_to_folder,
};
use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use tracing::{debug, warn};

const MAX_BUFFERED_VIDEO_FRAMES: usize = 12;
const TARGET_VIDEO_FPS: u64 = 24;
const MAX_VIDEO_WIDTH: u32 = 2560;
const MAX_VIDEO_HEIGHT: u32 = 1440;

pub(crate) struct DecodedVideoFrame {
    pub(crate) pts_ms: u64,
    pub(crate) image: ColorImage,
}

#[derive(Default)]
pub(crate) struct VideoQueueState {
    pub(crate) frames: VecDeque<DecodedVideoFrame>,
    pub(crate) eof: bool,
}

struct KillChildOnDrop(Child);

impl Drop for KillChildOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub(crate) fn scale_video_dimensions(src_w: u32, src_h: u32) -> (usize, usize) {
    if src_w == 0 || src_h == 0 {
        return (640, 360);
    }
    let scale = (MAX_VIDEO_WIDTH as f32 / src_w as f32)
        .min(MAX_VIDEO_HEIGHT as f32 / src_h as f32)
        .min(1.0);
    let w = (((src_w as f32 * scale).round() as u32) & !1).max(2);
    let h = (((src_h as f32 * scale).round() as u32) & !1).max(2);
    (w as usize, h as usize)
}

pub(crate) fn parse_ffprobe_dimensions(stdout: &str) -> Option<(u32, u32)> {
    let first = stdout.lines().find(|l| !l.trim().is_empty())?.trim();
    let (w_str, h_str) = first.split_once('x')?;
    let w = w_str.trim().parse::<u32>().ok()?;
    let h = h_str.trim().parse::<u32>().ok()?;
    (w > 0 && h > 0).then_some((w, h))
}

fn probe_video_dimensions(input: &str) -> Option<(usize, usize)> {
    let ffprobe_bin = rb_core::tools::resolve_tool_binary("ffprobe", None);
    let mut cmd = Command::new(&ffprobe_bin);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    if input.starts_with("http://") || input.starts_with("https://") {
        cmd.args([
            "-reconnect",
            "1",
            "-reconnect_streamed",
            "1",
            "-reconnect_delay_max",
            "2",
        ]);
    }
    let out = match cmd
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height",
            "-of",
            "csv=p=0:s=x",
            input,
        ])
        .stdin(Stdio::null())
        .output()
    {
        Ok(out) => out,
        Err(e) => {
            warn!(
                "Failed spawning ffprobe ({}) for '{input}': {e}",
                ffprobe_bin.display()
            );
            return None;
        }
    };
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        warn!(
            "ffprobe exited with {:?} for '{input}': {}",
            out.status.code(),
            stderr.trim()
        );
        return None;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    match parse_ffprobe_dimensions(&stdout) {
        Some((src_w, src_h)) => Some(scale_video_dimensions(src_w, src_h)),
        None => {
            warn!("Failed parsing ffprobe dimensions for '{input}': '{}'", stdout.trim());
            None
        }
    }
}

fn push_frame_with_backpressure(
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

fn is_animated_image_path(path: &str) -> Option<&'static str> {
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

fn run_animated_image_worker(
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

fn run_ffmpeg_video_worker(
    input: String,
    start_ms: u64,
    looping: bool,
    queue: &Arc<Mutex<VideoQueueState>>,
    wake: &Arc<Condvar>,
    cancel: &Arc<AtomicBool>,
) {
    let Some((w, h)) = probe_video_dimensions(&input) else {
        debug!("No video stream detected for '{input}'");
        return;
    };
    let frame_bytes = w * h * 4;
    if frame_bytes == 0 {
        return;
    }

    let mut pass_start_ms = start_ms;
    let mut base_pts_ms = start_ms;

    loop {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let ffmpeg_bin = rb_core::tools::resolve_tool_binary("ffmpeg", None);
        let mut cmd = Command::new(&ffmpeg_bin);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let is_http = input.starts_with("http://") || input.starts_with("https://");
        if pass_start_ms > 0 {
            cmd.args(["-ss", &format!("{:.3}", pass_start_ms as f64 / 1000.0)]);
        }
        if is_http {
            cmd.args([
                "-reconnect",
                "1",
                "-reconnect_streamed",
                "1",
                "-reconnect_delay_max",
                "2",
            ]);
        }
        let child = match cmd
            .args(["-v", "error", "-i", &input, "-an", "-sn", "-dn", "-vf"])
            .arg(format!("scale={w}:{h}"))
            .args([
                "-r",
                &TARGET_VIDEO_FPS.to_string(),
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgba",
                "pipe:1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                warn!("Failed to spawn ffmpeg video decoder: {e}");
                return;
            }
        };

        let mut guard_child = KillChildOnDrop(child);
        let Some(mut stdout) = guard_child.0.stdout.take() else {
            warn!("ffmpeg video decoder child missing stdout pipe");
            return;
        };
        let stderr_tail = Arc::new(Mutex::new(Vec::<String>::new()));
        let stderr_join = guard_child.0.stderr.take().and_then(|se| {
            let tail_ref = Arc::clone(&stderr_tail);
            std::thread::Builder::new()
                .name("rb-video-stderr".into())
                .spawn(move || {
                    use std::io::BufRead;
                    let reader = BufReader::new(se);
                    for line in reader.lines() {
                        match line {
                            Ok(l) => {
                                let trimmed = l.trim();
                                if !trimmed.is_empty()
                                    && let Ok(mut t) = tail_ref.lock()
                                {
                                    if t.len() >= 24 {
                                        t.remove(0);
                                    }
                                    t.push(trimmed.to_string());
                                }
                            }
                            Err(e) => {
                                debug!("ffmpeg video stderr read ended: {e}");
                                break;
                            }
                        }
                    }
                })
                .ok()
        });

        let mut raw = vec![0_u8; frame_bytes];
        let mut frame_idx = 0_u64;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            if let Err(e) = stdout.read_exact(&mut raw) {
                if e.kind() != std::io::ErrorKind::UnexpectedEof {
                    warn!("ffmpeg video stdout read error for '{input}': {e}");
                }
                break;
            }
            let pts_ms = base_pts_ms + (frame_idx * 1000) / TARGET_VIDEO_FPS;
            frame_idx += 1;
            let image = ColorImage::from_rgba_unmultiplied([w, h], &raw);
            if !push_frame_with_backpressure(DecodedVideoFrame { pts_ms, image }, queue, wake, cancel)
            {
                return;
            }
        }
        if !cancel.load(Ordering::Relaxed) {
            if let Some(j) = stderr_join {
                let _ = j.join();
            }
            let status_res = guard_child.0.wait();
            let err_summary = stderr_tail
                .lock()
                .map(|v| v.join(" | "))
                .unwrap_or_default();
            if frame_idx == 0 || status_res.as_ref().is_ok_and(|s| !s.success()) {
                warn!(
                    "ffmpeg video decoder ended for '{input}' after {frame_idx} frame(s) (exit {:?}): {}",
                    status_res.ok().and_then(|s| s.code()),
                    err_summary.trim()
                );
            }
        }

        if !looping || frame_idx == 0 {
            break;
        }
        base_pts_ms += (frame_idx * 1000) / TARGET_VIDEO_FPS;
        pass_start_ms = 0;
    }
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

pub(crate) fn spawn_ytdlp_metadata(
    cfg: YtdlpConfig,
    url: String,
    play_first: bool,
    tx: Sender<BgJobMsg>,
) {
    super::runtime::spawn_worker("rb-ytdlp-meta", tx, BgJobMsg::TrackedJobError, move |tx| {
        let res = fetch_ytdlp_metadata(&cfg, &url);
        let thumbs: Vec<Option<Vec<u8>>> = match &res {
            Ok(entries) => entries
                .iter()
                .take(25)
                .map(|e| e.thumbnail_url.as_deref().and_then(fetch_thumbnail_bytes))
                .collect(),
            Err(_) => Vec::new(),
        };
        send_bg(
            tx,
            MediaJobMsg::YtdlpMetadataLoaded {
                url,
                result: res,
                thumbnails: thumbs,
                play_first,
            },
        );
    });
}

pub(crate) fn spawn_ytdlp_resolve_streams(
    cfg: YtdlpConfig,
    cache_dir: Option<std::path::PathBuf>,
    track_id: TrackId,
    gen_id: u64,
    url: String,
    duration_ms: u64,
    tx: Sender<BgJobMsg>,
) {
    super::runtime::spawn_worker("rb-ytdlp-stream", tx, BgJobMsg::Error, move |tx| {
        let result = resolve_ytdlp_streams(&cfg, &url, duration_ms, cache_dir.as_deref());
        send_bg(
            tx,
            MediaJobMsg::YtdlpStreamsResolved {
                track_id,
                gen_id,
                url,
                result,
            },
        );
    });
}

pub(crate) fn spawn_save_youtube_clips(
    cfg: YtdlpConfig,
    cache_dir: std::path::PathBuf,
    db_writer: DbWriter,
    tracks: Vec<Track>,
    dest_dir: std::path::PathBuf,
    tx: Sender<BgJobMsg>,
) {
    super::runtime::spawn_worker(
        "rb-ytdlp-save",
        tx,
        BgJobMsg::TrackedJobError,
        move |tx| {
            let mut saved_tracks = Vec::new();
            let mut errors = Vec::new();
            for mut track in tracks {
                let url = track.path.to_string_lossy().into_owned();
                let artist = rb_titlefmt::resolve_field("artist", &track).text;
                let title = rb_titlefmt::resolve_field("title", &track).text;
                match save_ytdlp_clip_to_folder(&cfg, Some(&cache_dir), &url, &dest_dir, &artist, &title) {
                    Ok(saved_path) => {
                        if let Ok(meta) = std::fs::metadata(&saved_path) {
                            track.file_size = meta.len();
                            if let Ok(modified) = meta.modified()
                                && let Ok(dur) = modified.duration_since(std::time::UNIX_EPOCH)
                            {
                                track.modified_unix_secs = dur.as_secs() as i64;
                            }
                        }
                        if track.audio.codec.eq_ignore_ascii_case("YOUTUBE")
                            && let Some(ext) = saved_path.extension().and_then(|e| e.to_str())
                        {
                            track.audio.codec = ext.to_ascii_uppercase();
                        }
                        track.path = saved_path;
                        track.in_library = true;
                        let trk_clone = track.clone();
                        if let Err(e) = db_writer.exec_sync(move |db| db.promote_saved_clip(&trk_clone)) {
                            errors.push(format!("DB update failed for {}: {e}", track.path.display()));
                            continue;
                        }
                        saved_tracks.push(track);
                    }
                    Err(e) => errors.push(format!("{title}: {e}")),
                }
            }
            send_bg(
                tx,
                MediaJobMsg::YoutubeClipsSaved {
                    saved_tracks,
                    errors,
                },
            );
        },
    );
}

pub(crate) fn spawn_install_external_tools(
    tools_dir: std::path::PathBuf,
    need_ffmpeg: bool,
    need_ytdlp: bool,
    tx: Sender<BgJobMsg>,
) {
    super::runtime::spawn_worker(
        "rb-tools-install",
        tx,
        |err| MediaJobMsg::ToolsInstallDone(Err(err)).into(),
        move |tx| {
            let res = rb_services::tools_install::install_external_tools(
                &tools_dir,
                need_ffmpeg,
                need_ytdlp,
                |msg| {
                    send_bg(tx, MediaJobMsg::ToolsInstallProgress(msg.to_string()));
                },
            );
            send_bg(tx, MediaJobMsg::ToolsInstallDone(res));
        },
    );
}

