use crate::RustbarApp;
use crate::icons::{IconKind, icon_button};
use crate::panes::PendingAction;
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{RichText, Vec2};
use rb_core::format_duration_ms;

pub(crate) fn show_queue_pane(
    app: &RustbarApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    ui.horizontal(|ui| {
        ui.strong(format!("Playback Queue ({})", app.playback.queue.len()));
        if ui
            .add_enabled(!app.playback.queue.is_empty(), egui::Button::new("Flush"))
            .clicked()
        {
            action.queue_flush = true;
        }
    });
    ui.separator();

    if app.playback.queue.is_empty() {
        ui.label(
            RichText::new("Queue is empty. Right-click tracks -> Add to Playback Queue.")
                .weak(),
        );
        return;
    }

    egui::ScrollArea::vertical().show(ui, |ui| {
        let len = app.playback.queue.len();
        for (idx, &tid) in app.playback.queue.iter().enumerate() {
            let Some(t) = app.get_track(tid) else {
                continue;
            };
            let title = rb_titlefmt::resolve_field("title", t).text;
            let artist = rb_titlefmt::resolve_field("artist", t).text;
            let dur = format_duration_ms(t.effective_duration_ms());
            let label = if artist.is_empty() {
                format!("{}. {} ({})", idx + 1, title, dur)
            } else {
                format!("{}. {} - {} ({})", idx + 1, artist, title, dur)
            };

            ui.horizontal(|ui| {
                if ui
                    .add_enabled_ui(idx > 0, |ui| {
                        icon_button(ui, IconKind::ChevronUp, Vec2::splat(18.0), "Move Up", false, tokens.accent)
                    })
                    .inner
                    .clicked()
                {
                    action.queue_move = Some((idx, -1));
                }
                if ui
                    .add_enabled_ui(idx + 1 < len, |ui| {
                        icon_button(ui, IconKind::ChevronDown, Vec2::splat(18.0), "Move Down", false, tokens.accent)
                    })
                    .inner
                    .clicked()
                {
                    action.queue_move = Some((idx, 1));
                }
                if icon_button(
                    ui,
                    IconKind::Close,
                    Vec2::splat(18.0),
                    "Remove from Queue",
                    false,
                    tokens.danger,
                )
                .clicked()
                {
                    action.queue_remove_idx = Some(idx);
                }
                let resp = ui.selectable_label(false, label);
                if resp.double_clicked() {
                    action.queue_play_idx = Some(idx);
                }
            });
        }
    });
}

