use super::section::pref_section;
use crate::i18n::t;
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::RichText;
use rb_services::discord_rpc::DiscordRpcConfig;

#[derive(Default)]
pub(crate) struct PresencePrefActions {
    pub(crate) discord_changed: bool,
}

pub(super) fn show_presence_tab(
    ui: &mut egui::Ui,
    discord_cfg: &mut DiscordRpcConfig,
    tokens: &ThemeTokens,
    actions: &mut PresencePrefActions,
) {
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
            if !DiscordRpcConfig::has_compile_time_client_id() {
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
            }
            if !DiscordRpcConfig::has_compile_time_imgbb_api_key() {
                ui.horizontal(|ui| {
                    ui.label(t("prefs.presence.discord_imgbb_key"));
                    if ui
                        .add_sized(
                            [260.0, 20.0],
                            egui::TextEdit::singleline(&mut discord_cfg.imgbb_api_key)
                                .password(true)
                                .hint_text(t("prefs.presence.discord_imgbb_hint")),
                        )
                        .changed()
                    {
                        actions.discord_changed = true;
                    }
                });
                ui.label(
                    RichText::new(t("prefs.presence.discord_cover_mode_note"))
                        .small()
                        .color(tokens.text_muted),
                );
            }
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

pub(super) fn show_lyrics_service_section(
    ui: &mut egui::Ui,
    auto_fetch_lyrics: &mut bool,
    tokens: &ThemeTokens,
) {
    pref_section(ui, tokens, t("prefs.services.lyrics_heading"), |ui| {
        ui.label(
            RichText::new(t("prefs.services.lyrics_desc"))
                .small()
                .color(tokens.text_muted),
        );
        ui.checkbox(
            auto_fetch_lyrics,
            t("prefs.services.auto_fetch_lyrics"),
        );
    });
}

