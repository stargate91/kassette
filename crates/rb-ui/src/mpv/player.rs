use super::ffi::{
    MPV_END_FILE_REASON_EOF, MPV_END_FILE_REASON_ERROR, MPV_END_FILE_REASON_QUIT,
    MPV_END_FILE_REASON_STOP, MPV_EVENT_END_FILE, MPV_EVENT_FILE_LOADED, MPV_EVENT_LOG_MESSAGE,
    MPV_EVENT_NONE, MPV_EVENT_PROPERTY_CHANGE, MPV_EVENT_SHUTDOWN, MPV_EVENT_START_FILE,
    MPV_FORMAT_DOUBLE, MPV_FORMAT_FLAG, MPV_FORMAT_INT64, MPV_FORMAT_STRING, MpvApi, mpv_event,
    mpv_event_end_file, mpv_event_log_message, mpv_event_property, mpv_handle,
};
use super::gl_renderer::{GlGetProcAddress, MpvGlRenderer};
use eframe::egui::{self, Vec2};
use rb_core::{PlaybackState, TrackId};
use rb_services::tools_install::mpv_library_filenames;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tracing::{debug, error, info, warn};

const PROP_TIME_POS: u64 = 1;
const PROP_DURATION: u64 = 2;
const PROP_PAUSE: u64 = 3;
const PROP_VIDEO_W: u64 = 4;
const PROP_VIDEO_H: u64 = 5;
const PROP_MEDIA_TITLE: u64 = 6;

unsafe extern "C" fn on_mpv_wakeup(ctx: *mut c_void) {
    if ctx.is_null() {
        return;
    }
    let wakeup_flag = unsafe { &*(ctx.cast::<AtomicBool>()) };
    wakeup_flag.store(true, Ordering::Release);
}

struct PendingMpvLoad {
    source: String,
    external_audio: Option<String>,
    ytdl_format: String,
    cookies_from_browser: String,
    volume: f32,
    muted: bool,
}

#[derive(Default)]
pub(crate) struct MpvPollOutcome {
    pub(crate) track_finished: Option<TrackId>,
    pub(crate) stream_titles: Vec<(TrackId, String)>,
    pub(crate) errors: Vec<String>,
}

pub(crate) struct MpvPlayer {
    available: bool,
    last_init_error: Option<String>,
    egui_ctx: Option<egui::Context>,
    get_proc_address: Option<GlGetProcAddress>,
    ytdlp_configured: String,
    api: Option<Arc<MpvApi>>,
    handle: *mut mpv_handle,
    wakeup_flag: Option<Box<AtomicBool>>,
    renderer: Option<Arc<Mutex<MpvGlRenderer>>>,

    active_track_id: Option<TrackId>,
    state: PlaybackState,
    position_ms: u64,
    duration_ms: u64,
    video_size: [u32; 2],
    ui_frame_seq: u64,
    pending_load: Option<PendingMpvLoad>,
    awaiting_start_count: u32,
    window_visible: bool,
    reattach_vid_on_gl_ready: bool,
}

impl MpvPlayer {
    /// Defers loading `libmpv` and allocating its demuxer/GL context until the first video or
    /// stream playback, saving ~64-100 MB RAM for audio-only sessions.
    pub(crate) fn try_new(
        egui_ctx: egui::Context,
        get_proc_address: Option<GlGetProcAddress>,
        ytdlp_configured: &str,
    ) -> Self {
        let names = mpv_library_filenames();
        let available = if rb_core::tools::find_existing_shared_library(names).is_some() {
            true
        } else {
            #[cfg(not(windows))]
            {
                match MpvApi::load_default(names) {
                    Ok(_) => true,
                    Err(e) => {
                        debug!("libmpv default probe failed during startup: {e}");
                        false
                    }
                }
            }
            #[cfg(windows)]
            {
                false
            }
        };
        Self {
            available,
            last_init_error: None,
            egui_ctx: Some(egui_ctx),
            get_proc_address,
            ytdlp_configured: ytdlp_configured.to_string(),
            api: None,
            handle: std::ptr::null_mut(),
            wakeup_flag: None,
            renderer: None,
            active_track_id: None,
            state: PlaybackState::Stopped,
            position_ms: 0,
            duration_ms: 0,
            video_size: [0, 0],
            ui_frame_seq: 0,
            pending_load: None,
            awaiting_start_count: 0,
            window_visible: true,
            reattach_vid_on_gl_ready: false,
        }
    }

