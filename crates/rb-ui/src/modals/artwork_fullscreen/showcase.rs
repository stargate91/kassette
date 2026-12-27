use super::backdrop::paint_cover_drop_shadow;
use crate::i18n::t;
use crate::icons::{IconKind, paint_icon};
use crate::panes::artwork::fit_size_preserving_aspect;
use crate::player_bar::DockTrackMeta;
use crate::slideshow::compute_cover_uv_with_focus;
use crate::theme::ThemeTokens;
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, Stroke, TextureId, Vec2};
use rb_core::Track;

pub(super) struct ShowcaseLayout {
    pub(super) cover_rect: Rect,
    pub(super) meta_rect: Rect,
}

pub(super) struct FocusLayout {
    pub(super) cover_rect: Rect,
    pub(super) meta_rect: Rect,
}

pub(super) struct CoverVisual {
    pub(super) cur: Option<(TextureId, Vec2)>,
    pub(super) prev: Option<(TextureId, Vec2)>,
    pub(super) fade_alpha: f32,
}

impl CoverVisual {
    pub(super) fn native_size(&self, fallback: f32) -> Vec2 {
        self.cur
            .map(|(_, sz)| sz)
            .unwrap_or_else(|| Vec2::splat(fallback))
    }
}

/// Computes non-overlapping lower-left cover & typography bounds for Cinema mode.
pub(super) fn compute_showcase_layout(
    bg_rect: Rect,
    native_size: Vec2,
    bottom_reserve: f32,
) -> ShowcaseLayout {
    let min_side = bg_rect.width().min(bg_rect.height());
    let max_card_side = (min_side * 0.27).clamp(136.0, 250.0);
    let fitted = fit_size_preserving_aspect(Vec2::splat(max_card_side), native_size);
    let margin_x = (bg_rect.width() * 0.045).clamp(24.0, 64.0);
    let bottom_y = (bg_rect.max.y - bottom_reserve).max(bg_rect.min.y + fitted.y + 56.0);

    let cover_rect = Rect::from_min_max(
        Pos2::new(bg_rect.min.x + margin_x, bottom_y - fitted.y),
        Pos2::new(bg_rect.min.x + margin_x + fitted.x, bottom_y),
    );

    let meta_gap = (bg_rect.width() * 0.022).clamp(18.0, 32.0);
    let meta_left = (cover_rect.right() + meta_gap).min(bg_rect.max.x - 160.0);
    let meta_right = (bg_rect.max.x - margin_x).max(meta_left + 120.0);
    let meta_max_w = (meta_right - meta_left).min(720.0);
    let meta_rect = Rect::from_min_max(
        Pos2::new(meta_left, cover_rect.top()),
        Pos2::new((meta_left + meta_max_w).min(bg_rect.max.x - 16.0), cover_rect.bottom()),
    );

    ShowcaseLayout {
        cover_rect,
        meta_rect,
    }
}

/// Computes centered cover frame + metadata bounds underneath for Focus mode.
pub(super) fn compute_focus_layout(
    bg_rect: Rect,
    native_size: Vec2,
    bottom_reserve: f32,
) -> FocusLayout {
    let top_pad = 58.0;
    let meta_h = 84.0;
    let gap = 22.0;
    let side_pad = (bg_rect.width() * 0.08).clamp(32.0, 96.0);
    let usable_top = bg_rect.top() + top_pad;
    let usable_bottom = (bg_rect.bottom() - bottom_reserve).max(usable_top + 180.0);
    let max_cover_h = (usable_bottom - usable_top - meta_h - gap).max(120.0);
    let max_cover_w = (bg_rect.width() - side_pad * 2.0).max(120.0);
    let max_side = max_cover_h.min(max_cover_w).min(560.0);
    let fitted = fit_size_preserving_aspect(Vec2::splat(max_side), native_size);

    let group_h = fitted.y + gap + meta_h;
    let group_top = usable_top + ((usable_bottom - usable_top - group_h).max(0.0) * 0.44);
    let cover_rect = Rect::from_center_size(
        Pos2::new(bg_rect.center().x, group_top + fitted.y * 0.5),
        fitted,
    );
    let meta_w = (bg_rect.width() - side_pad * 2.0).clamp(240.0, 720.0);
    let meta_rect = Rect::from_min_size(
        Pos2::new(bg_rect.center().x - meta_w * 0.5, cover_rect.bottom() + gap),
        Vec2::new(meta_w, meta_h),
    );

    FocusLayout {
        cover_rect,
        meta_rect,
    }
}

pub(super) fn format_showcase_subtitle(meta: &DockTrackMeta, track: Option<&Track>) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(3);
    if !meta.artist.trim().is_empty() {
        parts.push(meta.artist.trim().to_string());
    }
    if !meta.album.trim().is_empty() {
        parts.push(meta.album.trim().to_string());
    }
    if let Some(year) = track
        .and_then(|t| t.tags.get_first("DATE"))
        .map(str::trim)
        .filter(|y| !y.is_empty())
    {
        let short_year = year
            .get(..4)
            .filter(|s| s.chars().all(|c| c.is_ascii_digit()))
            .unwrap_or(year);
        parts.push(short_year.to_string());
    }
    if parts.is_empty() {
        meta.sub.clone()
    } else {
        parts.join(" · ")
    }
}

