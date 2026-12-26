use super::section::pref_section;
use crate::i18n::{t, tf};
use crate::remote::RemoteRuntime;
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::RichText;

pub(super) fn show_remote_tab(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    remote: &mut RemoteRuntime,
    tokens: &ThemeTokens,
) -> bool {
    let mut restart_needed = false;
    pref_section(ui, tokens, t("prefs.remote.heading"), |ui| {
        ui.label(
            RichText::new(t("prefs.remote.desc"))
                .small()
                .color(tokens.text_muted),
        );
        ui.add_space(4.0);
        if ui
            .checkbox(&mut remote.cfg.enabled, t("prefs.remote.enable"))
            .changed()
        {
            restart_needed = true;
        }
        if ui
            .checkbox(
                &mut remote.cfg.bind_all_interfaces,
                t("prefs.remote.bind_lan"),
            )
            .changed()
        {
            restart_needed = true;
        }
        if remote.cfg.bind_all_interfaces && remote.cfg.auth_pin.trim().is_empty() {
            ui.colored_label(tokens.warn, t("prefs.remote.no_pin_warn"));
        }

        egui::Grid::new("remote_prefs_grid")
            .num_columns(2)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                ui.label(t("prefs.remote.port"));
                let mut port_val = remote.cfg.port.max(1024);
                if ui
                    .add(egui::DragValue::new(&mut port_val).range(1024..=65535))
                    .changed()
                {
                    remote.cfg.port = port_val;
                    restart_needed = true;
                }
                ui.end_row();

                ui.label(t("prefs.remote.pin"));
                if ui
                    .add_sized(
                        [180.0, 20.0],
                        egui::TextEdit::singleline(&mut remote.cfg.auth_pin)
                            .password(true)
                            .hint_text(t("prefs.remote.pin_hint")),
                    )
                    .changed()
                {
                    restart_needed = true;
                }
                ui.end_row();
            });
    });

    if let Some(ref err) = remote.last_error {
        ui.colored_label(tokens.danger, err);
    }

    if let Some(url) = remote.active_url().map(str::to_string) {
        pref_section(ui, tokens, t("prefs.remote.connect_heading"), |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tf("prefs.remote.listening_at", &[("url", &url)]))
                        .color(tokens.success)
                        .strong(),
                );
                if ui.button(t("prefs.remote.copy_url")).clicked() {
                    ctx.copy_text(url.clone());
                }
                if ui.button(t("prefs.remote.open_browser")).clicked() {
                    ctx.open_url(egui::OpenUrl::new_tab(url));
                }
            });
            if let Some(tex) = remote.ensure_qr_texture(ctx) {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.image(egui::load::SizedTexture::new(tex.id(), [136.0, 136.0]));
                    ui.label(
                        RichText::new(t("prefs.remote.qr_tip"))
                            .small()
                            .color(tokens.text_muted),
                    );
                });
            }
        });
    }

    restart_needed
}

