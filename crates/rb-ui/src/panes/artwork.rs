use crate::KassetteApp;
use crate::i18n::t;
use crate::panes::{PendingAction, pane_header_bar};
use crate::theme::ThemeTokens;
use crate::widgets::pane_pill_button;
use eframe::egui;
use egui::{RichText, Sense, Stroke, Vec2};
use rb_core::TrackId;

pub(crate) fn fit_size_preserving_aspect(bounds: Vec2, native: Vec2) -> Vec2 {
    let bw = bounds.x.max(1.0);
    let bh = bounds.y.max(1.0);
    if native.x <= 0.0 || native.y <= 0.0 {
        let side = bw.min(bh);
        return Vec2::splat(side);
    }
    let scale = (bw / native.x).min(bh / native.y);
    Vec2::new((native.x * scale).max(1.0), (native.y * scale).max(1.0))
}

pub(crate) fn resolve_artwork_target_tid(app: &KassetteApp) -> Option<TrackId> {
    let selected_tid = app
        .playlist
        .primary_row
        .and_then(|r| app.playlist.visible_track_ids.get(r).copied())
        .or(app.browser.selected_track_id);
    if app.artwork_follow_selection {
        selected_tid.or(app.playback.playing_track_id)
    } else {
        app.playback.playing_track_id.or(selected_tid)
    }
}

pub(crate) fn show_artwork(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    pane_header_bar(ui, action, tokens, None, |ui, _action| {
        let lbl = if app.artwork_follow_selection {
            t("artwork.follow_selection")
        } else {
            t("artwork.follow_playing")
        };
        if pane_pill_button(ui, lbl, app.artwork_follow_selection, tokens)
            .on_hover_text(t("artwork.follow_tip"))
            .clicked()
        {
            app.artwork_follow_selection = !app.artwork_follow_selection;
        }
        if pane_pill_button(ui, t("artwork.fullscreen"), app.artwork_fullscreen.open, tokens)
            .on_hover_text(t("artwork.fullscreen_tip"))
            .clicked()
        {
            app.artwork_fullscreen.open = true;
        }
    });

    ui.add_space(2.0);
    let art_top_y = ui.cursor().top();
    let target_tid = resolve_artwork_target_tid(app);
    let avail = ui.available_size();
    let prefer_full = app.artwork_fullscreen.open || avail.x.max(avail.y) > 170.0;
    let is_showing_playing = target_tid.is_some() && target_tid == app.playback.playing_track_id;
    let mpv_video = is_showing_playing
        .then(|| app.mpv.paint_stage_resources())
        .flatten();
    let (live_video, mpv_cb) = match mpv_video {
        Some((tid, sz, cb)) => (Some((tid, sz)), Some(cb)),
        None => (
            is_showing_playing
                .then(|| app.video_player.current_texture())
                .flatten(),
            None,
        ),
    };
    let tex_info = live_video.or_else(|| {
        target_tid.and_then(|tid| {
            app.get_track(tid).and_then(|t| {
                let mut cache = app.artwork_cache.borrow_mut();
                if prefer_full {
                    cache
                        .get_or_request_full_with_size(tid, &t.path)
                        .or_else(|| {
                            cache
                                .get_or_request_thumb_for_track(t)
                                .map(|(id, _)| (id, Vec2::splat(144.0)))
                        })
                } else {
                    cache
                        .get_or_request_thumb_for_track(t)
                        .map(|(id, _)| (id, Vec2::splat(144.0)))
                }
            })
        })
    });

    if let Some((tid, native_size)) = tex_info {
        const AURA_CLEARANCE: f32 = 10.0;
        let glow_enabled = app.appearance.theme.audio_reactive_glow && live_video.is_none();
        let bass_aura = if glow_enabled && is_showing_playing {
            app.visualizers.spectrum_visual.bass_energy.clamp(0.0, 1.0)
        } else {
            0.0
        };
        // Reserve clearance whenever glow is enabled (independent of instantaneous bass level)
        // so the cover image never pops in size and the aura never touches Follow/Fullscreen buttons.
        let pad = if glow_enabled { AURA_CLEARANCE * 2.0 } else { 0.0 };
        let bounds = Vec2::new((avail.x - pad).max(32.0), (avail.y - pad).max(32.0));
        let img_size = fit_size_preserving_aspect(bounds, native_size);
        if let Some(mut cb) = mpv_cb {
            cb.rect = egui::Rect::from_min_size(ui.clip_rect().min, Vec2::splat(1.0));
            ui.painter().add(cb);
        }
        let resp = ui
            .centered_and_justified(|ui| {
                ui.add(
                    egui::Image::new((tid, img_size))
                        .corner_radius(6.0)
                        .sense(Sense::click()),
                )
            })
            .inner
            .on_hover_text(t("artwork.double_click_tip"));
        if resp.double_clicked() {
            app.artwork_fullscreen.open = true;
        }
        if glow_enabled && is_showing_playing {
            let mut clip_rect = ui.clip_rect();
            clip_rect.min.y = clip_rect.min.y.max(art_top_y);
            let p = ui.painter_at(clip_rect);
            let r = resp.rect;
            if let Some((outer_rect, outer_stroke, inner_rect, inner_stroke)) =
                compute_cover_aura_strokes(r, bass_aura, tokens.accent)
            {
                if outer_stroke.width > 0.0 && outer_stroke.color.a() > 0 {
                    p.rect_stroke(outer_rect, 8.0, outer_stroke, egui::StrokeKind::Outside);
                }
                p.rect_stroke(inner_rect, 6.5, inner_stroke, egui::StrokeKind::Outside);
            }
        }
    } else {
        let resp = ui
            .centered_and_justified(|ui| {
                ui.add(
                    egui::Label::new(RichText::new(t("artwork.no_cover_art")).weak())
                        .sense(Sense::click()),
                )
            })
            .inner;
        if resp.double_clicked() {
            app.artwork_fullscreen.open = true;
        }
    }
}

