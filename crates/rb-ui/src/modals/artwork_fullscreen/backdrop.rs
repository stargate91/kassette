use super::TheaterFitMode;
use crate::image_focus::DEFAULT_ARTIST_FOCUS;
use crate::panes::artwork::fit_size_preserving_aspect;
use crate::slideshow::compute_ken_burns_uv_with_focus;
use crate::theme::ThemeTokens;
use eframe::egui::{self, Color32, Mesh, Pos2, Rect, Shape, Stroke, TextureHandle, Vec2};
use rb_audio::SPECTRUM_BANDS;

const MAX_FILL_UPSCALE: f32 = 1.75;
const MAX_FILL_ASPECT_MISMATCH: f32 = 1.95;
const MIN_SHARP_FILL_LONG_SIDE: f32 = 900.0;
const MIN_FRAMED_CARD_LONG_SIDE: f32 = 320.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum TheaterRenderPlan {
    /// Image has enough resolution & compatible X/Y aspect ratio to fill the viewport cleanly.
    SharpFill,
    /// Image renders sharp with preserved aspect ratio (capped at `max_scale` above native pixels)
    /// over a dimmed ambient Ken Burns backdrop so low-res or mismatched-ratio art never pixelates.
    FramedFit { max_scale: f32 },
    /// Image is too small (or already pre-blurred fallback) for sharp presentation;
    /// render solely as a soft atmospheric ambient background.
    AmbientOnly,
}