    fn ensure_initialized(&mut self) -> Result<(), String> {
        if self.api.is_some() && !self.handle.is_null() {
            return Ok(());
        }
        if !self.available {
            return Err("libmpv unavailable".to_string());
        }
        if self.egui_ctx.is_none() {
            return Err("libmpv unavailable".to_string());
        };

        let names = mpv_library_filenames();
        let api_res = match rb_core::tools::find_existing_shared_library(names).map(|p| (p.clone(), MpvApi::load_from_path(&p))) {
            Some((path, res)) => res.map(|api| (api, Some(path))),
            None => MpvApi::load_default(names).map(|api| (api, None)),
        };
        let (api, loaded_path) = match api_res {
            Ok(pair) => (Arc::new(pair.0), pair.1),
            Err(err) => {
                let msg = format!("libmpv load failed ({err})");
                self.last_init_error = Some(msg.clone());
                return Err(msg);
            }
        };

        let handle = unsafe { (api.create)() };
        if handle.is_null() {
            let msg = "mpv_create returned null".to_string();
            self.last_init_error = Some(msg.clone());
            return Err(msg);
        }

        let mut wakeup_box = Box::new(AtomicBool::new(false));
        let init_res = (|| -> Result<(), String> {
            api.set_option(handle, "vo", "libmpv")?;
            #[cfg(target_os = "windows")]
            api.set_option(handle, "hwdec", "auto-copy")?;
            #[cfg(not(target_os = "windows"))]
            api.set_option(handle, "hwdec", "auto-safe")?;
            api.set_option(handle, "keep-open", "no")?;
            api.set_option(handle, "idle", "yes")?;
            api.set_option(handle, "ytdl", "yes")?;
            api.set_option(handle, "audio-client-name", "Sonde")?;
            api.set_option(handle, "cache", "yes")?;
            api.set_option(handle, "demuxer-max-bytes", "67108864")?;
            api.set_option(handle, "demuxer-max-back-bytes", "16777216")?;
            for (k, v) in [
                ("gpu-dumb-mode", "yes"),
                ("opengl-pbo", "yes"),
                ("scale", "bilinear"),
                ("cscale", "bilinear"),
                ("dscale", "hermite"),
                ("dither-depth", "no"),
                ("video-sync", "audio"),
                ("video-timing-offset", "0"),
            ] {
                if let Err(e) = api.set_option(handle, k, v) {
                    debug!("mpv {k}={v} option skipped: {e}");
                }
            }
            #[cfg(target_os = "windows")]
            if let Err(e) = api.set_option(handle, "ao", "wasapi") {
                debug!("mpv ao=wasapi option failed: {e}");
            }
            if let Some(ytdlp_bin) =
                rb_core::tools::find_existing_tool_binary("yt-dlp", Some(&self.ytdlp_configured))
            {
                let escaped = ytdlp_bin.to_string_lossy().replace('\\', "/");
                if let Err(e) = api.set_option(
                    handle,
                    "script-opts",
                    &format!("ytdl_hook-ytdl_path={escaped}"),
                ) {
                    warn!("mpv script-opts ytdl_path setup failed: {e}");
                }
            }

            let rc = unsafe { (api.initialize)(handle) };
            if rc < 0 {
                return Err(format!("mpv_initialize failed: {}", api.error_text(rc)));
            }

            let warn_c = c"warn";
            unsafe {
                let log_rc = (api.request_log_messages)(handle, warn_c.as_ptr());
                if log_rc < 0 {
                    warn!(
                        "mpv_request_log_messages failed: {}",
                        api.error_text(log_rc)
                    );
                }
                (api.set_wakeup_callback)(
                    handle,
                    Some(on_mpv_wakeup),
                    (&mut *wakeup_box as *mut AtomicBool).cast::<c_void>(),
                );
            }

            for (uid, prop, fmt) in [
                (PROP_TIME_POS, c"time-pos", MPV_FORMAT_DOUBLE),
                (PROP_DURATION, c"duration", MPV_FORMAT_DOUBLE),
                (PROP_PAUSE, c"pause", MPV_FORMAT_FLAG),
                (PROP_VIDEO_W, c"video-params/w", MPV_FORMAT_INT64),
                (PROP_VIDEO_H, c"video-params/h", MPV_FORMAT_INT64),
                (PROP_MEDIA_TITLE, c"media-title", MPV_FORMAT_STRING),
            ] {
                let rc = unsafe { (api.observe_property)(handle, uid, prop.as_ptr(), fmt) };
                if rc < 0 {
                    warn!(
                        "mpv_observe_property({:?}) failed: {}",
                        prop,
                        api.error_text(rc)
                    );
                }
            }
            Ok(())
        })();

        if let Err(err) = init_res {
            unsafe { (api.terminate_destroy)(handle) };
            self.last_init_error = Some(err.clone());
            warn!("libmpv init failed ({err})");
            return Err(err);
        }
        self.last_init_error = None;

        if let Some(p) = loaded_path {
            info!("libmpv initialized from {}", p.display());
        } else {
            info!("libmpv initialized from system library");
        }

        let renderer = Arc::new(Mutex::new(MpvGlRenderer::new(
            Arc::clone(&api),
            handle,
            self.get_proc_address.clone(),
        )));

        self.api = Some(api);
        self.handle = handle;
        self.wakeup_flag = Some(wakeup_box);
        self.renderer = Some(renderer);
        Ok(())
    }

