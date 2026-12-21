use crate::RustbarApp;
use crate::icons::{IconKind, icon_button};
use crate::panes::{PaneKind, PendingAction};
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
    draw_queue_contents(app, action, tokens, ui, true);
}

pub(crate) fn show_queue_window(
    app: &mut RustbarApp,
    ctx: &egui::Context,
    tokens: &ThemeTokens,
) {
    if !app.queue_popover_open {
        return;
    }
    let mut is_open = app.queue_popover_open;
    let mut action = PendingAction::default();
    crate::modals::show_themed_window(
        ctx,
        "Playback Queue",
        &mut is_open,
        tokens,
        [340.0, 340.0],
        true,
        None,
        |ui| {
            draw_queue_contents(app, &mut action, *tokens, ui, false);
        },
    );
    app.queue_popover_open = is_open;
    action.apply(app, ctx);
}

fn draw_queue_contents(
    app: &RustbarApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
    show_close_button: bool,
) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("{} queued", app.playback.queue.len()))
                .small()
                .color(tokens.text_muted),
        );
        if ui
            .add_enabled(!app.playback.queue.is_empty(), egui::Button::new("Flush"))
            .clicked()
        {
            action.queue_flush = true;
        }
        if show_close_button {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_button(
                    ui,
                    IconKind::Close,
                    Vec2::splat(18.0),
                    "Close Playback Queue",
                    false,
                    tokens.text_muted,
                )
                .clicked()
                {
                    action.close_pane = Some(PaneKind::Queue);
                }
            });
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

    let row_h = ui.spacing().interact_size.y.max(20.0);
    let len = app.playback.queue.len();
    egui::ScrollArea::vertical()
        .id_salt("playback_queue_scroll")
        .auto_shrink([false, false])
        .show_rows(ui, row_h, len, |ui, row_range| {
            for idx in row_range {
                let Some(&tid) = app.playback.queue.get(idx) else {
                    continue;
                };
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
                            icon_button(
                                ui,
                                IconKind::ChevronUp,
                                Vec2::splat(18.0),
                                "Move Up",
                                false,
                                tokens.accent,
                            )
                        })
                        .inner
                        .clicked()
                    {
                        action.queue_move = Some((idx, -1));
                    }
                    if ui
                        .add_enabled_ui(idx + 1 < len, |ui| {
                            icon_button(
                                ui,
                                IconKind::ChevronDown,
                                Vec2::splat(18.0),
                                "Move Down",
                                false,
                                tokens.accent,
                            )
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
                    let resp = ui.add(egui::Button::selectable(false, label).truncate());
                    if resp.double_clicked() {
                        action.queue_play_idx = Some(idx);
                    }
                });
            }
        });
}