pub(super) fn classify_theater_render(
    viewport_size: Vec2,
    tex_size: Vec2,
    fit_mode: TheaterFitMode,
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

    if tex_max < MIN_FRAMED_CARD_LONG_SIDE {
        return TheaterRenderPlan::AmbientOnly;
    }

    let framed_cap = if tex_max >= 1200.0 {
        1.35
    } else if tex_max >= 700.0 {
        1.22
    } else {
        1.08
    };

    if fit_mode == TheaterFitMode::Fit {
        return TheaterRenderPlan::FramedFit {
            max_scale: framed_cap,
        };
    }

    let fill_scale = (vw / tw).max(vh / th);
    let viewport_aspect = vw / vh;
    let img_aspect = tw / th;
    let aspect_mismatch = (viewport_aspect / img_aspect).max(img_aspect / viewport_aspect);

    if tex_max >= MIN_SHARP_FILL_LONG_SIDE
        && fill_scale <= MAX_FILL_UPSCALE
        && aspect_mismatch <= MAX_FILL_ASPECT_MISMATCH
    {
        TheaterRenderPlan::SharpFill
    } else {
        TheaterRenderPlan::FramedFit {
            max_scale: framed_cap,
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

/// Paints the fullscreen canvas, resolution/aspect-aware Ken Burns artist slideshow crossfade,
/// and smooth hardware-interpolated vignette + bottom scrim.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_backdrop_and_atmosphere(
    ui: &egui::Ui,
    bg_rect: Rect,
    tokens: &ThemeTokens,
    has_theater_bg: bool,
    fit_mode: TheaterFitMode,
    theater_cur: Option<&(TextureHandle, [f32; 2])>,
    theater_prev: Option<&(TextureHandle, [f32; 2])>,
    theater_alpha: f32,
    theater_fallback: Option<&TextureHandle>,
    time_secs: f64,
    is_showcase: bool,
    bottom_clearance: f32,
) {
    let painter = ui.painter();
    let solid_alpha = if has_theater_bg { 255 } else { 240 };
    painter.rect_filled(
        bg_rect,
        0.0,
        Color32::from_rgba_unmultiplied(
            tokens.bg_canvas.r(),
            tokens.bg_canvas.g(),
            tokens.bg_canvas.b(),
            solid_alpha,
        ),
    );

    if has_theater_bg {
        if let Some((cur, cur_focus)) = theater_cur {
            if theater_alpha < 1.0
                && let Some((prev, prev_focus)) = theater_prev
            {
                let prev_a = ((235.0 * (1.0 - theater_alpha)).round() as u8).max(1);
                paint_theater_texture(
                    painter,
                    bg_rect,
                    prev,
                    *prev_focus,
                    time_secs,
                    fit_mode,
                    prev_a,
                    is_showcase,
                    bottom_clearance,
                    false,
                );
            }
            let cur_a = ((235.0 * theater_alpha).round() as u8).max(1);
            paint_theater_texture(
                painter,
                bg_rect,
                cur,
                *cur_focus,
                time_secs,
                fit_mode,
                cur_a,
                is_showcase,
                bottom_clearance,
                false,
            );
        } else if let Some(fb) = theater_fallback {
            paint_theater_texture(
                painter,
                bg_rect,
                fb,
                DEFAULT_ARTIST_FOCUS,
                time_secs,
                fit_mode,
                200,
                is_showcase,
                bottom_clearance,
                true,
            );
        }
    }

    paint_vignette_and_bottom_scrim(painter, bg_rect, tokens.bg_canvas, has_theater_bg, is_showcase);
}

#[allow(clippy::too_many_arguments)]
fn paint_theater_texture(
    painter: &egui::Painter,
    bg_rect: Rect,
    tex: &TextureHandle,
    focus: [f32; 2],
    time_secs: f64,
    fit_mode: TheaterFitMode,
    alpha: u8,
    is_showcase: bool,
    bottom_clearance: f32,
    is_blurred_fallback: bool,
) {
    let cover_uv = compute_ken_burns_uv_with_focus(
        bg_rect.size(),
        tex.resolution(),
        time_secs,
        focus[0],
        focus[1],
    );
    let native = tex.resolution_vec2();
    match classify_theater_render(bg_rect.size(), native, fit_mode, is_blurred_fallback) {
        TheaterRenderPlan::SharpFill => {
            painter.image(
                tex.id(),
                bg_rect,
                cover_uv,
                Color32::from_rgba_unmultiplied(255, 255, 255, alpha),
            );
        }
        TheaterRenderPlan::AmbientOnly => {
            let ambient_a = ((alpha as f32) * 0.42).round().clamp(16.0, 120.0) as u8;
            painter.image(
                tex.id(),
                bg_rect,
                cover_uv,
                Color32::from_rgba_unmultiplied(255, 255, 255, ambient_a),
            );
        }
        TheaterRenderPlan::FramedFit { max_scale } => {
            // Soft ambient cover fill behind a crisp upscale-capped photo frame.
            let ambient_a = ((alpha as f32) * 0.28).round().clamp(8.0, 90.0) as u8;
            painter.image(
                tex.id(),
                bg_rect,
                cover_uv,
                Color32::from_rgba_unmultiplied(255, 255, 255, ambient_a),
            );

            let reserve_bottom = bottom_clearance + if is_showcase { 168.0 } else { 20.0 };
            let usable = Rect::from_min_max(
                Pos2::new(bg_rect.left() + 32.0, bg_rect.top() + 52.0),
                Pos2::new(
                    (bg_rect.right() - 32.0).max(bg_rect.left() + 120.0),
                    (bg_rect.bottom() - reserve_bottom).max(bg_rect.top() + 180.0),
                ),
            );
            let fitted = fit_size_capped(usable.size(), native, max_scale);
            let top_slack = (usable.height() - fitted.y).max(0.0);
            let left_slack = (usable.width() - fitted.x).max(0.0);
            let dest = Rect::from_min_size(
                Pos2::new(
                    usable.min.x + left_slack * 0.5,
                    usable.min.y + top_slack * 0.32,
                ),
                fitted,
            );
            painter.rect_filled(dest.expand(10.0), 10.0, Color32::from_black_alpha(72));
            painter.image(
                tex.id(),
                dest,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::from_rgba_unmultiplied(255, 255, 255, alpha),
            );
            painter.rect_stroke(
                dest,
                2.0,
                Stroke::new(1.0, Color32::from_white_alpha(28)),
                egui::StrokeKind::Outside,
            );
        }
    }
}

fn paint_vignette_and_bottom_scrim(
    painter: &egui::Painter,
    bg_rect: Rect,
    canvas: Color32,
    has_theater_bg: bool,
    is_showcase: bool,
) {
    let base_tint = Color32::from_rgb(
        canvas.r().min(18),
        canvas.g().min(20),
        canvas.b().min(26),
    );
    let r = base_tint.r();
    let g = base_tint.g();
    let b = base_tint.b();

    let center_alpha: u8 = if !has_theater_bg {
        0
    } else if is_showcase {
        48
    } else {
        80
    };
    let edge_alpha: u8 = if has_theater_bg { 145 } else { 36 };
    let corner_alpha: u8 = if has_theater_bg { 195 } else { 52 };

    painter.add(Shape::mesh(build_vignette_mesh(
        bg_rect,
        [r, g, b],
        center_alpha,
        edge_alpha,
        corner_alpha,
    )));

    let scrim_h = if is_showcase {
        (bg_rect.height() * 0.44).clamp(180.0, 400.0)
    } else {
        (bg_rect.height() * 0.34).clamp(140.0, 300.0)
    };
    let peak_bottom_alpha: u8 = if !has_theater_bg {
        96
    } else if is_showcase {
        216
    } else {
        192
    };
    painter.add(Shape::mesh(build_bottom_scrim_mesh(
        bg_rect,
        [r, g, b],
        scrim_h,
        peak_bottom_alpha,
    )));
}

/// Builds a smooth 4x4 vertex-interpolated perimeter vignette mesh (zero rectangular step banding).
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

/// Builds a multi-stop smooth vertex-interpolated bottom contrast gradient mesh.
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
        // Gentle edge taper so the wave melts cleanly into screen borders
        let pos = i as f32 / (n.saturating_sub(1).max(1)) as f32;
        let edge_taper = (pos * std::f32::consts::PI).sin().powf(0.35);
        base_y - v * max_h * edge_taper
    };

    // Soft tall ambient mist wave + tighter core wave (convex baseline quads per segment)
    for &(height_mul, alpha) in &[(1.25_f32, 16_u8), (0.85_f32, 26_u8)] {
        let fill = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), alpha);
        for i in 0..n.saturating_sub(1) {
            let x0 = bg_rect.min.x + i as f32 * dx;
            let x1 = bg_rect.min.x + (i + 1) as f32 * dx;
            let y0 = base_y - (base_y - band_y(i)) * height_mul;
            let y1 = base_y - (base_y - band_y(i + 1)) * height_mul;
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

    // Hairline crest highlight along the smoothed wave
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
