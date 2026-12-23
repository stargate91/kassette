use super::{PrefActions, PreferencesState};
use crate::theme::ThemeTokens;
use eframe::egui;
use rb_services::acoustid::AcoustIdConfig;
use rb_services::tools_install::detect_external_tools;
use rb_services::ytdlp::{YtdlpConfig, YtdlpVideoQuality};
use std::path::PathBuf;

pub(super) fn show_library_tab(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    roots: &[PathBuf],
    acoustid: &mut AcoustIdConfig,
    ytdlp: &mut YtdlpConfig,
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
        .max_height(150.0)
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
        });
    ui.checkbox(
        &mut ytdlp.keep_clips_forever,
        "Keep downloaded YouTube clips permanently in cache (disable 2 GiB auto-eviction)",
    );
    ui.add_space(6.0);

    let (ff_ok, yt_ok, missing_any) = {
        let fallback_tools = std::path::Path::new("tools");
        let tool_status = state
            .cached_tools_status
            .get_or_insert_with(|| detect_external_tools(&ytdlp.ytdlp_path, fallback_tools));
        (
            tool_status.has_ffmpeg_pair(),
            tool_status.ytdlp.is_some(),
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
    });

    ui.horizontal(|ui| {
        let btn_label = if state.tools_installing {
            "Installing Tools..."
        } else if missing_any {
            "Download & Install Missing Tools"
        } else {
            "Update FFmpeg / yt-dlp"
        };
        if ui
            .add_enabled(!state.tools_installing, egui::Button::new(btn_label))
            .on_hover_text("Downloads official FFmpeg (LGPL) and/or yt-dlp into Kassette's tools folder")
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

