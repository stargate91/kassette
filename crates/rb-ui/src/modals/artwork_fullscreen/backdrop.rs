use crate::image_focus::DEFAULT_ARTIST_FOCUS;
use crate::panes::artwork::fit_size_preserving_aspect;
use crate::slideshow::compute_ken_burns_uv_with_focus;
use crate::theme::ThemeTokens;
use eframe::egui::{self, Color32, Mesh, Pos2, Rect, Shape, Stroke, TextureHandle, TextureId, Vec2};
use rb_audio::SPECTRUM_BANDS;

const MAX_WIDESCREEN_FILL_UPSCALE: f32 = 1.65;
const MAX_SQUARE_FILL_UPSCALE: f32 = 1.45;
const MAX_WIDESCREEN_ASPECT_MISMATCH: f32 = 1.28;
const MAX_FILL_ASPECT_MISMATCH: f32 = 1.95;
const MIN_SHARP_FILL_LONG_SIDE: f32 = 960.0;
const MIN_SQUARE_FILL_LONG_SIDE: f32 = 1300.0;
const MIN_EDITORIAL_LONG_SIDE: f32 = 640.0;
const HIGH_RES_EDITORIAL_LONG_SIDE: f32 = 900.0;

#[derive(Clone)]
pub(super) struct TheaterSlide {
    pub(super) tex: TextureHandle,
    pub(super) ambient: Option<TextureHandle>,
    pub(super) focus: [f32; 2],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum TheaterRenderPlan {
    /// Image has enough resolution & widescreen landscape ratio to fill the viewport cleanly.
    SharpFill,
    /// Image is `>= 640px` but its ratio doesn't match widescreen `Fill` (e.g. `1:1`, `4:3`, portrait)
    /// or viewport upscale would be too aggressive: render softly feathered on the right editorial
    /// zone so it never collides with the lower-left album cover or forms a competing card.
    EditorialSplit {
        max_scale: f32,
        ambient_strength: f32,
    },
    /// Image is too low-resolution (`< 640px`) for sharp presentation (or is an already
    /// pre-blurred fallback): render solely as a soft blurred ambient atmospheric background.
    AmbientOnly,
}

pub(super) enum BackdropMode<'a> {
    Cinema {
        cur: Option<&'a TheaterSlide>,
        prev: Option<&'a TheaterSlide>,
        crossfade_alpha: f32,
        fallback: Option<&'a TextureHandle>,
        time_secs: f64,
    },
    Ambient {
        cur: Option<&'a TheaterSlide>,
        prev: Option<&'a TheaterSlide>,
        crossfade_alpha: f32,
        fallback: Option<&'a TextureHandle>,
        time_secs: f64,
        strength: f32,
    },
}

pub(super) fn classify_theater_render(
    viewport_size: Vec2,
    tex_size: Vec2,
    is_blurred_fallback: bool,
) -> TheaterRenderPlan {
    if is_blurred_fallback {
        return TheaterRenderPlan::AmbientOnly;
    }

    let vw = viewport_size.x.max(1.0);
    let vh = viewport_size.y.max(1.0);
    let tw = tex_size.x.max(1.0);
    let th = tex_size.y.max(1.0);
    let tex_max = tw.max(th);

    if tex_max < MIN_EDITORIAL_LONG_SIDE {
        return TheaterRenderPlan::AmbientOnly;
    }

    let fill_scale = (vw / tw).max(vh / th);
    let viewport_aspect = vw / vh;
    let img_aspect = tw / th;
    let aspect_mismatch = (viewport_aspect / img_aspect).max(img_aspect / viewport_aspect);

    let widescreen_fill = tw > th
        && tex_max >= MIN_SHARP_FILL_LONG_SIDE
        && fill_scale <= MAX_WIDESCREEN_FILL_UPSCALE
        && aspect_mismatch <= MAX_WIDESCREEN_ASPECT_MISMATCH;
    let square_or_4_3_fill = tw >= th
        && tex_max >= MIN_SQUARE_FILL_LONG_SIDE
        && fill_scale <= MAX_SQUARE_FILL_UPSCALE
        && aspect_mismatch <= MAX_FILL_ASPECT_MISMATCH;

    if widescreen_fill || square_or_4_3_fill {
        return TheaterRenderPlan::SharpFill;
    }

    if tex_max >= HIGH_RES_EDITORIAL_LONG_SIDE {
        TheaterRenderPlan::EditorialSplit {
            max_scale: 1.12,
            ambient_strength: 0.20,
        }
    } else {
        TheaterRenderPlan::EditorialSplit {
            max_scale: 1.0,
            ambient_strength: 0.34,
        }
    }
}