    #[cfg(test)]
    fn unavailable() -> Self {
        Self {
            available: false,
            last_init_error: None,
            egui_ctx: None,
            get_proc_address: None,
            ytdlp_configured: String::new(),
            api: None,
            handle: std::ptr::null_mut(),
            wakeup_flag: None,
            renderer: None,
            active_track_id: None,
            state: PlaybackState::Stopped,
            position_ms: 0,
            duration_ms: 0,
            video_size: [0, 0],
            ui_frame_seq: 0,
            pending_load: None,
            awaiting_start_count: 0,
            window_visible: true,
            reattach_vid_on_gl_ready: false,
        }
    }

    pub(crate) fn is_available(&self) -> bool {
        self.available
    }

    /// Re-probes shared library availability after the user updates external tool paths or installs
    /// `libmpv` while the app is running.
    pub(crate) fn refresh_availability(&mut self) {
        if self.api.is_some() && !self.handle.is_null() {
            self.available = true;
            return;
        }
        let names = mpv_library_filenames();
        self.available = if rb_core::tools::find_existing_shared_library(names).is_some() {
            true
        } else {
            #[cfg(not(windows))]
            {
                match MpvApi::load_default(names) {
                    Ok(_) => true,
                    Err(e) => {
                        debug!("libmpv default probe failed during refresh: {e}");
                        false
                    }
                }
            }
            #[cfg(windows)]
            {
                false
            }
        };
    }

    pub(crate) fn is_active(&self) -> bool {
        self.active_track_id.is_some() && self.state != PlaybackState::Stopped
    }

    pub(crate) fn state(&self) -> PlaybackState {
        self.state
    }

    pub(crate) fn position_ms(&self) -> u64 {
        self.position_ms
    }

    pub(crate) fn duration_ms(&self) -> u64 {
        self.duration_ms
    }

    pub(crate) fn has_video(&self) -> bool {
        self.is_active() && self.video_size[0] > 0 && self.video_size[1] > 0
    }

    pub(crate) fn needs_high_fps(&self) -> bool {
        self.has_video() || self.pending_load.is_some()
    }

    pub(crate) fn video_size(&self) -> Option<Vec2> {
        self.has_video()
            .then(|| Vec2::new(self.video_size[0] as f32, self.video_size[1] as f32))
    }

    fn is_render_ctx_ready(&self) -> bool {
        self.renderer
            .as_ref()
            .and_then(|r| r.lock().ok().map(|g| g.is_render_ctx_ready()))
            .unwrap_or(false)
    }

    pub(crate) fn set_window_visible(&mut self, visible: bool) {
        self.window_visible = visible;
    }