pub(super) fn format_audio_spec(track: Option<&Track>) -> Option<String> {
    let t = track?;
    let mut parts: Vec<String> = Vec::with_capacity(3);
    let codec = t.audio.codec.trim();
    if !codec.is_empty() {
        parts.push(codec.to_ascii_uppercase());
    }
    if let Some(bits) = t.audio.bit_depth {
        parts.push(format!("{bits}-bit"));
    }
    if t.audio.sample_rate > 0 {
        let khz = t.audio.sample_rate as f32 / 1000.0;
        if (khz - khz.round()).abs() < 0.05 {
            parts.push(format!("{:.0} kHz", khz));
        } else {
            parts.push(format!("{:.1} kHz", khz));
        }
    } else if let Some(kbps) = t.audio.bitrate_kbps
        && kbps > 0
    {
        parts.push(format!("{kbps} kbps"));
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" · "))
    }
}

/// Renders a rounded album cover card with drop shadow, optional crossfade, and reactive aura.
/// Returns `true` if double-clicked.
pub(super) fn draw_cover_card(
    ui: &mut egui::Ui,
    rect: Rect,
    corner_r: f32,
    tokens: &ThemeTokens,
    cover: &CoverVisual,
    reactive_glow: Option<(Color32, f32)>,
    placeholder_salt: &str,
) -> bool {
    paint_cover_drop_shadow(ui.painter(), rect, corner_r);

    if let Some((glow_col, energy)) = reactive_glow
        && energy > 0.01
    {
        let e = energy.clamp(0.0, 1.0);
        ui.painter().rect_stroke(
            rect.expand(2.0 + e * 3.5),
            corner_r + 2.5,
            Stroke::new(1.5 + e * 1.5, glow_col.gamma_multiply(0.14 + 0.34 * e)),
            egui::StrokeKind::Outside,
        );
    }

    let resp = if let Some((tex_id, _)) = cover.cur {
        let alpha = cover.fade_alpha.clamp(0.0, 1.0);
        if alpha < 1.0
            && let Some((prev_id, _)) = cover.prev
        {
            let mut prev_ui = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            prev_ui.add(
                egui::Image::new((prev_id, rect.size()))
                    .corner_radius(corner_r)
                    .tint(Color32::from_white_alpha(((1.0 - alpha) * 255.0).round() as u8)),
            );
        }
        let mut img_ui = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        let r = img_ui.add(
            egui::Image::new((tex_id, rect.size()))
                .corner_radius(corner_r)
                .tint(Color32::from_white_alpha((alpha * 255.0).round() as u8))
                .sense(Sense::click()),
        );
        ui.painter().rect_stroke(
            rect,
            corner_r,
            Stroke::new(1.0, Color32::from_white_alpha(38)),
            egui::StrokeKind::Outside,
        );
        r
    } else {
        let r = ui.interact(rect, egui::Id::unique(placeholder_salt), Sense::click());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, corner_r, tokens.bg_elevated);
        p.rect_stroke(
            rect,
            corner_r,
            Stroke::new(1.0, tokens.border_subtle),
            egui::StrokeKind::Inside,
        );
        paint_icon(
            &p,
            rect.shrink(rect.width() * 0.28),
            IconKind::Disc,
            tokens.text_muted,
        );
        r
    };
    resp.double_clicked()
}

/// Renders Cinema mode: floating lower-left cover card + clean editorial typography.
/// Returns `true` if the user double-clicked the cover to exit.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_cinema_stage(
    ui: &mut egui::Ui,
    bg_rect: Rect,
    tokens: &ThemeTokens,
    cover: &CoverVisual,
    meta: Option<&DockTrackMeta>,
    track: Option<&Track>,
    bottom_reserve: f32,
) -> bool {
    let layout = compute_showcase_layout(bg_rect, cover.native_size(200.0), bottom_reserve);
    let double_clicked = draw_cover_card(
        ui,
        layout.cover_rect,
        10.0,
        tokens,
        cover,
        None,
        "cinema_art_placeholder",
    );

    let mut meta_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(layout.meta_rect)
            .layout(egui::Layout::bottom_up(egui::Align::LEFT)),
    );
    meta_ui.set_clip_rect(layout.meta_rect);
    meta_ui.spacing_mut().item_spacing.y = 5.0;

    if let Some(m) = meta {
        if let Some(spec) = format_audio_spec(track) {
            meta_ui.add(
                egui::Label::new(
                    RichText::new(spec)
                        .monospace()
                        .size(11.0)
                        .color(Color32::from_rgba_unmultiplied(200, 210, 226, 165)),
                )
                .truncate(),
            );
        }

        let sub = format_showcase_subtitle(m, track);
        if !sub.is_empty() {
            let sub_size = (bg_rect.width() * 0.0115).clamp(13.5, 17.0);
            meta_ui.add(
                egui::Label::new(
                    RichText::new(sub)
                        .size(sub_size)
                        .color(Color32::from_rgba_unmultiplied(228, 232, 240, 215)),
                )
                .truncate(),
            );
        }

        let title_size = (bg_rect.width() * 0.021).clamp(22.0, 32.0);
        meta_ui.add(
            egui::Label::new(
                RichText::new(m.title.as_str())
                    .size(title_size)
                    .strong()
                    .color(Color32::from_rgb(248, 250, 252)),
            )
            .truncate(),
        );
    } else {
        meta_ui.label(
            RichText::new(t("player.nothing_playing"))
                .size(22.0)
                .strong()
                .color(tokens.text_muted),
        );
    }

    double_clicked
}

