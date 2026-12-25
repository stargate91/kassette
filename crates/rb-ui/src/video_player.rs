use crate::jobs::video::{VideoQueueState, spawn_video_decoder};
use eframe::egui::{self, TextureHandle, TextureId, TextureOptions, Vec2};
use rb_core::{PlaybackState, Track, TrackId};
use rb_library::metadata::is_video_file;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Searches alongside a local audio track for an accompanying video/animated Canvas loop.
pub(crate) fn find_companion_clip_for_track(track: &Track) -> Option<PathBuf> {
    if track.is_stream() {
        return None;
    }
    const CLIP_EXTS: &[&str] = &["mp4", "webm", "mkv", "mov", "gif", "webp"];
    if let Some(stem) = track.path.file_stem().and_then(|s| s.to_str())
        && let Some(dir) = track.path.parent()
    {
        for ext in CLIP_EXTS {
            let p = dir.join(format!("{stem}.{ext}"));
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let dir = track.path.parent()?;
    for base in ["canvas", "clip"] {
        for ext in CLIP_EXTS {
            let p = dir.join(format!("{base}.{ext}"));
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

pub(crate) struct VideoPlayerState {
    active_track_id: Option<TrackId>,
    active_source: Option<String>,
    looping: bool,
    queue: Arc<Mutex<VideoQueueState>>,
    wake: Arc<Condvar>,
    cancel: Arc<AtomicBool>,
    texture: Option<TextureHandle>,
    tex_size: [usize; 2],
    loop_clock_ms: f64,
    last_sync_at: Option<Instant>,
    last_resync_at: Option<Instant>,
}

impl Default for VideoPlayerState {
    fn default() -> Self {
        Self {
            active_track_id: None,
            active_source: None,
            looping: false,
            queue: Arc::new(Mutex::new(VideoQueueState::default())),
            wake: Arc::new(Condvar::new()),
            cancel: Arc::new(AtomicBool::new(false)),
            texture: None,
            tex_size: [0, 0],
            loop_clock_ms: 0.0,
            last_sync_at: None,
            last_resync_at: None,
        }
    }
}

impl Drop for VideoPlayerState {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.wake.notify_all();
    }
}

impl VideoPlayerState {
    pub(crate) fn is_looping_canvas(&self) -> bool {
        self.active_track_id.is_some() && self.looping
    }

    pub(crate) fn current_texture(&self) -> Option<(TextureId, Vec2)> {
        self.texture.as_ref().map(|t| (t.id(), t.resolution_vec2()))
    }

    pub(crate) fn current_texture_handle(&self) -> Option<&TextureHandle> {
        self.texture.as_ref()
    }

    pub(crate) fn stop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.wake.notify_all();
        self.active_track_id = None;
        self.active_source = None;
        self.looping = false;
        self.texture = None;
        self.tex_size = [0, 0];
        self.loop_clock_ms = 0.0;
        self.last_sync_at = None;
        self.last_resync_at = None;
        self.queue = Arc::new(Mutex::new(VideoQueueState::default()));
        self.wake = Arc::new(Condvar::new());
        self.cancel = Arc::new(AtomicBool::new(false));
    }

    pub(crate) fn start_for_track(
        &mut self,
        track: &Track,
        resolved_video_url: Option<&str>,
        start_ms: u64,
    ) {
        let target: Option<(String, bool)> = if let Some(url) = resolved_video_url {
            Some((url.to_string(), false))
        } else if !track.is_stream() && is_video_file(&track.path) {
            Some((track.path.to_string_lossy().into_owned(), false))
        } else {
            find_companion_clip_for_track(track)
                .map(|p| (p.to_string_lossy().into_owned(), true))
        };

        let Some((source, looping)) = target else {
            self.stop();
            return;
        };
        if self.active_track_id == Some(track.id)
            && self.active_source.as_deref() == Some(source.as_str())
            && self.looping == looping
        {
            return;
        }
        self.start_internal(track.id, source, looping, start_ms);
    }

    fn start_internal(&mut self, tid: TrackId, source: String, looping: bool, start_ms: u64) {
        self.restart_worker(tid, source, looping, start_ms, true);
    }

    fn restart_worker(
        &mut self,
        tid: TrackId,
        source: String,
        looping: bool,
        start_ms: u64,
        clear_texture: bool,
    ) {
        let prev_tex = if clear_texture {
            None
        } else {
            self.texture.take()
        };
        let prev_sz = self.tex_size;
        self.stop();
        if let Some(tex) = prev_tex {
            self.texture = Some(tex);
            self.tex_size = prev_sz;
        }
        self.active_track_id = Some(tid);
        self.active_source = Some(source.clone());
        self.looping = looping;
        self.loop_clock_ms = 0.0;
        self.last_sync_at = None;
        self.last_resync_at = Some(Instant::now());
        spawn_video_decoder(
            source,
            if looping { 0 } else { start_ms },
            looping,
            Arc::clone(&self.queue),
            Arc::clone(&self.wake),
            Arc::clone(&self.cancel),
        );
    }

    pub(crate) fn on_seek(&mut self, new_ms: u64) {
        if self.active_track_id.is_some()
            && !self.looping
            && let (Some(tid), Some(source)) = (self.active_track_id, self.active_source.clone())
        {
            self.restart_worker(tid, source, false, new_ms, false);
        }
    }

    /// Advances queued frames up to the active playback clock and uploads the current frame to GPU.
    pub(crate) fn sync_frame(
        &mut self,
        ctx: &egui::Context,
        playing_track_id: Option<TrackId>,
        audio_pos_ms: u64,
        state: PlaybackState,
    ) {
        if playing_track_id != self.active_track_id || state == PlaybackState::Stopped {
            if state == PlaybackState::Stopped && self.active_track_id.is_some() {
                self.stop();
            }
            return;
        }
        if self.active_track_id.is_none() {
            return;
        }

        let now = Instant::now();
        let sync_ms = if self.looping {
            if state == PlaybackState::Playing {
                if let Some(prev) = self.last_sync_at {
                    let dt_ms = now.saturating_duration_since(prev).as_secs_f64() * 1000.0;
                    self.loop_clock_ms += dt_ms.min(100.0);
                }
                self.last_sync_at = Some(now);
            } else {
                self.last_sync_at = None;
            }
            self.loop_clock_ms.round() as u64
        } else {
            audio_pos_ms
        };

        let (picked, has_more, eof, resync_behind_ms) = {
            let mut guard = self.queue.lock().unwrap_or_else(|p| p.into_inner());
            let newest_pts = guard.frames.back().map(|f| f.pts_ms);
            if should_resync_video(
                self.looping,
                state,
                sync_ms,
                newest_pts,
                self.last_resync_at,
                now,
            ) && self.active_source.is_some()
            {
                let behind = newest_pts.map_or(0, |p| sync_ms.saturating_sub(p));
                (None, true, guard.eof, Some(behind))
            } else {
                let mut latest = None;
                while let Some(front) = guard.frames.front() {
                    if front.pts_ms <= sync_ms || (self.texture.is_none() && latest.is_none()) {
                        latest = guard.frames.pop_front();
                    } else {
                        break;
                    }
                }
                let more = !guard.frames.is_empty();
                let eof = guard.eof;
                if latest.is_some() {
                    self.wake.notify_one();
                }
                (latest, more, eof, None)
            }
        };

        if let Some(behind_ms) = resync_behind_ms
            && let (Some(tid), Some(source)) = (self.active_track_id, self.active_source.clone())
        {
            tracing::warn!(
                "Video fell {behind_ms} ms behind audio (at {sync_ms} ms); seeking video decoder directly to current position"
            );
            self.restart_worker(tid, source, false, sync_ms, false);
            ctx.request_repaint_after(Duration::from_millis(20));
            return;
        }

        if let Some(frame) = picked {
            let upload_t0 = Instant::now();
            let sz = frame.image.resolution();
            if let Some(ref mut tex) = self.texture
                && self.tex_size == sz
            {
                tex.set(frame.image, TextureOptions::LINEAR);
            } else {
                let handle = ctx.load_texture(
                    "kassette_video_frame",
                    frame.image,
                    TextureOptions::LINEAR,
                );
                self.tex_size = sz;
                self.texture = Some(handle);
            }
            let upload_ms = upload_t0.elapsed().as_millis();
            if upload_ms >= 25 {
                tracing::warn!(
                    "Slow video frame GPU upload: {upload_ms} ms ({}x{})",
                    sz[0],
                    sz[1]
                );
            }
        }

        if state == PlaybackState::Playing && (has_more || !eof) {
            ctx.request_repaint_after(Duration::from_millis(20));
        }
    }
}

const VIDEO_RESYNC_BEHIND_MS: u64 = 1_500;
const VIDEO_RESYNC_COOLDOWN_MS: u64 = 1_500;

fn should_resync_video(
    looping: bool,
    state: PlaybackState,
    sync_ms: u64,
    newest_queued_pts: Option<u64>,
    last_resync_at: Option<Instant>,
    now: Instant,
) -> bool {
    if looping || state != PlaybackState::Playing {
        return false;
    }
    let Some(pts) = newest_queued_pts else {
        return false;
    };
    if sync_ms.saturating_sub(pts) <= VIDEO_RESYNC_BEHIND_MS {
        return false;
    }
    last_resync_at
        .is_none_or(|prev| now.duration_since(prev) >= Duration::from_millis(VIDEO_RESYNC_COOLDOWN_MS))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::video::{parse_ffprobe_dimensions, scale_video_dimensions};
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap};

    #[test]
    fn probe_and_dimension_scaler_preserve_aspect_and_even_bounds() {
        assert_eq!(parse_ffprobe_dimensions("1920x1080\n"), Some((1920, 1080)));
        assert_eq!(parse_ffprobe_dimensions("0x0"), None);
        assert_eq!(scale_video_dimensions(1920, 1080), (1920, 1080));
        assert_eq!(scale_video_dimensions(3840, 2160), (2560, 1440));
        assert_eq!(scale_video_dimensions(640, 480), (640, 480));
        let (w, h) = scale_video_dimensions(2160, 3840);
        assert_eq!(h, 1440);
        assert_eq!(w % 2, 0);
        assert_eq!(h % 2, 0);
    }

    #[test]
    fn finds_companion_clip_matching_track_stem_or_canvas() {
        let tmp = std::env::temp_dir().join(format!("kassette_clip_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let audio = tmp.join("01 - Intro.flac");
        let matching = tmp.join("01 - Intro.mp4");
        let canvas = tmp.join("canvas.mp4");
        std::fs::write(&audio, b"").unwrap();
        std::fs::write(&canvas, b"").unwrap();

        let trk = Track {
            id: TrackId(1),
            path: audio.clone(),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 0,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            in_library: true,
            audio: AudioProperties::default(),
            replay_gain: ReplayGainInfo::default(),
            tags: TagMap::default(),
            rating: None,
            play_count: 0,
        };
        assert_eq!(find_companion_clip_for_track(&trk).as_deref(), Some(canvas.as_path()));

        // Stem-specific clip takes priority over folder canvas.mp4
        std::fs::write(&matching, b"").unwrap();
        assert_eq!(
            find_companion_clip_for_track(&trk).as_deref(),
            Some(matching.as_path())
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn video_player_frame_sync_pops_due_frames_and_freezes_when_paused() {
        let ctx = egui::Context::default();
        let mut vp = VideoPlayerState::default();
        vp.active_track_id = Some(TrackId(7));
        {
            let mut q = vp.queue.lock().unwrap();
            q.frames.push_back(crate::jobs::video::DecodedVideoFrame {
                pts_ms: 0,
                image: egui::ColorImage::filled([4, 4], egui::Color32::RED),
            });
            q.frames.push_back(crate::jobs::video::DecodedVideoFrame {
                pts_ms: 100,
                image: egui::ColorImage::filled([4, 4], egui::Color32::GREEN),
            });
            q.frames.push_back(crate::jobs::video::DecodedVideoFrame {
                pts_ms: 500,
                image: egui::ColorImage::filled([4, 4], egui::Color32::BLUE),
            });
        }

        // At 150ms while Playing, both 0ms and 100ms frames are due, leaving 500ms frame queued.
        vp.sync_frame(&ctx, Some(TrackId(7)), 150, PlaybackState::Playing);
        assert!(vp.current_texture().is_some());
        assert_eq!(vp.queue.lock().unwrap().frames.len(), 1);

        // Pausing keeps current texture available without clearing queue.
        vp.sync_frame(&ctx, Some(TrackId(7)), 150, PlaybackState::Paused);
        assert!(vp.current_texture().is_some());
    }

    #[test]
    fn video_resync_triggers_only_when_non_looping_video_lags_past_threshold() {
        let now = Instant::now();
        assert!(!should_resync_video(
            false,
            PlaybackState::Playing,
            2_000,
            Some(1_000),
            None,
            now,
        ));
        assert!(should_resync_video(
            false,
            PlaybackState::Playing,
            30_000,
            Some(1_000),
            None,
            now,
        ));
        // Cooldown prevents respawn storm while ffmpeg -ss warms up
        assert!(!should_resync_video(
            false,
            PlaybackState::Playing,
            30_000,
            Some(1_000),
            Some(now - Duration::from_millis(500)),
            now,
        ));
        // Looping canvas clips never seek-resync to audio clock
        assert!(!should_resync_video(
            true,
            PlaybackState::Playing,
            30_000,
            Some(1_000),
            None,
            now,
        ));
    }
}