fn compute_cover_aura_strokes(
    cover_rect: egui::Rect,
    bass_aura: f32,
    accent: egui::Color32,
) -> Option<(egui::Rect, Stroke, egui::Rect, Stroke)> {
    let b = bass_aura.clamp(0.0, 1.0);
    // Keep maximum outer expansion (4.0) + stroke (3.0) = 7.0 px strictly inside 10 px clearance.
    let outer_rect = cover_rect.expand(1.5 + b * 2.5);
    let outer_stroke = Stroke::new(1.5 + b * 1.5, accent.gamma_multiply(0.36 * b));
    let inner_rect = cover_rect.expand(0.5);
    let inner_stroke = Stroke::new(1.0 + 0.75 * b, accent.gamma_multiply(0.14 + 0.68 * b));
    Some((outer_rect, outer_stroke, inner_rect, inner_stroke))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reactive_cover_aura_stays_inside_clearance_and_scales_continuously() {
        let cover = egui::Rect::from_min_size(egui::pos2(20.0, 50.0), egui::vec2(180.0, 180.0));
        let clearance = cover.expand(10.0);

        let (o0, os0, _, is0) =
            compute_cover_aura_strokes(cover, 0.0, egui::Color32::from_rgb(80, 200, 140)).unwrap();
        let (o1, os1, _, is1) =
            compute_cover_aura_strokes(cover, 1.0, egui::Color32::from_rgb(80, 200, 140)).unwrap();

        assert_eq!(os0.color.a(), 0);
        assert!(os1.color.a() > 0);
        assert!(is1.color.a() > is0.color.a());
        assert!(o0.top() >= clearance.top() && o0.bottom() <= clearance.bottom());
        assert!(o1.top() - os1.width >= clearance.top());
        assert!(o1.bottom() + os1.width <= clearance.bottom());
        assert!(o1.left() - os1.width >= clearance.left());
        assert!(o1.right() + os1.width <= clearance.right());
    }

    #[test]
    fn fit_size_preserving_aspect_scales_without_distortion() {
        let wide = fit_size_preserving_aspect(Vec2::new(400.0, 400.0), Vec2::new(1920.0, 1080.0));
        assert!((wide.x - 400.0).abs() < 1e-3);
        assert!((wide.y - 225.0).abs() < 1e-3);

        let tall = fit_size_preserving_aspect(Vec2::new(800.0, 400.0), Vec2::new(600.0, 1200.0));
        assert!((tall.x - 200.0).abs() < 1e-3);
        assert!((tall.y - 400.0).abs() < 1e-3);

        let sq = fit_size_preserving_aspect(Vec2::new(500.0, 300.0), Vec2::new(1000.0, 1000.0));
        assert!((sq.x - 300.0).abs() < 1e-3);
        assert!((sq.y - 300.0).abs() < 1e-3);
    }
}
