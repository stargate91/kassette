use super::ffi::{
    MPV_RENDER_PARAM_API_TYPE, MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME, MPV_RENDER_PARAM_FLIP_Y,
    MPV_RENDER_PARAM_INVALID, MPV_RENDER_PARAM_OPENGL_FBO, MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
    MPV_RENDER_UPDATE_FRAME, MpvApi, mpv_handle, mpv_opengl_fbo, mpv_opengl_init_params,
    mpv_render_context, mpv_render_param,
};
use eframe::egui;
use glow::HasContext as _;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tracing::{debug, error, info, warn};

pub(crate) type GlGetProcAddress =
    Arc<dyn Fn(&CStr) -> *const c_void + Send + Sync>;

struct RenderUpdateCtx {
    needs_redraw: Arc<AtomicBool>,
    egui_ctx: egui::Context,
}

unsafe extern "C" fn on_mpv_render_update(ctx: *mut c_void) {
    if ctx.is_null() {
        return;
    }
    let state = unsafe { &*(ctx.cast::<RenderUpdateCtx>()) };
    state.needs_redraw.store(true, Ordering::Release);
    state.egui_ctx.request_repaint();
}

unsafe extern "C" fn mpv_get_proc_address(ctx: *mut c_void, name: *const c_char) -> *mut c_void {
    if ctx.is_null() || name.is_null() {
        return std::ptr::null_mut();
    }
    let cb = unsafe { &*(ctx.cast::<GlGetProcAddress>()) };
    let cname = unsafe { CStr::from_ptr(name) };
    cb(cname).cast_mut()
}

pub(crate) struct MpvGlRenderer {
    api: Arc<MpvApi>,
    mpv_handle: *mut mpv_handle,
    get_proc_address: Option<GlGetProcAddress>,
    egui_ctx: egui::Context,
    render_ctx: *mut mpv_render_context,
    update_ctx_box: Option<Box<RenderUpdateCtx>>,
    proc_ctx_box: Option<Box<GlGetProcAddress>>,
    needs_redraw: Arc<AtomicBool>,
    fbo: Option<glow::Framebuffer>,
    pub(crate) tex_id: Option<egui::TextureId>,
    fbo_size: [i32; 2],
    last_rendered_ui_seq: u64,
    pub(crate) last_render_error: Option<String>,
    diag_window_start: Instant,
    diag_ui_frames: u32,
    diag_mpv_renders: u32,
    diag_max_render_us: u64,
}

unsafe impl Send for MpvGlRenderer {}

impl MpvGlRenderer {
    pub(crate) fn new(
        api: Arc<MpvApi>,
        mpv_handle: *mut mpv_handle,
        get_proc_address: Option<GlGetProcAddress>,
        egui_ctx: egui::Context,
    ) -> Self {
        Self {
            api,
            mpv_handle,
            get_proc_address,
            egui_ctx,
            render_ctx: std::ptr::null_mut(),
            update_ctx_box: None,
            proc_ctx_box: None,
            needs_redraw: Arc::new(AtomicBool::new(false)),
            fbo: None,
            tex_id: None,
            fbo_size: [0, 0],
            last_rendered_ui_seq: u64::MAX,
            last_render_error: None,
            diag_window_start: Instant::now(),
            diag_ui_frames: 0,
            diag_mpv_renders: 0,
            diag_max_render_us: 0,
        }
    }

    pub(crate) fn mark_dirty(&self) {
        self.needs_redraw.store(true, Ordering::Release);
    }

