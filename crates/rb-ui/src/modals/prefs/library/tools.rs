use super::super::section::pref_section;
use super::super::{PreferencesState, ToolsPrefActions};
use crate::i18n::t;
use crate::run_services::{RunServiceEntry, default_run_services};
use crate::theme::ThemeTokens;
use eframe::egui;
use rb_services::tools_install::detect_external_tools;

pub(in crate::modals::prefs) fn show_external_tools_tab(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    ytdlp_configured: &str,
    run_services: &mut Vec<RunServiceEntry>,
    tokens: &ThemeTokens,
    actions: &mut ToolsPrefActions,
) {
    pref_section(ui, tokens, t("prefs.library.tools_heading"), |ui| {
        let (ff_ok, yt_ok, mpv_ok, missing_any) = {
            let fallback_tools = std::path::Path::new("tools");
            let tool_status = state
                .cached_tools_status
                .get_or_insert_with(|| detect_external_tools(ytdlp_configured, fallback_tools));
            (
                tool_status.has_ffmpeg_pair(),
                tool_status.ytdlp.is_some(),
                tool_status.has_mpv(),
                !tool_status.has_all_media_tools(),
            )
        };
        ui.horizontal_wrapped(|ui| {
            let ff_text = if ff_ok {
                t("prefs.library.ffmpeg_ready")
            } else {
                t("prefs.library.ffmpeg_missing")
            };
            ui.label(
                egui::RichText::new(ff_text)
                    .small()
                    .color(if ff_ok { tokens.success } else { tokens.danger }),
            );
            ui.label(egui::RichText::new("·").small().weak());
            let yt_text = if yt_ok {
                t("prefs.library.ytdlp_ready")
            } else {
                t("prefs.library.ytdlp_missing")
            };
            ui.label(
                egui::RichText::new(yt_text)
                    .small()
                    .color(if yt_ok { tokens.success } else { tokens.danger }),
            );
            ui.label(egui::RichText::new("·").small().weak());
            let mpv_text = if mpv_ok {
                t("prefs.library.mpv_ready")
            } else {
                t("prefs.library.mpv_missing")
            };
            ui.label(
                egui::RichText::new(mpv_text)
                    .small()
                    .color(if mpv_ok { tokens.success } else { tokens.danger }),
            );
        });

        ui.horizontal(|ui| {
            let btn_label = if state.tools_installing {
                t("prefs.library.installing_tools")
            } else if missing_any {
                t("prefs.library.install_missing_tools")
            } else {
                t("prefs.library.update_tools")
            };
            if ui
                .add_enabled(!state.tools_installing, egui::Button::new(btn_label))
                .on_hover_text(t("prefs.library.tools_tip"))
                .clicked()
            {
                if missing_any {
                    actions.install_missing = true;
                } else {
                    actions.update_all = true;
                }
            }
            if ui.button(t("prefs.library.open_tools_folder")).clicked() {
                actions.open_folder = true;
            }
        });
        if let Some(ref status_msg) = state.tools_install_status {
            ui.label(
                egui::RichText::new(status_msg)
                    .small()
                    .color(tokens.text_muted),
            );
        }
    });

    pref_section(ui, tokens, t("prefs.library.run_services_heading"), |ui| {
        ui.label(
            egui::RichText::new(t("prefs.library.run_services_help"))
                .small()
                .color(tokens.text_muted),
        );
        let mut remove_idx: Option<usize> = None;
        for (idx, entry) in run_services.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.add_sized([130.0, 20.0], egui::TextEdit::singleline(&mut entry.name));
                let cmd_w = (ui.available_width() - 125.0).clamp(120.0, 340.0);
                ui.add_sized([cmd_w, 20.0], egui::TextEdit::singleline(&mut entry.command));
                ui.checkbox(&mut entry.per_track, t("prefs.library.run_per_track"));
                if ui.small_button("×").clicked() {
                    remove_idx = Some(idx);
                }
            });
        }
        if let Some(idx) = remove_idx {
            run_services.remove(idx);
        }
        ui.horizontal(|ui| {
            if ui.button(t("prefs.library.run_add")).clicked() {
                run_services.push(RunServiceEntry {
                    name: "New Tool".into(),
                    command: r#""tool.exe" "%path%""#.into(),
                    per_track: false,
                });
            }
            if ui.button(t("common.reset")).clicked() {
                *run_services = default_run_services();
            }
        });
    });
}