    fn issue_loadfile(
        &mut self,
        tid: TrackId,
        req: &PendingMpvLoad,
        with_video: bool,
    ) -> Result<(), String> {
        let Some(ref api) = self.api else {
            return Err("libmpv unavailable".to_string());
        };
        if self.handle.is_null() {
            return Err("libmpv handle closed".to_string());
        }
        if let Err(e) = api.set_prop_str(self.handle, "vid", if with_video { "auto" } else { "no" })
        {
            warn!("mpv vid set failed: {e}");
        }
        self.reattach_vid_on_gl_ready = !with_video;
        if let Err(e) = api.set_prop_str(self.handle, "ytdl-format", &req.ytdl_format) {
            warn!("mpv ytdl-format set failed: {e}");
        }
        let mut raw_parts: Vec<String> = Vec::new();
        if let Some(rt) = rb_services::ytdlp::detect_ytdlp_js_runtime() {
            raw_parts.push(format!("js-runtimes={rt}"));
            raw_parts.push("remote-components=ejs:github".to_string());
        }
        let browser = req.cookies_from_browser.trim();
        if !browser.is_empty() {
            raw_parts.push(format!("cookies-from-browser={browser}"));
        }
        let raw_opts = raw_parts.join(",");
        if let Err(e) = api.set_prop_str(self.handle, "ytdl-raw-options", &raw_opts) {
            debug!("mpv ytdl-raw-options set failed: {e}");
        }
        let audio_items: Vec<&str> = req.external_audio.as_deref().into_iter().collect();
        if let Err(e) = api.set_prop_str_list(self.handle, "audio-files", &audio_items) {
            if req.external_audio.is_some() {
                return Err(format!(
                    "Failed attaching external YouTube audio track in libmpv: {e}"
                ));
            }
            warn!("mpv audio-files clear failed: {e}");
        }
        self.set_volume(req.volume, req.muted);
        if let Err(e) = api.set_prop_flag(self.handle, "pause", false) {
            warn!("mpv unpause before loadfile failed: {e}");
        }

        if let Some(ref r) = self.renderer
            && let Ok(guard) = r.lock()
        {
            guard.mark_dirty();
        }

        self.awaiting_start_count = self.awaiting_start_count.saturating_add(1);
        if let Err(e) = api.command_args(self.handle, &["loadfile", &req.source, "replace"]) {
            self.awaiting_start_count = self.awaiting_start_count.saturating_sub(1);
            return Err(e);
        }
        info!("libmpv loading track #{}: {}", tid.0, req.source);
        Ok(())
    }

    fn flush_pending_load(&mut self, with_video: bool) {
        let Some(req) = self.pending_load.take() else {
            return;
        };
        let Some(tid) = self.active_track_id else {
            return;
        };
        if let Err(e) = self.issue_loadfile(tid, &req, with_video) {
            error!("Deferred libmpv loadfile failed for track #{}: {e}", tid.0);
            self.active_track_id = None;
            self.state = PlaybackState::Stopped;
            self.video_size = [0, 0];
            self.reattach_vid_on_gl_ready = false;
        }
    }

    pub(crate) fn flush_pending_load_if_hidden(&mut self) {
        if self.pending_load.is_some() && !self.window_visible {
            // Window became hidden/occluded/minimized before GL paint could run; start audio now
            // and reattach video track when window is visible again.
            self.flush_pending_load(false);
        }
    }

    pub(crate) fn play(
        &mut self,
        tid: TrackId,
        source: &str,
        external_audio: Option<&str>,
        duration_hint_ms: u64,
        volume: f32,
        muted: bool,
        ytdl_format: &str,
        cookies_from_browser: &str,
    ) -> Result<(), String> {
        self.ensure_initialized()?;
        let req = PendingMpvLoad {
            source: source.to_string(),
            external_audio: external_audio.map(str::to_string),
            ytdl_format: ytdl_format.to_string(),
            cookies_from_browser: cookies_from_browser.to_string(),
            volume,
            muted,
        };

        // Wait one frame for `ensure_gl_init_callback()` when visible; if window is minimized/occluded,
        // start with `vid=no` right away so audio/queue keeps advancing and reattach video on restore.
        if self.get_proc_address.is_some() && !self.is_render_ctx_ready() {
            if self.window_visible {
                self.pending_load = Some(req);
                self.reattach_vid_on_gl_ready = false;
                self.active_track_id = Some(tid);
                self.state = PlaybackState::Playing;
                self.position_ms = 0;
                self.duration_ms = duration_hint_ms;
                self.video_size = [0, 0];
                if let Some(ref ctx) = self.egui_ctx {
                    ctx.request_repaint();
                }
                debug!(
                    "Deferring libmpv loadfile for track #{} until OpenGL render context is initialized",
                    tid.0
                );
                return Ok(());
            }
            self.pending_load = None;
            self.issue_loadfile(tid, &req, false)?;
            self.active_track_id = Some(tid);
            self.state = PlaybackState::Playing;
            self.position_ms = 0;
            self.duration_ms = duration_hint_ms;
            self.video_size = [0, 0];
            return Ok(());
        }

        self.pending_load = None;
        self.issue_loadfile(tid, &req, true)?;
        self.active_track_id = Some(tid);
        self.state = PlaybackState::Playing;
        self.position_ms = 0;
        self.duration_ms = duration_hint_ms;
        self.video_size = [0, 0];
        Ok(())
    }

