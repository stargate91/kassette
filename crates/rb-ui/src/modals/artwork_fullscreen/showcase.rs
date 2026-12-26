use super::backdrop::paint_cover_drop_shadow;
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

/// Computes non-overlapping cover & typography bounds for Showcase mode.
pub(super) fn compute_showcase_layout(
    bg_rect: Rect,
    native_size: Vec2,
    bottom_clearance: f32,
) -> ShowcaseLayout {
    let min_side = bg_rect.width().min(bg_rect.height());
    let max_card_side = (min_side * 0.28).clamp(140.0, 265.0);
    let fitted = fit_size_preserving_aspect(Vec2::splat(max_card_side), native_size);
    let margin_x = (bg_rect.width() * 0.045).clamp(24.0, 64.0);
    let bottom_y = (bg_rect.max.y - bottom_clearance - 20.0).max(bg_rect.min.y + fitted.y + 56.0);

    let cover_rect = Rect::from_min_max(
        Pos2::new(bg_rect.min.x + margin_x, bottom_y - fitted.y),
        Pos2::new(bg_rect.min.x + margin_x + fitted.x, bottom_y),
    );

    let meta_gap = (bg_rect.width() * 0.022).clamp(18.0, 32.0);
    let meta_left = (cover_rect.right() + meta_gap).min(bg_rect.max.x - 160.0);
    let meta_right = (bg_rect.max.x - margin_x).max(meta_left + 120.0);
    let meta_max_w = (meta_right - meta_left).min(780.0);
    let meta_rect = Rect::from_min_max(
        Pos2::new(meta_left, cover_rect.top()),
        Pos2::new((meta_left + meta_max_w).min(bg_rect.max.x - 16.0), cover_rect.bottom()),
    );

    ShowcaseLayout {
        cover_rect,
        meta_rect,
    }
}

/// Computes cover frame rectangle for traditional Center mode.
pub(super) fn compute_center_art_rect(
    bg_rect: Rect,
    native_size: Vec2,
    bottom_clearance: f32,
) -> Rect {
    let area = Rect::from_min_max(
        Pos2::new(bg_rect.left() + 36.0, bg_rect.top() + 54.0),
        Pos2::new(
            bg_rect.right() - 36.0,
            (bg_rect.bottom() - bottom_clearance - 16.0).max(bg_rect.top() + 180.0),
        ),
    );
    let fitted = fit_size_preserving_aspect(area.size(), native_size);
    Rect::from_center_size(area.center(), fitted)
}

fn format_showcase_subtitle(meta: &DockTrackMeta, track: Option<&Track>) -> String {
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

/// Renders Cinema Showcase mode: floating lower-left cover card + clean typography.
/// Returns `true` if the user double-clicked the cover to exit.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_showcase_stage(
    ui: &mut egui::Ui,
    bg_rect: Rect,
    tokens: &ThemeTokens,
    tex_info: Option<(TextureId, Vec2)>,
    meta: Option<&DockTrackMeta>,
    track: Option<&Track>,
    bottom_clearance: f32,
) -> bool {
    let native = tex_info.map(|(_, sz)| sz).unwrap_or_else(|| Vec2::splat(200.0));
    let layout = compute_showcase_layout(bg_rect, native, bottom_clearance);
    let corner_r = 10.0;

    paint_cover_drop_shadow(ui.painter(), layout.cover_rect, corner_r);

    let mut double_clicked = false;
    let cover_resp = if let Some((tex_id, _)) = tex_info {
        let mut img_ui = ui.new_child(egui::UiBuilder::new().max_rect(layout.cover_rect));
        let resp = img_ui.add(
            egui::Image::new((tex_id, layout.cover_rect.size()))
                .corner_radius(corner_r)
                .sense(Sense::click()),
        );
        ui.painter().rect_stroke(
            layout.cover_rect,
            corner_r,
            Stroke::new(1.0, Color32::from_white_alpha(38)),
            egui::StrokeKind::Outside,
        );
        resp
    } else {
        let resp = ui.interact(
            layout.cover_rect,
            egui::Id::unique("showcase_art_placeholder"),
            Sense::click(),
        );
        let p = ui.painter_at(layout.cover_rect);
        p.rect_filled(layout.cover_rect, corner_r, tokens.bg_elevated);
        p.rect_stroke(
            layout.cover_rect,
            corner_r,
            Stroke::new(1.0, tokens.border_subtle),
            egui::StrokeKind::Inside,
        );
        paint_icon(
            &p,
            layout.cover_rect.shrink(layout.cover_rect.width() * 0.28),
            IconKind::Disc,
            tokens.text_muted,
        );
        resp
    };
    if cover_resp.double_clicked() {
        double_clicked = true;
    }

    // Right-hand spacious typography block anchored beside the lower corner of the cover
    let mut meta_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(layout.meta_rect)
            .layout(egui::Layout::bottom_up(egui::Align::LEFT)),
    );
    meta_ui.set_clip_rect(layout.meta_rect);
    meta_ui.spacing_mut().item_spacing.y = 6.0;

    if let Some(m) = meta {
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
            RichText::new(crate::i18n::t("player.nothing_playing"))
                .size(22.0)
                .strong()
                .color(tokens.text_muted),
        );
    }

    double_clicked
}

/// Renders traditional centered artwork mode with soft drop shadow.
/// Returns `true` if the user double-clicked the cover to exit.
pub(super) fn draw_center_stage(
    ui: &mut egui::Ui,
    bg_rect: Rect,
    tokens: &ThemeTokens,
    tex_info: Option<(TextureId, Vec2)>,
    bottom_clearance: f32,
) -> bool {
    let native = tex_info
        .map(|(_, sz)| sz)
        .unwrap_or_else(|| Vec2::splat(300.0));
    let art_rect = compute_center_art_rect(bg_rect, native, bottom_clearance);
    let corner_r = 10.0;

    paint_cover_drop_shadow(ui.painter(), art_rect, corner_r);

    let resp = if let Some((tex_id, _)) = tex_info {
        let mut art_ui = ui.new_child(egui::UiBuilder::new().max_rect(art_rect));
        let r = art_ui.add(
            egui::Image::new((tex_id, art_rect.size()))
                .corner_radius(corner_r)
                .sense(Sense::click()),
        );
        ui.painter().rect_stroke(
            art_rect,
            corner_r,
            Stroke::new(1.0, Color32::from_white_alpha(32)),
            egui::StrokeKind::Outside,
        );
        r
    } else {
        let r = ui.interact(
            art_rect,
            egui::Id::unique("fullscreen_art_placeholder"),
            Sense::click(),
        );
        let p = ui.painter_at(art_rect);
        p.rect_filled(art_rect, 12.0, tokens.bg_elevated);
        p.rect_stroke(
            art_rect,
            12.0,
            Stroke::new(1.0, tokens.border_subtle),
            egui::StrokeKind::Inside,
        );
        paint_icon(
            &p,
            art_rect.shrink(art_rect.width() * 0.28),
            IconKind::Disc,
            tokens.text_muted,
        );
        r
    };
    resp.double_clicked()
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
        // Subtle ambient cinema edge behind letterbox bars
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
