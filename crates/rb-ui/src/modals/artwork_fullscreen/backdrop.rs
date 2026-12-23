use crate::slideshow::compute_ken_burns_uv;
use crate::theme::ThemeTokens;
use eframe::egui::{self, Color32, Pos2, Rect, Shape, Stroke, TextureHandle, Vec2};
use rb_audio::SPECTRUM_BANDS;

/// Paints the fullscreen canvas, optional Ken Burns artist slideshow crossfade,
/// multi-stop edge vignette, and bottom contrast scrim.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_backdrop_and_atmosphere(
    ui: &egui::Ui,
    bg_rect: Rect,
    tokens: &ThemeTokens,
    has_theater_bg: bool,
    theater_cur: Option<&TextureHandle>,
    theater_prev: Option<&TextureHandle>,
    theater_alpha: f32,
    theater_fallback: Option<&TextureHandle>,
    time_secs: f64,
    is_showcase: bool,
) {
    let painter = ui.painter();
    let solid_alpha = if has_theater_bg { 255 } else { 244 };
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
        if let Some(cur) = theater_cur {
            if theater_alpha < 1.0
                && let Some(prev) = theater_prev
            {
                let prev_a = ((235.0 * (1.0 - theater_alpha)).round() as u8).max(1);
                let prev_uv = compute_ken_burns_uv(bg_rect.size(), prev.resolution(), time_secs);
                painter.image(
                    prev.id(),
                    bg_rect,
                    prev_uv,
                    Color32::from_rgba_unmultiplied(255, 255, 255, prev_a),
                );
            }
            let cur_a = ((235.0 * theater_alpha).round() as u8).max(1);
            let cur_uv = compute_ken_burns_uv(bg_rect.size(), cur.resolution(), time_secs);
            painter.image(
                cur.id(),
                bg_rect,
                cur_uv,
                Color32::from_rgba_unmultiplied(255, 255, 255, cur_a),
            );
        } else if let Some(fb) = theater_fallback {
            let fb_uv = compute_ken_burns_uv(bg_rect.size(), fb.resolution(), time_secs);
            painter.image(
                fb.id(),
                bg_rect,
                fb_uv,
                Color32::from_rgba_unmultiplied(255, 255, 255, 200),
            );
        }
    }

    paint_vignette_and_bottom_scrim(painter, bg_rect, tokens.bg_canvas, has_theater_bg, is_showcase);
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

    // Subtle overall film tint so bright backdrops never blow out highlights
    let center_alpha = if !has_theater_bg {
        0
    } else if is_showcase {
        54
    } else {
        86
    };
    if center_alpha > 0 {
        painter.rect_filled(bg_rect, 0.0, Color32::from_rgba_unmultiplied(r, g, b, center_alpha));
    }

    // Feathered edge vignette around all four sides
    let edge_steps = 5_usize;
    let max_edge_alpha = if has_theater_bg { 95.0 } else { 65.0 };
    let v_depth = (bg_rect.height() * 0.22).clamp(48.0, 180.0);
    let h_depth = (bg_rect.width() * 0.14).clamp(40.0, 160.0);
    for i in 0..edge_steps {
        let frac = 1.0 - (i as f32 / edge_steps as f32);
        let a = (max_edge_alpha * frac * frac / (edge_steps as f32 * 0.48)).clamp(2.0, 48.0) as u8;
        let col = Color32::from_rgba_unmultiplied(r, g, b, a);
        let band_v = v_depth * ((i + 1) as f32 / edge_steps as f32);
        let band_h = h_depth * ((i + 1) as f32 / edge_steps as f32);

        // Top vignette band
        painter.rect_filled(
            Rect::from_min_max(bg_rect.min, Pos2::new(bg_rect.max.x, (bg_rect.min.y + band_v * 0.55).min(bg_rect.max.y))),
            0.0,
            col,
        );
        // Left & right vignette bands
        painter.rect_filled(
            Rect::from_min_max(bg_rect.min, Pos2::new((bg_rect.min.x + band_h).min(bg_rect.max.x), bg_rect.max.y)),
            0.0,
            col,
        );
        painter.rect_filled(
            Rect::from_min_max(Pos2::new((bg_rect.max.x - band_h).max(bg_rect.min.x), bg_rect.min.y), bg_rect.max),
            0.0,
            col,
        );
    }

    // Bottom contrast gradient scrim for crisp borderless typography & lyrics
    let scrim_h = if is_showcase {
        (bg_rect.height() * 0.46).clamp(180.0, 420.0)
    } else {
        (bg_rect.height() * 0.34).clamp(140.0, 310.0)
    };
    let scrim_top = (bg_rect.max.y - scrim_h).max(bg_rect.min.y);
    let strips = 14_usize;
    let strip_h = (bg_rect.max.y - scrim_top) / strips as f32;
    let peak_bottom_alpha = if is_showcase { 208.0 } else { 188.0 };
    let mut prev_a = 0.0_f32;
    for i in 1..=strips {
        let t = i as f32 / strips as f32;
        let eased = t * t * (3.0 - 2.0 * t);
        let target_a = peak_bottom_alpha * eased;
        let slice_a = (target_a - prev_a).clamp(1.0, 255.0);
        prev_a = target_a;
        let y0 = scrim_top + (i - 1) as f32 * strip_h;
        let rect = Rect::from_min_max(
            Pos2::new(bg_rect.min.x, y0),
            Pos2::new(bg_rect.max.x, bg_rect.max.y),
        );
        painter.rect_filled(
            rect,
            0.0,
            Color32::from_rgba_unmultiplied(r, g, b, slice_a.round() as u8),
        );
    }
}

/// Renders a multi-ring radial ambient glow behind the cover card tinted with the cover's accent color.
pub(super) fn paint_cover_ambient_glow(
    painter: &egui::Painter,
    cover_rect: Rect,
    corner_radius: f32,
    glow_color: Color32,
    bass_energy: f32,
) {
    let bass = bass_energy.clamp(0.0, 1.0);
    let scale = (cover_rect.width().min(cover_rect.height()) * 0.14).clamp(16.0, 42.0);
    let rings: [(f32, f32); 4] = [
        (scale * (1.85 + bass * 0.65), 0.045 + bass * 0.055),
        (scale * (1.20 + bass * 0.45), 0.075 + bass * 0.085),
        (scale * (0.65 + bass * 0.28), 0.115 + bass * 0.120),
        (4.0 + bass * 6.0, 0.200 + bass * 0.200),
    ];

    for (expand, alpha_frac) in rings {
        let a = (alpha_frac * 255.0).round().clamp(2.0, 160.0) as u8;
        let ring_rect = cover_rect.expand(expand);
        let ring_radius = corner_radius + expand * 0.65;
        painter.rect_filled(
            ring_rect,
            ring_radius,
            Color32::from_rgba_unmultiplied(glow_color.r(), glow_color.g(), glow_color.b(), a),
        );
    }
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