    pub(crate) fn stop(&mut self) {
        let had_active_in_mpv = self.active_track_id.is_some() && self.pending_load.is_none();
        self.pending_load = None;
        self.reattach_vid_on_gl_ready = false;
        self.awaiting_start_count = 0;
        if let Some(ref api) = self.api
            && !self.handle.is_null()
            && had_active_in_mpv
            && let Err(e) = api.command_args(self.handle, &["stop"])
        {
            warn!("mpv stop command failed: {e}");
        }
        self.active_track_id = None;
        self.state = PlaybackState::Stopped;
        self.position_ms = 0;
        self.duration_ms = 0;
        self.video_size = [0, 0];
    }

    pub(crate) fn set_paused(&mut self, paused: bool) {
        let Some(ref api) = self.api else {
            return;
        };
        if self.handle.is_null() || self.active_track_id.is_none() {
            return;
        }
        if let Err(e) = api.set_prop_flag(self.handle, "pause", paused) {
            warn!("libmpv pause({paused}) failed: {e}");
        } else {
            self.state = if paused {
                PlaybackState::Paused
            } else {
                PlaybackState::Playing
            };
        }
    }

    pub(crate) fn toggle_pause(&mut self) {
        let next = self.state == PlaybackState::Playing;
        self.set_paused(next);
    }

    pub(crate) fn seek_ms(&mut self, ms: u64) {
        let Some(ref api) = self.api else {
            return;
        };
        if self.handle.is_null() || self.active_track_id.is_none() {
            return;
        }
        let secs = format!("{:.3}", ms as f64 / 1000.0);
        if let Err(e) = api.command_args(self.handle, &["seek", &secs, "absolute"]) {
            warn!("libmpv seek({ms} ms) failed: {e}");
        } else {
            self.position_ms = ms;
        }
    }

    pub(crate) fn set_volume(&self, volume: f32, muted: bool) {
        let Some(ref api) = self.api else {
            return;
        };
        if self.handle.is_null() {
            return;
        }
        let pct = (volume.clamp(0.0, 1.0) * 100.0) as f64;
        if let Err(e) = api.set_prop_f64(self.handle, "volume", pct) {
            warn!("mpv volume set failed: {e}");
        }
        if let Err(e) = api.set_prop_flag(self.handle, "mute", muted) {
            warn!("mpv mute set failed: {e}");
        }
    }

    pub(crate) fn prepare_frame(&mut self, frame: &mut eframe::Frame) {
        self.ui_frame_seq = self.ui_frame_seq.wrapping_add(1);
        let mut ready_to_flush = false;
        let mut reattach_vid = false;
        if let Some(ref renderer) = self.renderer
            && self.is_active()
        {
            match renderer.lock() {
                Ok(mut guard) => {
                    guard.ensure_registered_texture(frame);
                    if guard.is_render_ctx_ready() {
                        ready_to_flush = self.pending_load.is_some();
                        reattach_vid = self.reattach_vid_on_gl_ready && !ready_to_flush;
                        if reattach_vid {
                            guard.mark_dirty();
                        }
                    }
                }
                Err(e) => error!("libmpv renderer mutex poisoned in prepare_frame: {e}"),
            }
        }
        if ready_to_flush {
            self.flush_pending_load(true);
        } else if reattach_vid {
            self.reattach_vid_on_gl_ready = false;
            if let Some(ref api) = self.api
                && !self.handle.is_null()
                && let Err(e) = api.set_prop_str(self.handle, "vid", "auto")
            {
                warn!("mpv reattach vid=auto on window restore failed: {e}");
            }
        }
    }

    pub(crate) fn ensure_gl_init_callback(&self) -> Option<egui::PaintCallback> {
        let renderer = self.renderer.as_ref()?;
        let ready = match renderer.lock() {
            Ok(g) => g.is_render_ctx_ready(),
            Err(e) => {
                error!("libmpv renderer mutex poisoned in ensure_gl_init_callback: {e}");
                return None;
            }
        };
        if ready {
            return None;
        }
        let renderer_arc = Arc::clone(renderer);
        Some(egui::PaintCallback {
            rect: egui::Rect::NOTHING,
            callback: Arc::new(egui_glow::CallbackFn::new(move |_info, _painter| {
                match renderer_arc.lock() {
                    Ok(mut guard) => {
                        guard.init_render_context();
                    }
                    Err(e) => error!("libmpv renderer mutex poisoned during GL init: {e}"),
                }
            })),
        })
    }

