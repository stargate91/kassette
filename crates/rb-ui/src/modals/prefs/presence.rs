use super::section::pref_section;
use crate::i18n::{t, tf};
use crate::jobs::LbUiStatus;
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::RichText;
use rb_services::discord_rpc::DiscordRpcConfig;
use rb_services::listenbrainz::ListenBrainzConfig;

#[derive(Default)]
pub(crate) struct PresencePrefActions {
    pub(crate) lb_changed: bool,
    pub(crate) lb_validate: bool,
    pub(crate) lb_flush: bool,
    pub(crate) discord_changed: bool,
}

pub(super) fn show_presence_tab(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    lb_cfg: &mut ListenBrainzConfig,
    lb_status: &mut LbUiStatus,
    discord_cfg: &mut DiscordRpcConfig,
    tokens: &ThemeTokens,
    actions: &mut PresencePrefActions,
) {
    pref_section(ui, tokens, t("prefs.presence.lb_heading"), |ui| {
        if ui
            .checkbox(&mut lb_cfg.enabled, t("prefs.presence.lb_enable"))
            .changed()
        {
            actions.lb_changed = true;
        }
        egui::Grid::new("lb_prefs_grid")
            .num_columns(3)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                ui.label(t("prefs.presence.lb_token"));
                if ui
                    .add_sized(
                        [240.0, 20.0],
                        egui::TextEdit::singleline(&mut lb_cfg.user_token)
                            .password(true)
                            .hint_text(t("prefs.presence.lb_token_hint")),
                    )
                    .changed()
                {
                    actions.lb_changed = true;
                }
                if ui.button(t("prefs.presence.lb_get_token")).clicked() {
                    ctx.open_url(egui::OpenUrl::new_tab("https://listenbrainz.org/settings/"));
                }
                ui.end_row();

                ui.label(t("prefs.presence.lb_endpoint"));
                if ui
                    .add_sized(
                        [240.0, 20.0],
                        egui::TextEdit::singleline(&mut lb_cfg.endpoint_url),
                    )
                    .changed()
                {
                    actions.lb_changed = true;
                }
                if ui
                    .add_enabled(
                        lb_cfg.has_token() && !lb_status.validating,
                        egui::Button::new(t("prefs.presence.lb_test_token")),
                    )
                    .clicked()
                {
                    lb_status.validating = true;
                    actions.lb_validate = true;
                }
                ui.end_row();
            });

        if lb_status.validating {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(t("prefs.presence.lb_testing"));
            });
        } else if let Some(ref user) = lb_status.validated_user {
            ui.colored_label(
                tokens.success,
                tf("prefs.presence.lb_valid_user", &[("user", user)]),
            );
        } else if let Some(ref err) = lb_status.last_error {
            ui.colored_label(tokens.danger, err);
        }

        ui.horizontal(|ui| {
            if ui
                .checkbox(&mut lb_cfg.send_now_playing, t("prefs.lastfm.send_now_playing"))
                .changed()
            {
                actions.lb_changed = true;
            }
            if ui
                .checkbox(&mut lb_cfg.scrobble_radio, t("prefs.lastfm.scrobble_radio"))
                .changed()
            {
                actions.lb_changed = true;
            }
        });
        let mut pct = lb_cfg.threshold_pct;
        if ui
            .add(egui::Slider::new(&mut pct, 50..=90).text(t("prefs.lastfm.threshold_pct")))
            .changed()
        {
            lb_cfg.threshold_pct = pct;
            actions.lb_changed = true;
        }
        ui.horizontal(|ui| {
            let pending_s = lb_status.pending_count.to_string();
            ui.label(
                RichText::new(tf("prefs.lastfm.pending_count", &[("count", &pending_s)]))
                    .small()
                    .color(tokens.text_muted),
            );
            if lb_cfg.has_token()
                && lb_status.pending_count > 0
                && ui.button(t("prefs.lastfm.flush_now")).clicked()
            {
                actions.lb_flush = true;
            }
        });
        if let Some(ref last) = lb_status.last_scrobbled {
            ui.label(
                RichText::new(tf("prefs.lastfm.last_scrobbled", &[("item", last)]))
                    .small()
                    .color(tokens.success),
            );
        }
    });

    pref_section(ui, tokens, t("prefs.presence.discord_heading"), |ui| {
        ui.label(
            RichText::new(t("prefs.presence.discord_desc"))
                .small()
                .color(tokens.text_muted),
        );
        if ui
            .checkbox(&mut discord_cfg.enabled, t("prefs.presence.discord_enable"))
            .changed()
        {
            actions.discord_changed = true;
        }
        ui.add_enabled_ui(discord_cfg.enabled, |ui| {
            ui.horizontal(|ui| {
                ui.label(t("prefs.presence.discord_client_id"));
                if ui
                    .add_sized(
                        [220.0, 20.0],
                        egui::TextEdit::singleline(&mut discord_cfg.client_id),
                    )
                    .changed()
                {
                    actions.discord_changed = true;
                }
            });
            ui.horizontal(|ui| {
                if ui
                    .checkbox(
                        &mut discord_cfg.show_youtube,
                        t("prefs.presence.discord_youtube"),
                    )
                    .changed()
                {
                    actions.discord_changed = true;
                }
                if ui
                    .checkbox(
                        &mut discord_cfg.show_timestamps,
                        t("prefs.presence.discord_timestamps"),
                    )
                    .changed()
                {
                    actions.discord_changed = true;
                }
            });
        });
    });
}

