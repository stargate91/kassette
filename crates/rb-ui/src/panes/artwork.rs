use crate::RustbarApp;
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{RichText, Stroke, Vec2};

pub(crate) fn show_artwork(app: &mut RustbarApp, tokens: ThemeTokens, ui: &mut egui::Ui) {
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
    });

    let selected_tid = app
        .primary_row
        .and_then(|r| app.visible_track_ids.get(r).copied())
        .or(app.selected_library_track_id);
    let target_tid = if app.artwork_follow_selection {
        selected_tid.or(app.playback.playing_track_id)
    } else {
        app.playback.playing_track_id.or(selected_tid)
    };
    let tex_id = target_tid.and_then(|tid| {
        app.get_track(tid).and_then(|t| {
            app.artwork_cache
                .borrow_mut()
                .get_or_request_full(tid, &t.path)
        })
    });

    if let Some(tid) = tex_id {
        let is_showing_playing = target_tid.is_some() && target_tid == app.playback.playing_track_id;
        let bass_aura = if app.theme.audio_reactive_glow && is_showing_playing {
            app.spectrum_visual.bass_energy
        } else {
            0.0
        };
        let avail = ui.available_size();
        let pad = if bass_aura > 0.005 { 10.0 } else { 0.0 };
        let side = (avail.x.min(avail.y) - pad).max(32.0);
        let resp = ui
            .centered_and_justified(|ui| {
                ui.add(egui::Image::new((tid, Vec2::splat(side))).corner_radius(6.0))
            })
            .inner;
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
        ui.centered_and_justified(|ui| {
            ui.label(RichText::new("No Cover Art").weak());
        });
    }
}