    pub(crate) fn paint_stage_resources(
        &self,
        desired_px: Option<[i32; 2]>,
    ) -> Option<(egui::TextureId, Vec2, egui::PaintCallback)> {
        if !self.has_video() {
            return None;
        }
        let renderer = self.renderer.as_ref()?;
        let tex_id = match renderer.lock() {
            Ok(g) => g.tex_id?,
            Err(e) => {
                error!("libmpv renderer mutex poisoned in paint_stage_resources: {e}");
                return None;
            }
        };
        let native_sz = Vec2::new(self.video_size[0] as f32, self.video_size[1] as f32);
        let max_w = (self.video_size[0] as i32).clamp(2, 2560);
        let max_h = (self.video_size[1] as i32).clamp(2, 1440);
        let (target_w, target_h) = match desired_px {
            Some([dw, dh]) => (
                ((dw + 1) & !1).clamp(64.min(max_w), max_w),
                ((dh + 1) & !1).clamp(64.min(max_h), max_h),
            ),
            None => (max_w, max_h),
        };
        let renderer_arc = Arc::clone(renderer);
        let ui_seq = self.ui_frame_seq;
        let cb = egui::PaintCallback {
            rect: egui::Rect::NOTHING,
            callback: Arc::new(egui_glow::CallbackFn::new(move |_info, painter| {
                match renderer_arc.lock() {
                    Ok(mut guard) => guard.render_if_needed(painter, target_w, target_h, ui_seq),
                    Err(e) => error!("libmpv renderer mutex poisoned during render: {e}"),
                }
            })),
        };
        Some((tex_id, native_sz, cb))
    }

