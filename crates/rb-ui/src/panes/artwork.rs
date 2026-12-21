use crate::RustbarApp;
use crate::panes::PendingAction;
use eframe::egui;
use egui::{RichText, Vec2};

pub(crate) fn show_artwork(
    app: &mut RustbarApp,
    action: &mut PendingAction,
    ui: &mut egui::Ui,
) {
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
                .small_button("Tags")
                .on_hover_text("Edit tags for the current selection (Alt+Enter)")
                .clicked()
            {
                action.open_properties = Some(None);
            }
        });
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
        let avail = ui.available_size();
        let side = avail.x.min(avail.y).max(32.0);
        ui.centered_and_justified(|ui| {
            ui.add(egui::Image::new((tid, Vec2::splat(side))).corner_radius(6.0));
        });
    } else {
        ui.centered_and_justified(|ui| {
            ui.label(RichText::new("No Cover Art").weak());
        });
    }
}