    pub(crate) fn ensure_registered_texture(
        &mut self,
        frame: &mut eframe::Frame,
    ) -> Option<egui::TextureId> {
        if let Some(id) = self.tex_id {
            return Some(id);
        }
        let gl = frame.gl()?.clone();
        let tex = unsafe {
            let tex = match gl.create_texture() {
                Ok(t) => t,
                Err(e) => {
                    error!("Failed creating GL texture for libmpv: {e}");
                    return None;
                }
            };
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MIN_FILTER,
                glow::LINEAR as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MAG_FILTER,
                glow::LINEAR as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_S,
                glow::CLAMP_TO_EDGE as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_T,
                glow::CLAMP_TO_EDGE as i32,
            );
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                2,
                2,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            gl.bind_texture(glow::TEXTURE_2D, None);
            tex
        };
        let id = frame.register_native_glow_texture(tex);
        self.tex_id = Some(id);
        Some(id)
    }

    pub(crate) fn is_render_ctx_ready(&self) -> bool {
        !self.render_ctx.is_null()
    }

    pub(crate) fn init_render_context(&mut self) -> bool {
        if !self.render_ctx.is_null() {
            return true;
        }
        let Some(ref get_proc) = self.get_proc_address else {
            warn!("Cannot initialize libmpv OpenGL renderer: get_proc_address unavailable");
            return false;
        };
        let mut proc_box = Box::new(Arc::clone(get_proc));
        let mut init_params = mpv_opengl_init_params {
            get_proc_address: mpv_get_proc_address,
            get_proc_address_ctx: (&mut *proc_box as *mut GlGetProcAddress).cast::<c_void>(),
        };
        let api_type = c"opengl";
        let mut params = [
            mpv_render_param {
                r#type: MPV_RENDER_PARAM_API_TYPE,
                data: api_type.as_ptr().cast_mut().cast::<c_void>(),
            },
            mpv_render_param {
                r#type: MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
                data: (&mut init_params as *mut mpv_opengl_init_params).cast::<c_void>(),
            },
            mpv_render_param {
                r#type: MPV_RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];
        let mut ctx: *mut mpv_render_context = std::ptr::null_mut();
        let rc = unsafe {
            (self.api.render_context_create)(&mut ctx, self.mpv_handle, params.as_mut_ptr())
        };
        if rc < 0 || ctx.is_null() {
            let msg = format!(
                "mpv_render_context_create failed: {}",
                self.api.error_text(rc)
            );
            error!("{msg}");
            self.last_render_error = Some(msg);
            return false;
        }
        self.last_render_error = None;
        let mut update_box = Box::new(RenderUpdateCtx {
            needs_redraw: Arc::clone(&self.needs_redraw),
            egui_ctx: self.egui_ctx.clone(),
        });
        unsafe {
            (self.api.render_context_set_update_callback)(
                ctx,
                Some(on_mpv_render_update),
                (&mut *update_box as *mut RenderUpdateCtx).cast::<c_void>(),
            );
        }
        self.render_ctx = ctx;
        self.proc_ctx_box = Some(proc_box);
        self.update_ctx_box = Some(update_box);
        info!("Initialized libmpv OpenGL render context");
        true
    }

    /// Renders the active libmpv video frame into our offscreen OpenGL FBO if updated or resized.
    pub(crate) fn render_if_needed(
        &mut self,
        painter: &egui_glow::Painter,
        target_w: i32,
        target_h: i32,
        ui_seq: u64,
    ) {
        if self.last_rendered_ui_seq == ui_seq {
            return;
        }
        self.diag_ui_frames = self.diag_ui_frames.saturating_add(1);
        let Some(tex_id) = self.tex_id else {
            return;
        };
        let Some(tex) = painter.texture(tex_id) else {
            return;
        };
        if !self.init_render_context() {
            return;
        }
        let gl = painter.gl();
        let max_side = painter.max_texture_side().max(64) as i32;
        let w = target_w.clamp(2, max_side);
        let h = target_h.clamp(2, max_side);

        if self.fbo.is_none() {
            match unsafe { gl.create_framebuffer() } {
                Ok(fbo) => self.fbo = Some(fbo),
                Err(e) => {
                    error!("Failed creating FBO for libmpv: {e}");
                    return;
                }
            }
        }
        let Some(fbo) = self.fbo else {
            return;
        };

        let resized = self.fbo_size != [w, h];
        let update_flags = unsafe { (self.api.render_context_update)(self.render_ctx) };
        self.needs_redraw.store(false, Ordering::Release);
        if !resized && (update_flags & MPV_RENDER_UPDATE_FRAME) == 0 {
            self.last_rendered_ui_seq = ui_seq;
            self.maybe_log_perf();
            return;
        }

        let t_start = Instant::now();

        if resized {
            unsafe {
                gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::RGBA8 as i32,
                    w,
                    h,
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(None),
                );
                gl.bind_texture(glow::TEXTURE_2D, None);

                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
                gl.framebuffer_texture_2d(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    Some(tex),
                    0,
                );
                let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
                if status != glow::FRAMEBUFFER_COMPLETE {
                    let msg = format!("libmpv FBO incomplete (0x{status:x})");
                    error!("{msg}");
                    self.last_render_error = Some(msg);
                    gl.bind_framebuffer(glow::FRAMEBUFFER, None);
                    return;
                }
            }
            self.fbo_size = [w, h];
        }

        let mut fbo_param = mpv_opengl_fbo {
            fbo: fbo.0.get() as c_int,
            w,
            h,
            internal_format: glow::RGBA8 as c_int,
        };
        let mut flip_y: c_int = 0;
        let mut block: c_int = 0;
        let mut params = [
            mpv_render_param {
                r#type: MPV_RENDER_PARAM_OPENGL_FBO,
                data: (&mut fbo_param as *mut mpv_opengl_fbo).cast::<c_void>(),
            },
            mpv_render_param {
                r#type: MPV_RENDER_PARAM_FLIP_Y,
                data: (&mut flip_y as *mut c_int).cast::<c_void>(),
            },
            mpv_render_param {
                r#type: MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
                data: (&mut block as *mut c_int).cast::<c_void>(),
            },
            mpv_render_param {
                r#type: MPV_RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];

        unsafe {
            gl.disable(glow::SCISSOR_TEST);
            let rc = (self.api.render_context_render)(self.render_ctx, params.as_mut_ptr());
            if rc < 0 {
                let msg = format!("mpv_render_context_render failed: {}", self.api.error_text(rc));
                error!("{msg}");
                self.last_render_error = Some(msg);
            } else {
                self.last_render_error = None;
            }
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        }

        let elapsed_us = t_start.elapsed().as_micros() as u64;
        self.diag_mpv_renders = self.diag_mpv_renders.saturating_add(1);
        self.diag_max_render_us = self.diag_max_render_us.max(elapsed_us);
        self.last_rendered_ui_seq = ui_seq;
        self.maybe_log_perf();
    }

    fn maybe_log_perf(&mut self) {
        let elapsed = self.diag_window_start.elapsed();
        if elapsed < Duration::from_secs(1) {
            return;
        }
        let secs = elapsed.as_secs_f64().max(0.001);
        debug!(
            "mpv ui perf: ui_fps={:.1} mpv_draws={:.1}/s max_mpv_render_ms={:.2} fbo={}x{}",
            self.diag_ui_frames as f64 / secs,
            self.diag_mpv_renders as f64 / secs,
            self.diag_max_render_us as f64 / 1000.0,
            self.fbo_size[0],
            self.fbo_size[1],
        );
        self.diag_window_start = Instant::now();
        self.diag_ui_frames = 0;
        self.diag_mpv_renders = 0;
        self.diag_max_render_us = 0;
    }

    pub(crate) fn destroy(&mut self, gl: Option<&glow::Context>) {
        if !self.render_ctx.is_null() {
            unsafe {
                (self.api.render_context_set_update_callback)(
                    self.render_ctx,
                    None,
                    std::ptr::null_mut(),
                );
                (self.api.render_context_free)(self.render_ctx);
            }
            self.render_ctx = std::ptr::null_mut();
        }
        self.update_ctx_box = None;
        self.proc_ctx_box = None;
        if let (Some(fbo), Some(gl)) = (self.fbo.take(), gl) {
            unsafe {
                gl.delete_framebuffer(fbo);
            }
        }
    }
}