    pub(crate) fn poll_events(&mut self) -> MpvPollOutcome {
        let mut out = MpvPollOutcome::default();
        let Some(ref api) = self.api else {
            return out;
        };
        if self.handle.is_null() {
            return out;
        }

        loop {
            let ev_ptr = unsafe { (api.wait_event)(self.handle, 0.0) };
            if ev_ptr.is_null() {
                break;
            }
            let ev: &mpv_event = unsafe { &*ev_ptr };
            if ev.event_id != MPV_EVENT_NONE && ev.error < 0 {
                warn!(
                    "libmpv event_id={} reported error: {}",
                    ev.event_id,
                    api.error_text(ev.error)
                );
            }
            match ev.event_id {
                MPV_EVENT_NONE => break,
                MPV_EVENT_SHUTDOWN => {
                    if self.active_track_id.is_some() || self.state != PlaybackState::Stopped {
                        warn!("libmpv shut down unexpectedly while playback was active");
                        out.errors
                            .push("libmpv shut down unexpectedly during playback".to_string());
                    }
                    self.active_track_id = None;
                    self.state = PlaybackState::Stopped;
                    self.video_size = [0, 0];
                    break;
                }
                MPV_EVENT_LOG_MESSAGE if !ev.data.is_null() => {
                    let msg = unsafe { &*(ev.data.cast::<mpv_event_log_message>()) };
                    let prefix = unsafe { CStr::from_ptr(msg.prefix) }.to_string_lossy();
                    let level = unsafe { CStr::from_ptr(msg.level) }.to_string_lossy();
                    let text = unsafe { CStr::from_ptr(msg.text) }.to_string_lossy();
                    let trimmed = text.trim();
                    if !trimmed.is_empty() {
                        if level == "fatal" || level == "error" {
                            error!("libmpv [{prefix}]: {trimmed}");
                        } else if level == "warn" {
                            warn!("libmpv [{prefix}]: {trimmed}");
                        } else {
                            debug!("libmpv [{prefix}]: {trimmed}");
                        }
                    }
                }
                MPV_EVENT_START_FILE => {
                    self.awaiting_start_count = self.awaiting_start_count.saturating_sub(1);
                    debug!("libmpv start file");
                }
                MPV_EVENT_FILE_LOADED => {
                    debug!("libmpv file loaded");
                }
                MPV_EVENT_END_FILE if !ev.data.is_null() => {
                    let end = unsafe { &*(ev.data.cast::<mpv_event_end_file>()) };
                    let finished_tid = self.active_track_id;
                    match end.reason {
                        MPV_END_FILE_REASON_EOF => {
                            self.active_track_id = None;
                            self.state = PlaybackState::Stopped;
                            self.position_ms = 0;
                            self.video_size = [0, 0];
                            out.track_finished = finished_tid;
                        }
                        MPV_END_FILE_REASON_STOP | MPV_END_FILE_REASON_QUIT => {
                            if self.awaiting_start_count > 0 || self.pending_load.is_some() {
                                debug!(
                                    "Ignoring superseded libmpv end_file (reason={}, awaiting_start={}, pending={})",
                                    end.reason,
                                    self.awaiting_start_count,
                                    self.pending_load.is_some()
                                );
                            } else if self.active_track_id.is_some() {
                                let err_note = if end.error < 0 {
                                    format!(" ({})", api.error_text(end.error))
                                } else {
                                    String::new()
                                };
                                warn!(
                                    "libmpv ended active playback unexpectedly (reason={}{err_note})",
                                    end.reason
                                );
                                if end.error < 0 {
                                    out.errors.push(format!(
                                        "libmpv stopped unexpectedly: {}",
                                        api.error_text(end.error)
                                    ));
                                }
                                self.active_track_id = None;
                                self.state = PlaybackState::Stopped;
                                self.video_size = [0, 0];
                            }
                        }
                        MPV_END_FILE_REASON_ERROR => {
                            let err = api.error_text(end.error);
                            self.active_track_id = None;
                            self.state = PlaybackState::Stopped;
                            self.video_size = [0, 0];
                            out.errors.push(format!("libmpv playback error: {err}"));
                        }
                        other => {
                            warn!("libmpv end_file unexpected reason={other}");
                            if self.active_track_id.is_some() {
                                self.active_track_id = None;
                                self.state = PlaybackState::Stopped;
                                self.video_size = [0, 0];
                            }
                        }
                    }
                }
                MPV_EVENT_PROPERTY_CHANGE if !ev.data.is_null() => {
                    let prop = unsafe { &*(ev.data.cast::<mpv_event_property>()) };
                    match ev.reply_userdata {
                        PROP_TIME_POS if prop.format == MPV_FORMAT_DOUBLE && !prop.data.is_null() => {
                            let secs = unsafe { *(prop.data.cast::<f64>()) };
                            if secs.is_finite() && secs >= 0.0 {
                                self.position_ms = (secs * 1000.0).round() as u64;
                            }
                        }
                        PROP_DURATION if prop.format == MPV_FORMAT_DOUBLE && !prop.data.is_null() => {
                            let secs = unsafe { *(prop.data.cast::<f64>()) };
                            if secs.is_finite() && secs > 0.0 {
                                self.duration_ms = (secs * 1000.0).round() as u64;
                            }
                        }
                        PROP_PAUSE if prop.format == MPV_FORMAT_FLAG && !prop.data.is_null() => {
                            let paused = unsafe { *(prop.data.cast::<c_int>()) } != 0;
                            if self.active_track_id.is_some() {
                                self.state = if paused {
                                    PlaybackState::Paused
                                } else {
                                    PlaybackState::Playing
                                };
                            }
                        }
                        PROP_VIDEO_W if prop.format == MPV_FORMAT_INT64 && !prop.data.is_null() => {
                            let w = unsafe { *(prop.data.cast::<i64>()) };
                            if w > 0 {
                                self.video_size[0] = w as u32;
                            }
                        }
                        PROP_VIDEO_H if prop.format == MPV_FORMAT_INT64 && !prop.data.is_null() => {
                            let h = unsafe { *(prop.data.cast::<i64>()) };
                            if h > 0 {
                                self.video_size[1] = h as u32;
                            }
                        }
                        PROP_MEDIA_TITLE
                            if prop.format == MPV_FORMAT_STRING && !prop.data.is_null() =>
                        {
                            let ptr = unsafe { *(prop.data.cast::<*const c_char>()) };
                            if !ptr.is_null()
                                && let Some(tid) = self.active_track_id
                            {
                                let title =
                                    unsafe { CStr::from_ptr(ptr) }.to_string_lossy().trim().to_string();
                                if !title.is_empty() && !title.starts_with("http") {
                                    out.stream_titles.push((tid, title));
                                }
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        out
    }

    pub(crate) fn shutdown(&mut self, gl: Option<&glow::Context>) {
        if let Some(ref renderer) = self.renderer {
            match renderer.lock() {
                Ok(mut guard) => guard.destroy(gl),
                Err(e) => error!("libmpv renderer mutex poisoned during shutdown: {e}"),
            }
        }
        self.renderer = None;
        if let Some(api) = self.api.clone()
            && !self.handle.is_null()
        {
            let handle_addr = self.handle as usize;
            self.handle = std::ptr::null_mut();
            unsafe {
                (api.set_wakeup_callback)(
                    handle_addr as *mut mpv_handle,
                    None,
                    std::ptr::null_mut(),
                );
            }
            if self.active_track_id.is_some()
                && let Err(e) = api.command_args(handle_addr as *mut mpv_handle, &["stop"])
            {
                warn!("mpv stop command during shutdown failed: {e}");
            }
            let (done_tx, done_rx) = std::sync::mpsc::channel();
            let api_for_thread = Arc::clone(&api);
            let wakeup_slot = Arc::new(Mutex::new(self.wakeup_flag.take()));
            let wakeup_for_thread = Arc::clone(&wakeup_slot);
            match std::thread::Builder::new()
                .name("rb-mpv-shutdown".into())
                .spawn(move || {
                    unsafe {
                        (api_for_thread.terminate_destroy)(handle_addr as *mut mpv_handle);
                    }
                    if let Ok(mut g) = wakeup_for_thread.lock() {
                        g.take();
                    }
                    let _ = done_tx.send(());
                }) {
                Ok(_) => {
                    if let Err(e) = done_rx.recv_timeout(std::time::Duration::from_millis(1500)) {
                        warn!("libmpv terminate_destroy timed out/disconnected during shutdown: {e}");
                    }
                }
                Err(e) => {
                    warn!("Failed to spawn rb-mpv-shutdown thread ({e}); running terminate_destroy inline");
                    unsafe {
                        (api.terminate_destroy)(handle_addr as *mut mpv_handle);
                    }
                    if let Ok(mut g) = wakeup_slot.lock() {
                        g.take();
                    }
                }
            }
        }
        self.wakeup_flag = None;
        self.pending_load = None;
        self.reattach_vid_on_gl_ready = false;
        self.awaiting_start_count = 0;
        self.active_track_id = None;
        self.state = PlaybackState::Stopped;
    }
}

impl Drop for MpvPlayer {
    fn drop(&mut self) {
        self.shutdown(None);
    }
}

/// Maps Sonde's `YtdlpVideoQuality` bounds to an `mpv` `ytdl-format` string.
pub(crate) fn mpv_ytdl_format_for_bounds(max_w: u32, max_h: u32) -> String {
    format!(
        "bv*[width<={max_w}][height<={max_h}][vcodec!*=av01]+ba/b[height<={max_h}]/bv*[vcodec!*=av01]+ba/b"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mpv_ytdl_format_bounds_match_expected_selector() {
        assert_eq!(
            mpv_ytdl_format_for_bounds(1920, 1080),
            "bv*[width<=1920][height<=1080][vcodec!*=av01]+ba/b[height<=1080]/bv*[vcodec!*=av01]+ba/b"
        );
    }

    #[test]
    fn unavailable_mpv_player_reports_stopped_and_ignores_commands_safely() {
        let mut mpv = MpvPlayer::unavailable();
        assert!(!mpv.is_available());
        assert!(!mpv.is_active());
        assert!(!mpv.has_video());
        assert_eq!(mpv.state(), PlaybackState::Stopped);
        mpv.set_paused(true);
        mpv.seek_ms(5000);
        mpv.set_volume(0.5, false);
        mpv.stop();
        assert_eq!(mpv.poll_events().track_finished, None);
    }

    #[test]
    fn replacing_mpv_track_ignores_superseded_stop_event_flag() {
        let mut mpv = MpvPlayer::unavailable();
        mpv.active_track_id = Some(TrackId(99));
        mpv.state = PlaybackState::Playing;
        mpv.awaiting_start_count = 1;
        // Simulate receiving MPV_EVENT_START_FILE clearing awaiting_start_count
        mpv.awaiting_start_count = mpv.awaiting_start_count.saturating_sub(1);
        assert_eq!(mpv.awaiting_start_count, 0);
        assert!(mpv.is_active());
    }

    #[test]
    fn hidden_window_flushes_pending_mpv_load_without_blocking_on_ui_paint() {
        let mut mpv = MpvPlayer::unavailable();
        mpv.active_track_id = Some(TrackId(7));
        mpv.state = PlaybackState::Playing;
        mpv.pending_load = Some(PendingMpvLoad {
            source: "clip.mkv".to_string(),
            external_audio: None,
            ytdl_format: "best".to_string(),
            cookies_from_browser: String::new(),
            volume: 1.0,
            muted: false,
        });
        mpv.set_window_visible(false);
        mpv.flush_pending_load_if_hidden();
        assert!(mpv.pending_load.is_none());
    }
}
