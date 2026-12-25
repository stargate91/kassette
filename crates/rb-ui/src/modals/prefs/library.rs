use super::{PrefActions, PreferencesState};
use crate::theme::ThemeTokens;
use eframe::egui;
use rb_services::acoustid::AcoustIdConfig;
use rb_services::tools_install::detect_external_tools;
use rb_services::ytdlp::{
    YtdlpCacheLimit, YtdlpConfig, YtdlpVideoQuality, cache_dir_stats,
};
use std::path::{Path, PathBuf};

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

#[allow(clippy::too_many_arguments)]
pub(super) fn show_library_tab(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    roots: &[PathBuf],
    acoustid: &mut AcoustIdConfig,
    ytdlp: &mut YtdlpConfig,
    yt_cache_dir: &Path,
    tokens: &ThemeTokens,
    actions: &mut PrefActions,
) {
    egui::ScrollArea::vertical()
        .id_salt("prefs_library_tab_scroll")
        .show(ui, |ui| {
            show_library_tab_inner(
                ui,
                state,
                roots,
                acoustid,
                ytdlp,
                yt_cache_dir,
                tokens,
                actions,
            );
        });
}

#[allow(clippy::too_many_arguments)]
fn show_library_tab_inner(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    roots: &[PathBuf],
    acoustid: &mut AcoustIdConfig,
    ytdlp: &mut YtdlpConfig,
    yt_cache_dir: &Path,
    tokens: &ThemeTokens,
    actions: &mut PrefActions,
) {
    ui.horizontal(|ui| {
        if ui.button("Add Music Folder...").clicked() {
            actions.pick_add_root = true;
        }
        if ui.button("Rescan Library Now").clicked() {
            actions.rescan_now = true;
        }
    });
    ui.separator();
    ui.strong("Music Folders");
    egui::ScrollArea::vertical()
        .id_salt("prefs_library_roots")
        .max_height(110.0)
        .show(ui, |ui| {
            for r in roots {
                ui.horizontal(|ui| {
                    ui.label(r.to_string_lossy().as_ref());
                    if ui.button("Remove").clicked() {
                        actions.remove_root = Some(r.clone());
                    }
                });
            }
        });

    ui.separator();
    ui.strong("Acoustic Fingerprinting & AcoustID (Non-destructive DB Linking)");
    ui.label(
        egui::RichText::new(
            "Computes Chromaprint audio fingerprints (via fpcalc) and resolves MusicBrainz IDs into the local database without modifying audio files.",
        )
        .small()
        .color(tokens.text_muted),
    );
    ui.add_space(4.0);
    egui::Grid::new("acoustid_prefs_grid")
        .num_columns(3)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            ui.label("fpcalc Binary:");
            ui.add(
                egui::TextEdit::singleline(&mut acoustid.fpcalc_path)
                    .hint_text("Auto (PATH / app directory)")
                    .desired_width(240.0),
            );
            if ui.button("Browse...").clicked() {
                actions.pick_fpcalc_binary = true;
            }
            ui.end_row();

            ui.label("AcoustID Key:");
            ui.add(
                egui::TextEdit::singleline(&mut acoustid.api_key)
                    .password(true)
                    .hint_text("Client API key")
                    .desired_width(240.0),
            );
            ui.hyperlink_to("Get free API key", "https://acoustid.org/api-key");
            ui.end_row();
        });
    ui.add_space(4.0);
    if ui.button("Identify Unlinked Library Tracks").clicked() {
        actions.identify_unlinked_library = true;
    }

    ui.separator();
    ui.strong("YouTube & Video Clips (yt-dlp)");
    ui.label(
        egui::RichText::new(
            "Optional external yt-dlp binary for importing and playing YouTube links or playlists alongside local video clips.",
        )
        .small()
        .color(tokens.text_muted),
    );
    ui.add_space(4.0);
    egui::Grid::new("ytdlp_prefs_grid")
        .num_columns(3)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            ui.label("yt-dlp Binary:");
            ui.add(
                egui::TextEdit::singleline(&mut ytdlp.ytdlp_path)
                    .hint_text("Auto (PATH / app directory)")
                    .desired_width(240.0),
            );
            if ui.button("Browse...").clicked() {
                actions.pick_ytdlp_binary = true;
            }
            ui.end_row();

            ui.label("Preferred Quality:");
            egui::ComboBox::from_id_salt("ytdlp_preferred_quality")
                .selected_text(ytdlp.preferred_quality.label())
                .width(160.0)
                .show_ui(ui, |ui| {
                    for q in YtdlpVideoQuality::ALL {
                        ui.selectable_value(&mut ytdlp.preferred_quality, q, q.label());
                    }
                });
            ui.label(
                egui::RichText::new("Falls back to best available below")
                    .small()
                    .color(tokens.text_muted),
            );
            ui.end_row();

            ui.label("Browser Cookies:");
            let cur_label = if ytdlp.cookies_from_browser.trim().is_empty() {
                "None"
            } else {
                ytdlp.cookies_from_browser.as_str()
            };
            egui::ComboBox::from_id_salt("ytdlp_cookies_browser")
                .selected_text(cur_label)
                .width(160.0)
                .show_ui(ui, |ui| {
                    for (val, lbl) in [
                        ("", "None"),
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
                egui::RichText::new("Used by yt-dlp when YouTube asks to sign in")
                    .small()
                    .color(tokens.text_muted),
            );
            ui.end_row();

            ui.label("Download Folder:");
            ui.add(
                egui::TextEdit::singleline(&mut ytdlp.download_dir)
                    .hint_text("Ask each time (optional default folder)")
                    .desired_width(240.0),
            );
            ui.horizontal(|ui| {
                if ui.button("Browse...").clicked() {
                    actions.pick_ytdlp_download_dir = true;
                }
                if !ytdlp.download_dir.trim().is_empty() {
                    if ui.button("Clear").clicked() {
                        ytdlp.download_dir.clear();
                    }
                    if ui.button("Open").clicked() {
                        actions.open_ytdlp_download_dir = true;
                    }
                }
            });
            ui.end_row();

            ui.label("Cache Folder:");
            let cache_hint = format!("Default ({})", yt_cache_dir.display());
            ui.add(
                egui::TextEdit::singleline(&mut ytdlp.cache_dir)
                    .hint_text(cache_hint)
                    .desired_width(240.0),
            );
            ui.horizontal(|ui| {
                if ui.button("Browse...").clicked() {
                    actions.pick_ytdlp_cache_dir = true;
                }
                if !ytdlp.cache_dir.trim().is_empty() && ui.button("Default").clicked() {
                    ytdlp.cache_dir.clear();
                    state.cached_yt_cache_stats = None;
                }
                if ui.button("Open").clicked() {
                    actions.open_ytdlp_cache_dir = true;
                }
            });
            ui.end_row();

            ui.label("Clip Cache Limit:");
            let cur_limit = ytdlp.effective_cache_limit();
            let is_custom = !YtdlpCacheLimit::PRESETS.contains(&cur_limit);
            let limit_label = if is_custom {
                format!("Custom ({})", cur_limit.label())
            } else {
                cur_limit.label()
            };
            egui::ComboBox::from_id_salt("ytdlp_cache_limit")
                .selected_text(limit_label)
                .width(210.0)
                .show_ui(ui, |ui| {
                    for preset in YtdlpCacheLimit::PRESETS {
                        if ui
                            .selectable_label(cur_limit == preset, preset.label())
                            .clicked()
                        {
                            ytdlp.set_cache_limit(preset);
                            actions.enforce_ytdlp_cache_limit = true;
                        }
                    }
                    let custom_default = match cur_limit {
                        YtdlpCacheLimit::MaxMb(mb) if mb >= 1024 => ((mb + 512) / 1024).max(1),
                        _ => 4,
                    };
                    if ui
                        .selectable_label(is_custom, "Custom (GB)...")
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
                        actions.enforce_ytdlp_cache_limit = true;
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
                        actions.enforce_ytdlp_cache_limit = true;
                    }
                }
                let (cnt, bytes) = *state
                    .cached_yt_cache_stats
                    .get_or_insert_with(|| cache_dir_stats(yt_cache_dir));
                ui.label(
                    egui::RichText::new(format!(
                        "{cnt} clip(s) · {}",
                        format_cache_bytes(bytes)
                    ))
                    .small()
                    .color(tokens.text_muted),
                );
                if cnt > 0 && ui.button("Clear Cache").clicked() {
                    actions.clear_ytdlp_cache = true;
                }
            });
            ui.end_row();
        });
    ui.add_space(6.0);

    let (ff_ok, yt_ok, mpv_ok, missing_any) = {
        let fallback_tools = std::path::Path::new("tools");
        let tool_status = state
            .cached_tools_status
            .get_or_insert_with(|| detect_external_tools(&ytdlp.ytdlp_path, fallback_tools));
        (
            tool_status.has_ffmpeg_pair(),
            tool_status.ytdlp.is_some(),
            tool_status.has_mpv(),
            !tool_status.has_all_media_tools(),
        )
    };
    ui.horizontal_wrapped(|ui| {
        let ff_text = if ff_ok {
            "FFmpeg + FFprobe: Ready"
        } else {
            "FFmpeg + FFprobe: Missing"
        };
        ui.label(
            egui::RichText::new(ff_text)
                .small()
                .color(if ff_ok { tokens.success } else { tokens.danger }),
        );
        ui.label(egui::RichText::new("·").small().weak());
        let yt_text = if yt_ok {
            "yt-dlp: Ready"
        } else {
            "yt-dlp: Missing"
        };
        ui.label(
            egui::RichText::new(yt_text)
                .small()
                .color(if yt_ok { tokens.success } else { tokens.danger }),
        );
        ui.label(egui::RichText::new("·").small().weak());
        let mpv_text = if mpv_ok {
            "libmpv: Ready"
        } else {
            "libmpv: Missing"
        };
        ui.label(
            egui::RichText::new(mpv_text)
                .small()
                .color(if mpv_ok { tokens.success } else { tokens.danger }),
        );
    });

    ui.horizontal(|ui| {
        let btn_label = if state.tools_installing {
            "Installing Tools..."
        } else if missing_any {
            "Download & Install Missing Tools"
        } else {
            "Update FFmpeg / yt-dlp / libmpv"
        };
        if ui
            .add_enabled(!state.tools_installing, egui::Button::new(btn_label))
            .on_hover_text("Downloads official FFmpeg (LGPL), yt-dlp, and/or libmpv into Kassette's tools folder")
            .clicked()
        {
            if missing_any {
                actions.install_missing_tools = true;
            } else {
                actions.update_ytdlp = true;
            }
        }
        if ui.button("Open Tools Folder").clicked() {
            actions.open_tools_folder = true;
        }
    });
    if let Some(ref status_msg) = state.tools_install_status {
        ui.label(egui::RichText::new(status_msg).small().color(tokens.text_muted));
    }
}

