use super::LastfmPrefActions;
use crate::i18n::{t, tf};
use crate::lastfm_ui::LastfmUiStatus;
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
use eframe::egui;
use egui::RichText;
use rb_services::lastfm::LastfmConfig;

pub(super) fn show_lastfm_tab(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    cfg: &mut LastfmConfig,
    status: &LastfmUiStatus,
    tokens: &ThemeTokens,
    actions: &mut LastfmPrefActions,
) {
    egui::ScrollArea::vertical().show_kassette(ui, |ui| {
        ui.heading(t("prefs.lastfm.account_heading"));
        ui.add_space(4.0);

        egui::Frame::NONE
            .fill(tokens.bg_elevated)
            .stroke(egui::Stroke::new(1.0, tokens.border_subtle))
            .corner_radius(6.0)
            .inner_margin(egui::Margin::same(10))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if status.auth_in_progress {
                        ui.spinner();
                        ui.label(
                            RichText::new(t("prefs.lastfm.auth_waiting"))
                                .color(tokens.warn)
                                .strong(),
                        );
                    } else if cfg.is_connected() {
                        if status.auth_invalid {
                            ui.label(
                                RichText::new(t("prefs.lastfm.session_invalid"))
                                    .color(tokens.danger)
                                    .strong(),
                            );
                        } else {
                            let user = cfg
                                .username
                                .as_deref()
                                .unwrap_or_else(|| t("modals.lastfm.connected"));
                            ui.label(
                                RichText::new(tf("prefs.lastfm.connected_as", &[("user", user)]))
                                    .color(tokens.success)
                                    .strong(),
                            );
                        }
                    } else {
                        ui.label(
                            RichText::new(t("prefs.lastfm.not_connected"))
                                .color(tokens.text_muted)
                                .strong(),
                        );
                    }
                });

                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    if status.auth_in_progress {
                        if ui.button(t("prefs.lastfm.check_approval")).clicked() {
                            actions.poll_auth = true;
                        }
                        if let Some(ref url) = status.auth_pending_url
                            && ui.button(t("prefs.lastfm.open_auth_link")).clicked()
                        {
                            ctx.open_url(egui::OpenUrl::new_tab(url.clone()));
                        }
                        if ui.button(t("common.cancel")).clicked() {
                            actions.cancel_auth = true;
                        }
                    } else if cfg.is_connected() {
                        if status.auth_invalid {
                            let has_keys = cfg.resolve_api_pair().is_some();
                            if ui
                                .add_enabled(has_keys, egui::Button::new(t("prefs.lastfm.reconnect")))
                                .clicked()
                            {
                                actions.start_auth = true;
                            }
                        }
                        if let Some(ref user) = cfg.username
                            && ui.button(t("prefs.lastfm.open_profile")).clicked()
                        {
                            ctx.open_url(egui::OpenUrl::new_tab(format!(
                                "https://www.last.fm/user/{user}"
                            )));
                        }
                        if ui.button(t("prefs.lastfm.disconnect")).clicked() {
                            cfg.username = None;
                            cfg.session_key = None;
                            actions.cfg_changed = true;
                        }
                    } else {
                        let has_keys = cfg.resolve_api_pair().is_some();
                        if ui
                            .add_enabled(has_keys, egui::Button::new(t("prefs.lastfm.connect")))
                            .on_hover_text(t("prefs.lastfm.connect_tip"))
                            .clicked()
                        {
                            actions.start_auth = true;
                        }
                        if !has_keys {
                            ui.label(
                                RichText::new(t("prefs.lastfm.enter_keys_hint"))
                                    .small()
                                    .color(tokens.warn),
                            );
                        }
                    }
                });
            });

        ui.add_space(8.0);
        let need_keys_expanded = !LastfmConfig::has_compile_time_keys()
            && cfg.resolve_api_pair().is_none();
        egui::CollapsingHeader::new(t("prefs.lastfm.api_keys_heading"))
            .default_open(need_keys_expanded)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(t("prefs.lastfm.create_key_note"))
                            .small()
                            .color(tokens.text_muted),
                    );
                    if ui.small_button("last.fm/api/account/create").clicked() {
                        ctx.open_url(egui::OpenUrl::new_tab(
                            "https://www.last.fm/api/account/create",
                        ));
                    }
                });
                egui::Grid::new("lastfm_keys_grid")
                    .num_columns(2)
                    .spacing([8.0, 4.0])
                    .show(ui, |ui| {
                        ui.label(t("prefs.lastfm.api_key"));
                        if ui
                            .add_sized(
                                [280.0, 20.0],
                                egui::TextEdit::singleline(&mut cfg.custom_api_key)
                                    .hint_text(t("prefs.lastfm.api_key_hint")),
                            )
                            .changed()
                        {
                            actions.cfg_changed = true;
                        }
                        ui.end_row();

                        ui.label(t("prefs.lastfm.shared_secret"));
                        if ui
                            .add_sized(
                                [280.0, 20.0],
                                egui::TextEdit::singleline(&mut cfg.custom_api_secret)
                                    .password(true)
                                    .hint_text(t("prefs.lastfm.shared_secret_hint")),
                            )
                            .changed()
                        {
                            actions.cfg_changed = true;
                        }
                        ui.end_row();
                    });
            });

        ui.add_space(10.0);
        ui.heading(t("prefs.lastfm.rules_heading"));
        if ui
            .checkbox(&mut cfg.enabled, t("prefs.lastfm.enable_scrobbling"))
            .changed()
        {
            actions.cfg_changed = true;
        }
        if ui
            .checkbox(&mut cfg.send_now_playing, t("prefs.lastfm.send_now_playing"))
            .changed()
        {
            actions.cfg_changed = true;
        }
        if ui
            .checkbox(&mut cfg.scrobble_radio, t("prefs.lastfm.scrobble_radio"))
            .changed()
        {
            actions.cfg_changed = true;
        }
        if ui
            .checkbox(&mut cfg.auto_love_5star, t("prefs.lastfm.auto_love_5star"))
            .changed()
        {
            actions.cfg_changed = true;
        }

        ui.horizontal(|ui| {
            let mut pct = cfg.threshold_pct;
            if ui
                .add(
                    egui::Slider::new(&mut pct, 50..=90)
                        .text(t("prefs.lastfm.threshold_pct")),
                )
                .changed()
            {
                cfg.threshold_pct = pct;
                actions.cfg_changed = true;
            }
            ui.label(
                RichText::new(t("prefs.lastfm.threshold_bounds"))
                    .small()
                    .color(tokens.text_muted),
            );
        });

        ui.horizontal(|ui| {
            ui.label(t("prefs.lastfm.ignore_paths"));
            if ui
                .add_sized(
                    [ui.available_width().max(160.0), 20.0],
                    egui::TextEdit::singleline(&mut cfg.ignored_path_patterns)
                        .hint_text(t("prefs.lastfm.ignore_paths_hint")),
                )
                .changed()
            {
                actions.cfg_changed = true;
            }
        });
        ui.label(
            RichText::new(t("prefs.lastfm.primary_artist_note"))
                .small()
                .color(tokens.text_muted),
        );

        ui.add_space(10.0);
        ui.heading(t("prefs.lastfm.queue_activity_heading"));
        ui.horizontal(|ui| {
            let count_s = status.pending_count.to_string();
            ui.label(tf("prefs.lastfm.pending_count", &[("count", &count_s)]));
            if ui
                .add_enabled(
                    cfg.is_connected() && status.pending_count > 0,
                    egui::Button::new(t("prefs.lastfm.flush_now")),
                )
                .clicked()
            {
                actions.flush_now = true;
            }
        });
        if let Some(ref err) = status.last_error {
            ui.colored_label(tokens.danger, tf("prefs.lastfm.last_error", &[("err", err)]));
        }
        if let Some(ref last) = status.last_scrobbled {
            ui.label(
                RichText::new(tf("prefs.lastfm.last_scrobbled", &[("item", last)]))
                    .small()
                    .color(tokens.success),
            );
        }
        if !status.recent_events.is_empty() {
            ui.add_space(4.0);
            for ev in &status.recent_events {
                ui.label(RichText::new(format!("• {ev}")).small().color(tokens.text_muted));
            }
        }
    });
}

