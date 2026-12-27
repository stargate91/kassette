use crate::KassetteApp;
use crate::i18n::t;
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{RichText, Sense, Vec2};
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
    app.playback.playing_track_id.or_else(|| {
        app.playlist
            .primary_row
            .and_then(|r| app.playlist.visible_track_ids.get(r).copied())
            .or(app.browser.selected_track_id)
    })
}

pub(crate) fn show_artwork(app: &mut KassetteApp, _tokens: ThemeTokens, ui: &mut egui::Ui) {
    let _art_top_y = ui.cursor().top();
    let target_tid = resolve_artwork_target_tid(app);
    let avail = ui.available_size();
    let prefer_full = app.artwork_fullscreen.open || avail.x.max(avail.y) > 170.0;
    let is_showing_playing = target_tid.is_some() && target_tid == app.playback.playing_track_id;
    let mpv_video = if is_showing_playing && !app.artwork_fullscreen.open {
        app.mpv.video_size().and_then(|vsz| {
            let disp = fit_size_preserving_aspect(avail, vsz);
            // Render at 2x physical pixels so GL_LINEAR samples cleanly without aliasing or high-res GPU stalls.
            let scale = ui.ctx().pixels_per_point() * 2.0;
            app.mpv.paint_stage_resources(Some([
                (disp.x * scale).round() as i32,
                (disp.y * scale).round() as i32,
            ]))
        })
    } else {
        None
    };
    let (live_video, mpv_cb) = match mpv_video {
        Some((tid, sz, cb)) => (Some((tid, sz)), Some(cb)),
        None => (None, None),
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
        let img_size = fit_size_preserving_aspect(avail, native_size);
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

#[cfg(test)]
mod tests {
    use super::*;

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
