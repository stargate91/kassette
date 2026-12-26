use super::PrefActions;
use crate::lastfm_ui::LastfmUiStatus;
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::RichText;
use rb_services::lastfm::LastfmConfig;

pub(super) fn show_lastfm_tab(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    cfg: &mut LastfmConfig,
    status: &LastfmUiStatus,
    tokens: &ThemeTokens,
    actions: &mut PrefActions,
) {
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.heading("Last.fm Account");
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
                            RichText::new("Waiting for Last.fm authorization in browser...")
                                .color(tokens.warn)
                                .strong(),
                        );
                    } else if cfg.is_connected() {
                        if status.auth_invalid {
                            ui.label(
                                RichText::new("Session expired / invalid — please reconnect")
                                    .color(tokens.danger)
                                    .strong(),
                            );
                        } else {
                            let user = cfg.username.as_deref().unwrap_or("Connected");
                            ui.label(
                                RichText::new(format!("Connected as {user}"))
                                    .color(tokens.success)
                                    .strong(),
                            );
                        }
                    } else {
                        ui.label(
                            RichText::new("Not connected")
                                .color(tokens.text_muted)
                                .strong(),
                        );
                    }
                });

                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    if status.auth_in_progress {
                        if ui.button("Check Approval Now").clicked() {
                            actions.lastfm_poll_auth = true;
                        }
                        if let Some(ref url) = status.auth_pending_url
                            && ui.button("Open Auth Link").clicked()
                        {
                            ctx.open_url(egui::OpenUrl::new_tab(url.clone()));
                        }
                        if ui.button("Cancel").clicked() {
                            actions.lastfm_cancel_auth = true;
                        }
                    } else if cfg.is_connected() {
                        if status.auth_invalid {
                            let has_keys = cfg.resolve_api_pair().is_some();
                            if ui
                                .add_enabled(has_keys, egui::Button::new("Reconnect Last.fm"))
                                .clicked()
                            {
                                actions.lastfm_start_auth = true;
                            }
                        }
                        if let Some(ref user) = cfg.username
                            && ui.button("Open Profile").clicked()
                        {
                            ctx.open_url(egui::OpenUrl::new_tab(format!(
                                "https://www.last.fm/user/{user}"
                            )));
                        }
                        if ui.button("Disconnect").clicked() {
                            cfg.username = None;
                            cfg.session_key = None;
                            actions.lastfm_cfg_changed = true;
                        }
                    } else {
                        let has_keys = cfg.resolve_api_pair().is_some();
                        if ui
                            .add_enabled(has_keys, egui::Button::new("Connect Last.fm..."))
                            .on_hover_text("Opens Last.fm in your browser for 1-click authorization")
                            .clicked()
                        {
                            actions.lastfm_start_auth = true;
                        }
                        if !has_keys {
                            ui.label(
                                RichText::new("Enter API Key & Secret below to connect.")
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
        egui::CollapsingHeader::new("API Key & Secret")
            .default_open(need_keys_expanded)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Create a free non-commercial key at Last.fm:")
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
                        ui.label("API Key:");
                        if ui
                            .add_sized(
                                [280.0, 20.0],
                                egui::TextEdit::singleline(&mut cfg.custom_api_key)
                                    .hint_text("32-char Last.fm API Key"),
                            )
                            .changed()
                        {
                            actions.lastfm_cfg_changed = true;
                        }
                        ui.end_row();

                        ui.label("Shared Secret:");
                        if ui
                            .add_sized(
                                [280.0, 20.0],
                                egui::TextEdit::singleline(&mut cfg.custom_api_secret)
                                    .password(true)
                                    .hint_text("32-char Shared Secret"),
                            )
                            .changed()
                        {
                            actions.lastfm_cfg_changed = true;
                        }
                        ui.end_row();
                    });
            });

        ui.add_space(10.0);
        ui.heading("Scrobbling Rules");
        if ui
            .checkbox(&mut cfg.enabled, "Enable Last.fm scrobbling")
            .changed()
        {
            actions.lastfm_cfg_changed = true;
        }
        if ui
            .checkbox(&mut cfg.send_now_playing, "Send 'Now Playing' updates")
            .changed()
        {
            actions.lastfm_cfg_changed = true;
        }
        if ui
            .checkbox(
                &mut cfg.scrobble_radio,
                "Scrobble Internet Radio streams (ICY Artist - Title)",
            )
            .changed()
        {
            actions.lastfm_cfg_changed = true;
        }
        if ui
            .checkbox(
                &mut cfg.auto_love_5star,
                "Automatically Love tracks rated 5 stars",
            )
            .changed()
        {
            actions.lastfm_cfg_changed = true;
        }

        ui.horizontal(|ui| {
            let mut pct = cfg.threshold_pct;
            if ui
                .add(
                    egui::Slider::new(&mut pct, 50..=90)
                        .text("Scrobble threshold (%)"),
                )
                .changed()
            {
                cfg.threshold_pct = pct;
                actions.lastfm_cfg_changed = true;
            }
            ui.label(
                RichText::new("(min 30s, max 4 min)")
                    .small()
                    .color(tokens.text_muted),
            );
        });

        ui.horizontal(|ui| {
            ui.label("Ignore paths:");
            if ui
                .add_sized(
                    [ui.available_width().max(160.0), 20.0],
                    egui::TextEdit::singleline(&mut cfg.ignored_path_patterns)
                        .hint_text("Comma-separated substrings or wildcards, e.g. Podcasts, *\\SFX\\*"),
                )
                .changed()
            {
                actions.lastfm_cfg_changed = true;
            }
        });
        ui.label(
            RichText::new(
                "Note: Kassette sends only the primary ARTIST tag (never Album Artist).",
            )
            .small()
            .color(tokens.text_muted),
        );

        ui.add_space(10.0);
        ui.heading("Offline Queue & Activity");
        ui.horizontal(|ui| {
            ui.label(format!("Pending queued scrobbles: {}", status.pending_count));
            if ui
                .add_enabled(
                    cfg.is_connected() && status.pending_count > 0,
                    egui::Button::new("Flush Queue Now"),
                )
                .clicked()
            {
                actions.lastfm_flush_now = true;
            }
        });
        if let Some(ref err) = status.last_error {
            ui.colored_label(tokens.danger, format!("Last error: {err}"));
        }
        if let Some(ref last) = status.last_scrobbled {
            ui.label(
                RichText::new(format!("Last scrobbled: {last}"))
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