fn fit_size_capped(bounds: Vec2, native: Vec2, max_scale: f32) -> Vec2 {
    let bw = bounds.x.max(1.0);
    let bh = bounds.y.max(1.0);
    if native.x <= 0.0 || native.y <= 0.0 {
        return fit_size_preserving_aspect(bounds, native);
    }
    let scale = (bw / native.x).min(bh / native.y).min(max_scale.max(0.1));
    Vec2::new((native.x * scale).max(1.0), (native.y * scale).max(1.0))
}

/// Computes the right-side editorial photo bounds for non-widescreen artist photos in Cinema mode.
pub(super) fn compute_editorial_split_rect(bg_rect: Rect, native: Vec2, max_scale: f32) -> Rect {
    let zone_left = bg_rect.left() + bg_rect.width() * 0.35;
    let zone = Rect::from_min_max(
        Pos2::new(zone_left, bg_rect.top() + 8.0),
        Pos2::new((bg_rect.right() - 8.0).max(zone_left + 80.0), (bg_rect.bottom() - 8.0).max(bg_rect.top() + 80.0)),
    );
    let fitted = fit_size_capped(zone.size(), native, max_scale);
    let x_slack = (zone.width() - fitted.x).max(0.0);
    let y_slack = (zone.height() - fitted.y).max(0.0);
    Rect::from_min_size(
        Pos2::new(zone.left() + x_slack * 0.65, zone.top() + y_slack * 0.34),
        fitted,
    )
}

