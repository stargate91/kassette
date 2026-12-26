use crate::KassetteApp;
use crate::i18n::{t, tf};
use crate::jobs::ScrobbleCmd;
use crate::modals::PrefTab;
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
use eframe::egui;
use egui::RichText;
use rb_core::format_duration_ms;

pub(crate) fn draw_lastfm_popover(
    app: &mut KassetteApp,
    ctx: &egui::Context,
    tokens: &ThemeTokens,
) {
    if !app.modals.lastfm_popover_open {
        return;
    }

    let mut is_open = app.modals.lastfm_popover_open;
    let mut open_settings = false;
    let mut flush_now = false;
    let mut toggle_love_tid = None;

    crate::modals::show_themed_window(
        ctx,
        t("modals.lastfm.title"),
        &mut is_open,
        tokens,
        [360.0, 290.0],
        true,
        Some("kassette_lastfm_popover"),
        |ui| {
            ui.horizontal(|ui| {
                if !app.services.lastfm.is_connected() {
                    ui.label(
                        RichText::new(t("modals.lastfm.not_connected"))
                            .strong()
                            .color(tokens.text_muted),
                    );
                } else if app.services.lastfm_status.auth_invalid {
                    ui.label(
                        RichText::new(t("modals.lastfm.auth_invalid"))
                            .strong()
                            .color(tokens.danger),
                    );
                } else if !app.services.lastfm.enabled {
                    ui.label(
                        RichText::new(t("modals.lastfm.paused_disabled"))
                            .strong()
                            .color(tokens.warn),
                    );
                } else {
                    let user = app
                        .services
                        .lastfm
                        .username
                        .as_deref()
                        .unwrap_or_else(|| t("modals.lastfm.connected"));
                    ui.label(
                        RichText::new(tf("modals.lastfm.connected_user", &[("user", user)]))
                            .strong()
                            .color(tokens.success),
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button(t("modals.lastfm.settings")).clicked() {
                        open_settings = true;
                    }
                });
            });
            ui.separator();

            if let Some((payload, listened_ms, threshold_ms, scrobbled)) =
                app.services.scrobble_tracker.active_summary()
            {
                ui.label(
                    RichText::new(format!("{} - {}", payload.artist, payload.track))
                        .strong()
                        .color(tokens.text_primary),
                );
                let frac = (listened_ms as f32 / threshold_ms.max(1) as f32).clamp(0.0, 1.0);
                let status_line = if scrobbled {
                    t("modals.lastfm.scrobbled").to_string()
                } else {
                    let l_s = format_duration_ms(listened_ms);
                    let t_s = format_duration_ms(threshold_ms);
                    tf(
                        "modals.lastfm.to_scrobble",
                        &[("listened", &l_s), ("threshold", &t_s)],
                    )
                };
                ui.add(egui::ProgressBar::new(frac).text(status_line));
                if app.services.lastfm.is_connected()
                    && let Some(tid) = app.playback.playing_track_id
                {
                    let loved = app.is_track_loved(tid);
                    if ui
                        .small_button(if loved {
                            t("modals.lastfm.unlove")
                        } else {
                            t("modals.lastfm.love")
                        })
                        .clicked()
                    {
                        toggle_love_tid = Some(tid);
                    }
                }
            } else {
                ui.label(
                    RichText::new(t("modals.lastfm.no_session"))
                        .small()
                        .color(tokens.text_muted),
                );
            }

            ui.separator();
            ui.horizontal(|ui| {
                let count_s = app.services.lastfm_status.pending_count.to_string();
                ui.label(tf("modals.lastfm.offline_queue", &[("count", &count_s)]));
                if ui
                    .add_enabled(
                        app.services.lastfm.is_connected()
                            && app.services.lastfm_status.pending_count > 0,
                        egui::Button::new(t("modals.lastfm.retry_flush")).small(),
                    )
                    .clicked()
                {
                    flush_now = true;
                }
            });
            if let Some(ref err) = app.services.lastfm_status.last_error {
                ui.colored_label(tokens.danger, err);
            }

            if !app.services.lastfm_status.recent_events.is_empty() {
                ui.add_space(4.0);
                ui.label(RichText::new(t("modals.lastfm.recent_activity")).small().strong());
                egui::ScrollArea::vertical().max_height(90.0).show_kassette(ui, |ui| {
                    for ev in &app.services.lastfm_status.recent_events {
                        ui.label(RichText::new(format!("• {ev}")).small().color(tokens.text_muted));
                    }
                });
            }
        },
    );

    app.modals.lastfm_popover_open = is_open;
    if open_settings {
        app.modals.prefs.tab = PrefTab::Lastfm;
        app.modals.prefs.open = true;
        app.modals.lastfm_popover_open = false;
    }
    if flush_now {
        crate::jobs::send_scrobble_cmd(app.services.scrobble_tx.as_ref(), ScrobbleCmd::FlushNow);
    }
    if let Some(tid) = toggle_love_tid {
        app.toggle_track_love(tid);
    }
}

