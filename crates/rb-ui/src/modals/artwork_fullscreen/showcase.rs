use super::backdrop::{paint_cover_ambient_glow, paint_cover_drop_shadow};
use crate::icons::{IconKind, paint_icon};
use crate::panes::artwork::fit_size_preserving_aspect;
use crate::player_bar::DockTrackMeta;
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

/// Formats a compact Hi-Fi audio quality badge (e.g. `FLAC · 24-bit / 96 kHz` or `MP3 · 320 kbps · 44.1 kHz`).
pub(super) fn format_audio_badge(track: &Track) -> Option<String> {
    let codec = track.audio.codec.trim();
    let mut parts: Vec<String> = Vec::with_capacity(3);
    if !codec.is_empty() {
        parts.push(codec.to_ascii_uppercase());
    }
    if let Some(bits) = track.audio.bit_depth {
        if track.audio.sample_rate > 0 {
            let khz = track.audio.sample_rate as f32 / 1000.0;
            if (khz.fract()).abs() < 0.01 {
                parts.push(format!("{bits}-bit / {:.0} kHz", khz));
            } else {
                parts.push(format!("{bits}-bit / {:.1} kHz", khz));
            }
        } else {
            parts.push(format!("{bits}-bit"));
        }
    } else {
        if let Some(kbps) = track.audio.bitrate_kbps
            && kbps > 0
        {
            parts.push(format!("{kbps} kbps"));
        }
        if track.audio.sample_rate > 0 {
            let khz = track.audio.sample_rate as f32 / 1000.0;
            if (khz.fract()).abs() < 0.01 {
                parts.push(format!("{:.0} kHz", khz));
            } else {
                parts.push(format!("{:.1} kHz", khz));
            }
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" · "))
    }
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
        let short_year = year.get(..4).filter(|s| s.chars().all(|c| c.is_ascii_digit())).unwrap_or(year);
        parts.push(short_year.to_string());
    }
    if parts.is_empty() {
        meta.sub.clone()
    } else {
        parts.join(" · ")
    }
}

/// Renders Cinema Showcase mode: floating lower-left cover card + spacious typography + audio pill.
/// Returns `true` if the user double-clicked the cover to exit.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_showcase_stage(
    ui: &mut egui::Ui,
    bg_rect: Rect,
    tokens: &ThemeTokens,
    tex_info: Option<(TextureId, Vec2)>,
    meta: Option<&DockTrackMeta>,
    track: Option<&Track>,
    glow_color: Color32,
    bass_aura: f32,
    bottom_clearance: f32,
) -> bool {
    let native = tex_info.map(|(_, sz)| sz).unwrap_or_else(|| Vec2::splat(200.0));
    let layout = compute_showcase_layout(bg_rect, native, bottom_clearance);
    let corner_r = 10.0;

    let painter = ui.painter();
    paint_cover_ambient_glow(painter, layout.cover_rect, corner_r, glow_color, bass_aura);
    paint_cover_drop_shadow(painter, layout.cover_rect, corner_r);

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

    // Right-hand spacious typography block aligned near the lower-center of the cover
    let mut meta_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(layout.meta_rect)
            .layout(egui::Layout::bottom_up(egui::Align::LEFT)),
    );
    meta_ui.set_clip_rect(layout.meta_rect);
    meta_ui.spacing_mut().item_spacing.y = 7.0;

    if let Some(badge) = track.and_then(format_audio_badge) {
        egui::Frame::new()
            .fill(Color32::from_rgba_unmultiplied(glow_color.r(), glow_color.g(), glow_color.b(), 26))
            .stroke(Stroke::new(
                1.0,
                Color32::from_rgba_unmultiplied(glow_color.r(), glow_color.g(), glow_color.b(), 90),
            ))
            .corner_radius(12.0)
            .inner_margin(egui::Margin::symmetric(10, 3))
            .show(&mut meta_ui, |ui| {
                ui.label(
                    RichText::new(badge)
                        .size(11.0)
                        .strong()
                        .color(Color32::from_rgb(
                            glow_color.r().saturating_add(55),
                            glow_color.g().saturating_add(55),
                            glow_color.b().saturating_add(55),
                        )),
                );
            });
    }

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
            RichText::new("Nothing playing")
                .size(22.0)
                .strong()
                .color(tokens.text_muted),
        );
    }

    double_clicked
}

/// Renders traditional centered artwork mode with enhanced ambient glow & drop shadow.
/// Returns `true` if the user double-clicked the cover to exit.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_center_stage(
    ui: &mut egui::Ui,
    bg_rect: Rect,
    tokens: &ThemeTokens,
    tex_info: Option<(TextureId, Vec2)>,
    glow_color: Color32,
    bass_aura: f32,
    bottom_clearance: f32,
) -> bool {
    let native = tex_info
        .map(|(_, sz)| sz)
        .unwrap_or_else(|| Vec2::splat(300.0));
    let art_rect = compute_center_art_rect(bg_rect, native, bottom_clearance);
    let corner_r = 10.0;

    let painter = ui.painter();
    paint_cover_ambient_glow(painter, art_rect, corner_r, glow_color, bass_aura);
    paint_cover_drop_shadow(painter, art_rect, corner_r);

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