/// Paints the fullscreen canvas, cover-color ambient wash, artist backdrop (Cinema) or calm
/// ambient blur (Focus / Lyrics), and smooth vignette + contrast scrims.
pub(super) fn paint_backdrop_and_atmosphere(
    ui: &mut egui::Ui,
    bg_rect: Rect,
    tokens: &ThemeTokens,
    mode: BackdropMode<'_>,
    glow_color: Color32,
) {
    ui.painter().rect_filled(bg_rect, 0.0, tokens.bg_canvas);

    let (has_photo_bg, is_cinema) = match &mode {
        BackdropMode::Cinema { cur, fallback, .. } => (cur.is_some() || fallback.is_some(), true),
        BackdropMode::Ambient { cur, fallback, .. } => (cur.is_some() || fallback.is_some(), false),
    };

    // Rich ambient color wash so Focus, Lyrics, and tracks without artist photos never sit on a flat black void.
    paint_ambient_color_wash(
        ui.painter(),
        bg_rect,
        glow_color,
        tokens.bg_canvas,
        if has_photo_bg && is_cinema { 0.35 } else { 0.85 },
    );

    match mode {
        BackdropMode::Cinema {
            cur,
            prev,
            crossfade_alpha,
            fallback,
            time_secs,
        } => {
            if let Some(c) = cur {
                if crossfade_alpha < 1.0
                    && let Some(p) = prev
                {
                    let prev_a = ((235.0 * (1.0 - crossfade_alpha)).round() as u8).max(1);
                    paint_cinema_slide(ui, bg_rect, p, time_secs, prev_a);
                }
                let cur_a = ((235.0 * crossfade_alpha).round() as u8).max(1);
                paint_cinema_slide(ui, bg_rect, c, time_secs, cur_a);
            } else if let Some(fb) = fallback {
                paint_ambient_only_texture(ui.painter(), bg_rect, fb, None, time_secs, 175, true);
            }
        }
        BackdropMode::Ambient {
            cur,
            prev,
            crossfade_alpha,
            fallback,
            time_secs,
            strength,
        } => {
            let max_a = (255.0 * strength.clamp(0.05, 0.7)).round() as u8;
            if let Some(c) = cur {
                if crossfade_alpha < 1.0
                    && let Some(p) = prev
                {
                    let prev_a = ((max_a as f32) * (1.0 - crossfade_alpha)).round() as u8;
                    if prev_a > 0 {
                        let bg = p.ambient.as_ref().unwrap_or(&p.tex);
                        paint_ambient_only_texture(
                            ui.painter(),
                            bg_rect,
                            bg,
                            Some(p.focus),
                            time_secs,
                            prev_a,
                            p.ambient.is_some(),
                        );
                    }
                }
                let cur_a = ((max_a as f32) * crossfade_alpha).round() as u8;
                if cur_a > 0 {
                    let bg = c.ambient.as_ref().unwrap_or(&c.tex);
                    paint_ambient_only_texture(
                        ui.painter(),
                        bg_rect,
                        bg,
                        Some(c.focus),
                        time_secs,
                        cur_a,
                        c.ambient.is_some(),
                    );
                }
            } else if let Some(fb) = fallback {
                paint_ambient_only_texture(ui.painter(), bg_rect, fb, None, time_secs, max_a, true);
            }
        }
    }

    paint_vignette_and_scrims(
        ui.painter(),
        bg_rect,
        tokens.bg_canvas,
        has_photo_bg,
        is_cinema,
    );
}

