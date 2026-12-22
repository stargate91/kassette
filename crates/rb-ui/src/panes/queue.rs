use crate::KassetteApp;
use crate::icons::{IconKind, icon_button};
use crate::panes::{PaneKind, PendingAction};
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{RichText, Vec2};
use rb_core::{TrackId, format_duration_ms};
use std::collections::HashMap;
use std::sync::Arc;
use tracing::error;

#[derive(Clone)]
struct QueueLabelCache {
    rev: u64,
    entries: Arc<std::sync::Mutex<HashMap<TrackId, String>>>,
}

fn cached_queue_row_body(app: &KassetteApp, ui: &egui::Ui, tid: TrackId) -> Option<String> {
    let rev = app.catalog.metadata_rev();
    let cache_id = egui::Id::unique("queue_row_label_cache");
    let map_arc = ui.ctx().data_mut(|d| {
        let existing = d
            .get_temp::<QueueLabelCache>(cache_id)
            .filter(|c| c.rev == rev)
            .map(|c| Arc::clone(&c.entries));
        if let Some(m) = existing {
            m
        } else {
            let fresh = Arc::new(std::sync::Mutex::new(HashMap::new()));
            d.insert_temp(
                cache_id,
                QueueLabelCache {
                    rev,
                    entries: Arc::clone(&fresh),
                },
            );
            fresh
        }
    });
    match map_arc.lock() {
        Ok(guard) => {
            if let Some(hit) = guard.get(&tid) {
                return Some(hit.clone());
            }
        }
        Err(e) => {
            error!("Queue label cache mutex poisoned (read): {e}");
            if let Some(hit) = e.into_inner().get(&tid) {
                return Some(hit.clone());
            }
        }
    }
    let t = app.get_track(tid)?;
    let title = rb_titlefmt::resolve_field("title", t).text;
    let artist = rb_titlefmt::resolve_field("artist", t).text;
    let dur = format_duration_ms(t.effective_duration_ms());
    let body = if artist.is_empty() {
        format!("{title} ({dur})")
    } else {
        format!("{artist} - {title} ({dur})")
    };
    let mut guard = match map_arc.lock() {
        Ok(g) => g,
        Err(e) => {
            error!("Queue label cache mutex poisoned (write): {e}");
            e.into_inner()
        }
    };
    if guard.len() >= 1024 {
        guard.clear();
    }
    guard.insert(tid, body.clone());
    Some(body)
}

pub(crate) fn show_queue_pane(
    app: &KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    draw_queue_contents(app, action, tokens, ui, true);
}

pub(crate) fn show_queue_window(
    app: &mut KassetteApp,
    ctx: &egui::Context,
    tokens: &ThemeTokens,
) {
    if !app.modals.queue_popover_open {
        return;
    }
    let mut is_open = app.modals.queue_popover_open;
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
    app.modals.queue_popover_open = is_open;
    action.apply(app, ctx);
}

fn draw_queue_contents(
    app: &KassetteApp,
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
            action.queue.queue_flush = true;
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
                    action.tools.close_pane = Some(PaneKind::Queue);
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
                let Some(body) = cached_queue_row_body(app, ui, tid) else {
                    continue;
                };
                let label = format!("{}. {body}", idx + 1);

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
                        action.queue.queue_move = Some((idx, -1));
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
                        action.queue.queue_move = Some((idx, 1));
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
                        action.queue.queue_remove_idx = Some(idx);
                    }
                    let resp = ui.add(egui::Button::selectable(false, label).truncate());
                    if resp.double_clicked() {
                        action.queue.queue_play_idx = Some(idx);
                    }
                });
            }
        });
}
