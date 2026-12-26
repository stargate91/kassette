use super::super::section::pref_section;
use super::super::{PreferencesState, YtdlpPrefActions};
use crate::i18n::{t, tf, ytdlp_cache_limit_label, ytdlp_quality_label};
use crate::theme::ThemeTokens;
use eframe::egui;
use rb_services::ytdlp::{YtdlpCacheLimit, YtdlpConfig, YtdlpVideoQuality, cache_dir_stats};
use std::path::Path;

fn format_cache_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

pub(in crate::modals::prefs) fn show_ytdlp_tab(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    ytdlp: &mut YtdlpConfig,
    yt_cache_dir: &Path,
    tokens: &ThemeTokens,
    actions: &mut YtdlpPrefActions,
) {
    pref_section(ui, tokens, t("prefs.library.ytdlp_heading"), |ui| {
        ui.label(
            egui::RichText::new(t("prefs.library.ytdlp_desc"))
                .small()
                .color(tokens.text_muted),
        );
        ui.add_space(2.0);
        egui::Grid::new("ytdlp_prefs_grid")
        .num_columns(3)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            ui.label(t("prefs.library.ytdlp_binary"));
            ui.add(
                egui::TextEdit::singleline(&mut ytdlp.ytdlp_path)
                    .hint_text(t("prefs.library.auto_binary_hint"))
                    .desired_width(240.0),
            );
            if ui.button(t("common.browse")).clicked() {
                actions.pick_binary = true;
            }
            ui.end_row();

            ui.label(t("prefs.library.preferred_quality"));
            egui::ComboBox::from_id_salt("ytdlp_preferred_quality")
                .selected_text(ytdlp_quality_label(ytdlp.preferred_quality))
                .width(160.0)
                .show_ui(ui, |ui| {
                    for q in YtdlpVideoQuality::ALL {
                        ui.selectable_value(
                            &mut ytdlp.preferred_quality,
                            q,
                            ytdlp_quality_label(q),
                        );
                    }
                });
            ui.label(
                egui::RichText::new(t("prefs.library.quality_fallback_note"))
                    .small()
                    .color(tokens.text_muted),
            );
            ui.end_row();

            ui.label(t("prefs.library.browser_cookies"));
            let cur_label = if ytdlp.cookies_from_browser.trim().is_empty() {
                t("common.none")
            } else {
                ytdlp.cookies_from_browser.as_str()
            };
            egui::ComboBox::from_id_salt("ytdlp_cookies_browser")
                .selected_text(cur_label)
                .width(160.0)
                .show_ui(ui, |ui| {
                    for (val, lbl) in [
                        ("", t("common.none")),
                        ("edge", "Edge"),
                        ("chrome", "Chrome"),
                        ("firefox", "Firefox"),
                        ("brave", "Brave"),
                        ("opera", "Opera"),
                        ("vivaldi", "Vivaldi"),
                    ] {
                        ui.selectable_value(&mut ytdlp.cookies_from_browser, val.to_string(), lbl);
                    }
                });
            ui.label(
                egui::RichText::new(t("prefs.library.cookies_note"))
                    .small()
                    .color(tokens.text_muted),
            );
            ui.end_row();

            ui.label(t("prefs.library.download_folder"));
            ui.add(
                egui::TextEdit::singleline(&mut ytdlp.download_dir)
                    .hint_text(t("prefs.library.download_folder_hint"))
                    .desired_width(240.0),
            );
            ui.horizontal(|ui| {
                if ui.button(t("common.browse")).clicked() {
                    actions.pick_download_dir = true;
                }
                if !ytdlp.download_dir.trim().is_empty() {
                    if ui.button(t("common.clear")).clicked() {
                        ytdlp.download_dir.clear();
                    }
                    if ui.button(t("common.open")).clicked() {
                        actions.open_download_dir = true;
                    }
                }
            });
            ui.end_row();

            ui.label(t("prefs.library.cache_folder"));
            let dir_s = yt_cache_dir.display().to_string();
            let cache_hint = tf("prefs.library.default_path_hint", &[("path", &dir_s)]);
            ui.add(
                egui::TextEdit::singleline(&mut ytdlp.cache_dir)
                    .hint_text(cache_hint)
                    .desired_width(240.0),
            );
            ui.horizontal(|ui| {
                if ui.button(t("common.browse")).clicked() {
                    actions.pick_cache_dir = true;
                }
                if !ytdlp.cache_dir.trim().is_empty() && ui.button(t("common.default")).clicked() {
                    ytdlp.cache_dir.clear();
                    state.cached_yt_cache_stats = None;
                }
                if ui.button(t("common.open")).clicked() {
                    actions.open_cache_dir = true;
                }
            });
            ui.end_row();

            ui.label(t("prefs.library.clip_cache_limit"));
            let cur_limit = ytdlp.effective_cache_limit();
            let is_custom = !YtdlpCacheLimit::PRESETS.contains(&cur_limit);
            let cur_limit_lbl = ytdlp_cache_limit_label(cur_limit);
            let limit_label = if is_custom {
                tf("prefs.library.custom_limit", &[("limit", &cur_limit_lbl)])
            } else {
                cur_limit_lbl
            };
            egui::ComboBox::from_id_salt("ytdlp_cache_limit")
                .selected_text(limit_label)
                .width(210.0)
                .show_ui(ui, |ui| {
                    for preset in YtdlpCacheLimit::PRESETS {
                        if ui
                            .selectable_label(cur_limit == preset, ytdlp_cache_limit_label(preset))
                            .clicked()
                        {
                            ytdlp.set_cache_limit(preset);
                            actions.enforce_cache_limit = true;
                        }
                    }
                    let custom_default = match cur_limit {
                        YtdlpCacheLimit::MaxMb(mb) if mb >= 1024 => ((mb + 512) / 1024).max(1),
                        _ => 4,
                    };
                    if ui
                        .selectable_label(is_custom, t("prefs.library.custom_gb"))
                        .clicked()
                    {
                        let target_mb = if is_custom {
                            match cur_limit {
                                YtdlpCacheLimit::MaxMb(mb) => mb,
                                _ => 4096,
                            }
                        } else {
                            custom_default * 1024
                        };
                        ytdlp.set_cache_limit(YtdlpCacheLimit::MaxMb(target_mb));
                        actions.enforce_cache_limit = true;
                    }
                });
            ui.horizontal(|ui| {
                if is_custom && let YtdlpCacheLimit::MaxMb(mb) = cur_limit {
                    let mut gb = ((mb as f64 / 1024.0).round() as u64).max(1);
                    let resp = ui.add(
                        egui::DragValue::new(&mut gb)
                            .range(1..=500)
                            .suffix(" GB"),
                    );
                    if resp.changed() {
                        ytdlp.set_cache_limit(YtdlpCacheLimit::MaxMb(gb * 1024));
                        actions.enforce_cache_limit = true;
                    }
                }
                let (cnt, bytes) = *state
                    .cached_yt_cache_stats
                    .get_or_insert_with(|| cache_dir_stats(yt_cache_dir));
                let cnt_s = cnt.to_string();
                let size_s = format_cache_bytes(bytes);
                ui.label(
                    egui::RichText::new(tf(
                        "prefs.library.clips_stats",
                        &[("count", &cnt_s), ("size", &size_s)],
                    ))
                    .small()
                    .color(tokens.text_muted),
                );
                if cnt > 0 && ui.button(t("prefs.library.clear_cache")).clicked() {
                    actions.clear_cache = true;
                }
            });
            ui.end_row();
        });
    });
}