fn paint_cinema_slide(
    ui: &mut egui::Ui,
    bg_rect: Rect,
    slide: &TheaterSlide,
    time_secs: f64,
    alpha: u8,
) {
    let native = slide.tex.resolution_vec2();
    match classify_theater_render(bg_rect.size(), native, false) {
        TheaterRenderPlan::SharpFill => {
            let cover_uv = compute_ken_burns_uv_with_focus(
                bg_rect.size(),
                slide.tex.resolution(),
                time_secs,
                slide.focus[0],
                slide.focus[1],
            );
            ui.painter().image(
                slide.tex.id(),
                bg_rect,
                cover_uv,
                Color32::from_rgba_unmultiplied(255, 255, 255, alpha),
            );
        }
        TheaterRenderPlan::AmbientOnly => {
            let bg = slide.ambient.as_ref().unwrap_or(&slide.tex);
            paint_ambient_only_texture(
                ui.painter(),
                bg_rect,
                bg,
                Some(slide.focus),
                time_secs,
                alpha,
                slide.ambient.is_some(),
            );
        }
        TheaterRenderPlan::EditorialSplit {
            max_scale,
            ambient_strength,
        } => {
            paint_editorial_split(
                ui.painter(),
                bg_rect,
                slide,
                native,
                time_secs,
                alpha,
                max_scale,
                ambient_strength,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_editorial_split(
    painter: &egui::Painter,
    bg_rect: Rect,
    slide: &TheaterSlide,
    native: Vec2,
    time_secs: f64,
    alpha: u8,
    max_scale: f32,
    ambient_strength: f32,
) {
    let bg = slide.ambient.as_ref().unwrap_or(&slide.tex);
    let scale = if slide.ambient.is_some() {
        ambient_strength
    } else {
        ambient_strength * 0.55
    };
    let factor = if slide.ambient.is_some() { 0.65 } else { 0.34 };
    let ambient_a = ((alpha as f32) * scale * factor).round().clamp(10.0, 96.0) as u8;
    let bg_uv = compute_ken_burns_uv_with_focus(
        bg_rect.size(),
        bg.resolution(),
        time_secs,
        DEFAULT_ARTIST_FOCUS[0],
        DEFAULT_ARTIST_FOCUS[1],
    );
    painter.image(
        bg.id(),
        bg_rect,
        bg_uv,
        Color32::from_rgba_unmultiplied(255, 255, 255, ambient_a),
    );

    let dest = compute_editorial_split_rect(bg_rect, native, max_scale);
    let full_uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    let mesh = build_feathered_image_mesh(
        slide.tex.id(),
        dest,
        full_uv,
        alpha,
        0.32,
        0.08,
        0.08,
        0.18,
    );
    painter.add(Shape::mesh(mesh));
}

fn paint_ambient_only_texture(
    painter: &egui::Painter,
    bg_rect: Rect,
    tex: &TextureHandle,
    focus: Option<[f32; 2]>,
    time_secs: f64,
    alpha: u8,
    is_preblurred: bool,
) {
    let [fx, fy] = focus.unwrap_or(DEFAULT_ARTIST_FOCUS);
    let uv = compute_ken_burns_uv_with_focus(bg_rect.size(), tex.resolution(), time_secs, fx, fy);
    let ambient_a = if is_preblurred {
        ((alpha as f32) * 0.65).round().clamp(14.0, 170.0) as u8
    } else {
        ((alpha as f32) * 0.34).round().clamp(10.0, 95.0) as u8
    };
    painter.image(
        tex.id(),
        bg_rect,
        uv,
        Color32::from_rgba_unmultiplied(255, 255, 255, ambient_a),
    );
}

/// Builds a 4x4 vertex-interpolated textured mesh whose outer borders softly feather to alpha 0.
#[allow(clippy::too_many_arguments)]
pub(super) fn build_feathered_image_mesh(
    tex_id: TextureId,
    dest: Rect,
    uv: Rect,
    alpha: u8,
    left_frac: f32,
    right_frac: f32,
    top_frac: f32,
    bottom_frac: f32,
) -> Mesh {
    let mut mesh = Mesh::with_texture(tex_id);
    let lf = left_frac.clamp(0.0, 0.48);
    let rf = right_frac.clamp(0.0, 0.48);
    let tf = top_frac.clamp(0.0, 0.48);
    let bf = bottom_frac.clamp(0.0, 0.48);

    let x0 = dest.left();
    let x3 = dest.right().max(x0 + 1.0);
    let w = x3 - x0;
    let x1 = x0 + w * lf;
    let x2 = (x3 - w * rf).max(x1);

    let y0 = dest.top();
    let y3 = dest.bottom().max(y0 + 1.0);
    let h = y3 - y0;
    let y1 = y0 + h * tf;
    let y2 = (y3 - h * bf).max(y1);

    let xs = [x0, x1, x2, x3];
    let ys = [y0, y1, y2, y3];

    let col_edge = [lf > 0.001, false, false, rf > 0.001];
    let row_edge = [tf > 0.001, false, false, bf > 0.001];

    for (ri, &y) in ys.iter().enumerate() {
        let vy = ((y - y0) / h).clamp(0.0, 1.0);
        let v = uv.top() + uv.height() * vy;
        for (ci, &x) in xs.iter().enumerate() {
            let ux = ((x - x0) / w).clamp(0.0, 1.0);
            let u = uv.left() + uv.width() * ux;
            let a = if row_edge[ri] || col_edge[ci] { 0 } else { alpha };
            mesh.vertices.push(egui::epaint::Vertex {
                pos: Pos2::new(x, y),
                uv: Pos2::new(u, v),
                color: Color32::from_rgba_unmultiplied(255, 255, 255, a),
            });
        }
    }

    for row in 0..3_u32 {
        for col in 0..3_u32 {
            let i0 = row * 4 + col;
            let i1 = i0 + 1;
            let i2 = i0 + 4;
            let i3 = i2 + 1;
            mesh.indices.extend_from_slice(&[i0, i1, i2, i1, i3, i2]);
        }
    }
    mesh
}

fn paint_ambient_color_wash(
    painter: &egui::Painter,
    rect: Rect,
    glow: Color32,
    canvas: Color32,
    strength: f32,
) {
    let mut mesh = Mesh::default();
    let s = strength.clamp(0.0, 1.0);
    let mix = |t: f32| -> Color32 {
        let a = (t * s * 76.0).round().clamp(0.0, 90.0) as u8;
        let r = ((glow.r() as f32 * 0.78 + canvas.r() as f32 * 0.22)).round() as u8;
        let g = ((glow.g() as f32 * 0.78 + canvas.g() as f32 * 0.22)).round() as u8;
        let b = ((glow.b() as f32 * 0.78 + canvas.b() as f32 * 0.22)).round() as u8;
        Color32::from_rgba_unmultiplied(r, g, b, a)
    };

    let xs = [rect.left(), rect.left() + rect.width() * 0.35, rect.left() + rect.width() * 0.72, rect.right()];
    let ys = [rect.top(), rect.top() + rect.height() * 0.38, rect.top() + rect.height() * 0.74, rect.bottom()];
    let weights = [
        [0.42, 0.78, 0.56, 0.24],
        [0.64, 0.95, 0.72, 0.30],
        [0.48, 0.68, 0.45, 0.18],
        [0.14, 0.22, 0.14, 0.06],
    ];

    for (ri, &y) in ys.iter().enumerate() {
        for (ci, &x) in xs.iter().enumerate() {
            mesh.vertices.push(egui::epaint::Vertex {
                pos: Pos2::new(x, y),
                uv: egui::epaint::WHITE_UV,
                color: mix(weights[ri][ci]),
            });
        }
    }
    for row in 0..3_u32 {
        for col in 0..3_u32 {
            let i0 = row * 4 + col;
            let i1 = i0 + 1;
            let i2 = i0 + 4;
            let i3 = i2 + 1;
            mesh.indices.extend_from_slice(&[i0, i1, i2, i1, i3, i2]);
        }
    }
    painter.add(Shape::mesh(mesh));
}

fn paint_vignette_and_scrims(
    painter: &egui::Painter,
    bg_rect: Rect,
    canvas: Color32,
    has_photo_bg: bool,
    is_cinema: bool,
) {
    let base_tint = Color32::from_rgb(
        canvas.r().min(16),
        canvas.g().min(18),
        canvas.b().min(24),
    );
    let rgb = [base_tint.r(), base_tint.g(), base_tint.b()];

    let center_alpha: u8 = if !has_photo_bg {
        0
    } else if is_cinema {
        38
    } else {
        86
    };
    let edge_alpha: u8 = if has_photo_bg { 140 } else { 48 };
    let corner_alpha: u8 = if has_photo_bg { 196 } else { 72 };

    painter.add(Shape::mesh(build_vignette_mesh(
        bg_rect,
        rgb,
        center_alpha,
        edge_alpha,
        corner_alpha,
    )));

    // Bottom contrast scrim for HUD + lower-left typography
    let scrim_h = if is_cinema {
        (bg_rect.height() * 0.48).clamp(200.0, 440.0)
    } else {
        (bg_rect.height() * 0.36).clamp(150.0, 320.0)
    };
    let peak_bottom_alpha: u8 = if !has_photo_bg {
        118
    } else if is_cinema {
        224
    } else {
        196
    };
    painter.add(Shape::mesh(build_bottom_scrim_mesh(
        bg_rect,
        rgb,
        scrim_h,
        peak_bottom_alpha,
    )));

    // Subtle left-side scrim in Cinema mode so lower-left metadata stays legible over bright artist photos
    if is_cinema && has_photo_bg {
        let left_w = (bg_rect.width() * 0.56).clamp(260.0, 720.0);
        let mut mesh = Mesh::default();
        let x0 = bg_rect.left();
        let x1 = x0 + left_w * 0.48;
        let x2 = (x0 + left_w).min(bg_rect.right());
        let y0 = bg_rect.top() + bg_rect.height() * 0.32;
        let y1 = bg_rect.bottom();
        let stops = [(x0, 128_u8), (x1, 72_u8), (x2, 0_u8)];
        for &(x, a) in &stops {
            mesh.vertices.push(egui::epaint::Vertex {
                pos: Pos2::new(x, y0),
                uv: egui::epaint::WHITE_UV,
                color: Color32::from_rgba_unmultiplied(rgb[0], rgb[1], rgb[2], 0),
            });
            mesh.vertices.push(egui::epaint::Vertex {
                pos: Pos2::new(x, y1),
                uv: egui::epaint::WHITE_UV,
                color: Color32::from_rgba_unmultiplied(rgb[0], rgb[1], rgb[2], a),
            });
        }
        for col in 0..2_u32 {
            let i0 = col * 2;
            mesh.indices
                .extend_from_slice(&[i0, i0 + 2, i0 + 1, i0 + 2, i0 + 3, i0 + 1]);
        }
        painter.add(Shape::mesh(mesh));
    }
}

fn build_vignette_mesh(
    rect: Rect,
    rgb: [u8; 3],
    center_alpha: u8,
    edge_alpha: u8,
    corner_alpha: u8,
) -> Mesh {
    let mut mesh = Mesh::default();
    let [r, g, b] = rgb;
    let col = |a: u8| Color32::from_rgba_unmultiplied(r, g, b, a);
    let v = |x: f32, y: f32, a: u8| egui::epaint::Vertex {
        pos: Pos2::new(x, y),
        uv: egui::epaint::WHITE_UV,
        color: col(a),
    };

    let h_pad = (rect.width() * 0.16).clamp(32.0, 220.0).min(rect.width() * 0.45);
    let v_top_pad = (rect.height() * 0.14).clamp(24.0, 140.0).min(rect.height() * 0.4);
    let v_bot_pad = (rect.height() * 0.18).clamp(32.0, 170.0).min(rect.height() * 0.45);

    let xs = [rect.left(), rect.left() + h_pad, rect.right() - h_pad, rect.right()];
    let ys = [rect.top(), rect.top() + v_top_pad, rect.bottom() - v_bot_pad, rect.bottom()];

    let alphas = [
        [corner_alpha, edge_alpha, edge_alpha, corner_alpha],
        [edge_alpha, center_alpha, center_alpha, edge_alpha],
        [edge_alpha, center_alpha, center_alpha, edge_alpha],
        [corner_alpha, edge_alpha, edge_alpha, corner_alpha],
    ];

    for row in 0..4 {
        for col_i in 0..4 {
            mesh.vertices.push(v(xs[col_i], ys[row], alphas[row][col_i]));
        }
    }
    for row in 0..3_u32 {
        for col_i in 0..3_u32 {
            let i0 = row * 4 + col_i;
            let i1 = i0 + 1;
            let i2 = i0 + 4;
            let i3 = i2 + 1;
            mesh.indices.extend_from_slice(&[i0, i1, i2, i1, i3, i2]);
        }
    }
    mesh
}

fn build_bottom_scrim_mesh(rect: Rect, rgb: [u8; 3], scrim_h: f32, peak_alpha: u8) -> Mesh {
    let mut mesh = Mesh::default();
    let [r, g, b] = rgb;
    let col = |a: u8| Color32::from_rgba_unmultiplied(r, g, b, a);
    let v = |x: f32, y: f32, a: u8| egui::epaint::Vertex {
        pos: Pos2::new(x, y),
        uv: egui::epaint::WHITE_UV,
        color: col(a),
    };

    let y_top = (rect.bottom() - scrim_h).max(rect.top());
    let span = (rect.bottom() - y_top).max(1.0);
    let stops = [
        (y_top, 0_u8),
        (y_top + span * 0.35, ((peak_alpha as f32) * 0.22).round() as u8),
        (y_top + span * 0.72, ((peak_alpha as f32) * 0.65).round() as u8),
        (rect.bottom(), peak_alpha),
    ];
    for &(y, a) in &stops {
        mesh.vertices.push(v(rect.left(), y, a));
        mesh.vertices.push(v(rect.right(), y, a));
    }
    for row in 0..3_u32 {
        let i0 = row * 2;
        mesh.indices
            .extend_from_slice(&[i0, i0 + 1, i0 + 2, i0 + 1, i0 + 3, i0 + 2]);
    }
    mesh
}

/// Renders a soft multi-layered drop shadow beneath a floating cover card.
pub(super) fn paint_cover_drop_shadow(painter: &egui::Painter, cover_rect: Rect, corner_radius: f32) {
    let layers: [(f32, f32, u8); 3] = [
        (18.0, 12.0, 28),
        (10.0, 7.0, 42),
        (4.0, 3.0, 56),
    ];
    for (expand, y_off, alpha) in layers {
        let r = cover_rect
            .translate(Vec2::new(0.0, y_off))
            .expand(expand);
        painter.rect_filled(
            r,
            corner_radius + expand * 0.5,
            Color32::from_black_alpha(alpha),
        );
    }
}

/// Renders a subtle bottom-edge ambient spectrum wave using smoothed FFT bands.
pub(super) fn paint_bottom_spectrum_aura(
    painter: &egui::Painter,
    bg_rect: Rect,
    bands: &[f32; SPECTRUM_BANDS],
    accent: Color32,
) {
    let max_val = bands.iter().copied().fold(0.0_f32, f32::max);
    if max_val <= 0.004 || bg_rect.width() < 120.0 || bg_rect.height() < 120.0 {
        return;
    }

    let max_h = (bg_rect.height() * 0.115).clamp(44.0, 96.0);
    let n = SPECTRUM_BANDS;
    let dx = bg_rect.width() / (n.saturating_sub(1).max(1)) as f32;
    let base_y = bg_rect.max.y;

    let band_y = |i: usize| -> f32 {
        let v = bands[i].clamp(0.0, 1.0).powf(0.85);
        let pos = i as f32 / (n.saturating_sub(1).max(1)) as f32;
        let edge_taper = (pos * std::f32::consts::PI).sin().max(0.0).powf(0.35);
        base_y - v * max_h * edge_taper
    };

    for &(height_mul, alpha) in &[(1.25_f32, 16_u8), (0.85_f32, 26_u8)] {
        let fill = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), alpha);
        for i in 0..n.saturating_sub(1) {
            let x0 = bg_rect.min.x + i as f32 * dx;
            let x1 = bg_rect.min.x + (i + 1) as f32 * dx;
            let y0 = base_y - (base_y - band_y(i)) * height_mul;
            let y1 = base_y - (base_y - band_y(i + 1)) * height_mul;
            if y0 >= base_y - 0.05 && y1 >= base_y - 0.05 {
                continue;
            }
            painter.add(Shape::convex_polygon(
                vec![
                    Pos2::new(x0, base_y),
                    Pos2::new(x0, y0),
                    Pos2::new(x1, y1),
                    Pos2::new(x1, base_y),
                ],
                fill,
                Stroke::NONE,
            ));
        }
    }

    let mut line_pts = Vec::with_capacity(n);
    for i in 0..n {
        let x = bg_rect.min.x + i as f32 * dx;
        let y = base_y - (base_y - band_y(i)) * 0.85;
        line_pts.push(Pos2::new(x, y));
    }
    painter.add(Shape::line(
        line_pts,
        Stroke::new(
            1.25,
            Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 34),
        ),
    ));
}
