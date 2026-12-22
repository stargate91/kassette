use crate::KassetteApp;
use crate::theme::ThemeTokens;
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

pub(crate) fn show_artwork(app: &mut KassetteApp, tokens: ThemeTokens, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        let lbl = if app.artwork_follow_selection {
            "Follow: Selection"
        } else {
            "Follow: Playing"
        };
        if ui
            .small_button(lbl)
            .on_hover_text("Toggle whether artwork follows selected track or playing track")
            .clicked()
        {
            app.artwork_follow_selection = !app.artwork_follow_selection;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .small_button("Fullscreen")
                .on_hover_text("Expand cover art (or double-click image)")
                .clicked()
            {
                app.artwork_fullscreen = true;
            }
        });
    });

    let target_tid = resolve_artwork_target_tid(app);
    let avail = ui.available_size();
    let prefer_full = app.artwork_fullscreen || avail.x.max(avail.y) > 170.0;
    let tex_info = target_tid.and_then(|tid| {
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
    });

    if let Some((tid, native_size)) = tex_info {
        let is_showing_playing = target_tid.is_some() && target_tid == app.playback.playing_track_id;
        let bass_aura = if app.theme.audio_reactive_glow && is_showing_playing {
            app.visualizers.spectrum_visual.bass_energy
        } else {
            0.0
        };
        let pad = if bass_aura > 0.005 { 10.0 } else { 0.0 };
        let bounds = Vec2::new((avail.x - pad).max(32.0), (avail.y - pad).max(32.0));
        let img_size = fit_size_preserving_aspect(bounds, native_size);
        let resp = ui
            .centered_and_justified(|ui| {
                ui.add(
                    egui::Image::new((tid, img_size))
                        .corner_radius(6.0)
                        .sense(Sense::click()),
                )
            })
            .inner
            .on_hover_text("Double-click for fullscreen");
        if resp.double_clicked() {
            app.artwork_fullscreen = true;
        }
        if bass_aura > 0.005 {
            let p = ui.painter();
            let r = resp.rect;
            p.rect_stroke(
                r.expand(2.5 + bass_aura * 3.5),
                8.0,
                Stroke::new(3.0, tokens.accent.gamma_multiply(0.14 + 0.24 * bass_aura)),
                egui::StrokeKind::Outside,
            );
            p.rect_stroke(
                r.expand(0.5),
                6.5,
                Stroke::new(1.5, tokens.accent.gamma_multiply(0.32 + 0.48 * bass_aura)),
                egui::StrokeKind::Outside,
            );
        }
    } else {
        let resp = ui
            .centered_and_justified(|ui| {
                ui.add(
                    egui::Label::new(RichText::new("No Cover Art").weak()).sense(Sense::click()),
                )
            })
            .inner;
        if resp.double_clicked() {
            app.artwork_fullscreen = true;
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