/// Renders Focus mode: large centered album cover + clean centered metadata underneath.
/// Returns `true` if the user double-clicked the cover to exit.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_focus_stage(
    ui: &mut egui::Ui,
    bg_rect: Rect,
    tokens: &ThemeTokens,
    cover: &CoverVisual,
    meta: Option<&DockTrackMeta>,
    track: Option<&Track>,
    reactive_glow: Option<(Color32, f32)>,
    bottom_reserve: f32,
) -> bool {
    let layout = compute_focus_layout(bg_rect, cover.native_size(320.0), bottom_reserve);
    let double_clicked = draw_cover_card(
        ui,
        layout.cover_rect,
        12.0,
        tokens,
        cover,
        reactive_glow,
        "focus_art_placeholder",
    );

    let mut meta_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(layout.meta_rect)
            .layout(egui::Layout::top_down(egui::Align::Center)),
    );
    meta_ui.set_clip_rect(layout.meta_rect);
    meta_ui.spacing_mut().item_spacing.y = 4.0;

    if let Some(m) = meta {
        let title_size = (bg_rect.width() * 0.017).clamp(19.0, 26.0);
        meta_ui.add(
            egui::Label::new(
                RichText::new(m.title.as_str())
                    .size(title_size)
                    .strong()
                    .color(Color32::from_rgb(248, 250, 252)),
            )
            .truncate(),
        );
        let sub = format_showcase_subtitle(m, track);
        if !sub.is_empty() {
            let sub_size = (bg_rect.width() * 0.0105).clamp(13.0, 15.5);
            meta_ui.add(
                egui::Label::new(
                    RichText::new(sub)
                        .size(sub_size)
                        .color(Color32::from_rgba_unmultiplied(216, 222, 234, 200)),
                )
                .truncate(),
            );
        }
        if let Some(spec) = format_audio_spec(track) {
            meta_ui.add(
                egui::Label::new(
                    RichText::new(spec)
                        .monospace()
                        .size(11.0)
                        .color(Color32::from_rgba_unmultiplied(186, 196, 214, 155)),
                )
                .truncate(),
            );
        }
    } else {
        meta_ui.label(
            RichText::new(t("player.nothing_playing"))
                .size(20.0)
                .strong()
                .color(tokens.text_muted),
        );
    }

    double_clicked
}

/// Computes full-viewport aspect-preserving stage rectangle for Cinema Video mode.
pub(super) fn compute_video_stage_rect(bg_rect: Rect, native_size: Vec2) -> Rect {
    let fitted = fit_size_preserving_aspect(bg_rect.size(), native_size);
    Rect::from_center_size(bg_rect.center(), fitted)
}

/// Renders dedicated full-viewport Cinema Video mode (uncropped Fit with soft ambient letterbox
/// glow, or centered full-bleed Fill).
pub(super) fn draw_video_stage(
    ui: &mut egui::Ui,
    bg_rect: Rect,
    tex_id: TextureId,
    native_size: Vec2,
    fill_crop: bool,
) {
    let painter = ui.painter();
    painter.rect_filled(bg_rect, 0.0, Color32::from_rgb(8, 9, 12));

    let full_uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    let cover_uv = compute_cover_uv_with_focus(
        bg_rect.size(),
        [native_size.x.max(1.0) as usize, native_size.y.max(1.0) as usize],
        0.5,
        0.5,
    );
    if fill_crop {
        painter.image(tex_id, bg_rect, cover_uv, Color32::WHITE);
    } else {
        painter.image(
            tex_id,
            bg_rect,
            cover_uv,
            Color32::from_rgba_unmultiplied(255, 255, 255, 26),
        );
        let stage_rect = compute_video_stage_rect(bg_rect, native_size);
        painter.rect_filled(stage_rect.expand(4.0), 0.0, Color32::from_black_alpha(150));
        painter.image(tex_id, stage_rect, full_uv, Color32::WHITE);
    }
}
