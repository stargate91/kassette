use crate::theme::ThemeTokens;
use eframe::egui;
use rb_core::Track;
use rb_library::masstagger::{CaseTransform, MasstaggerRule, compute_masstagger_updates};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MasstaggerMode {
    #[default]
    GuessFromFilename,
    FormatFromValue,
    AutoTrackNumber,
    CaseConvert,
    SearchReplace,
    FixedFields,
}

impl MasstaggerMode {
    pub const ALL: [Self; 6] = [
        Self::GuessFromFilename,
        Self::FormatFromValue,
        Self::AutoTrackNumber,
        Self::CaseConvert,
        Self::SearchReplace,
        Self::FixedFields,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::GuessFromFilename => "Guess Filename",
            Self::FormatFromValue => "Format from Value",
            Self::AutoTrackNumber => "Auto Track #",
            Self::CaseConvert => "Case Convert",
            Self::SearchReplace => "Search & Replace",
            Self::FixedFields => "Fixed Fields",
        }
    }
}

pub struct MasstaggerDialog {
    pub open: bool,
    pub mode: MasstaggerMode,
    pub filename_pattern: String,
    pub format_target_field: String,
    pub format_pattern: String,
    pub auto_num_reset_disc: bool,
    pub auto_num_zero_pad: bool,
    pub case_field: String,
    pub case_mode: CaseTransform,
    pub replace_field: String,
    pub replace_find: String,
    pub replace_with: String,
    pub replace_case_sensitive: bool,
    pub set_artist: String,
    pub set_album: String,
    pub set_album_artist: String,
    pub set_date: String,
    pub set_genre: String,
    pub tracks: Vec<Track>,
}

impl Default for MasstaggerDialog {
    fn default() -> Self {
        Self {
            open: false,
            mode: MasstaggerMode::GuessFromFilename,
            filename_pattern: "%tracknumber% - %title%".into(),
            format_target_field: "ALBUM ARTIST".into(),
            format_pattern: "%artist%".into(),
            auto_num_reset_disc: true,
            auto_num_zero_pad: true,
            case_field: "TITLE".into(),
            case_mode: CaseTransform::TitleCase,
            replace_field: "TITLE".into(),
            replace_find: String::new(),
            replace_with: String::new(),
            replace_case_sensitive: false,
            set_artist: String::new(),
            set_album: String::new(),
            set_album_artist: String::new(),
            set_date: String::new(),
            set_genre: String::new(),
            tracks: Vec::new(),
        }
    }
}

pub enum MasstaggerAction {
    ApplyBatch(Vec<(Track, HashMap<String, String>)>),
}

pub fn show_masstagger_dialog(
    ctx: &egui::Context,
    dlg: &mut MasstaggerDialog,
    tokens: &ThemeTokens,
) -> Option<MasstaggerAction> {
    if !dlg.open {
        return None;
    }
    let mut action = None;
    let mut open = dlg.open;

    egui::Window::new("Masstagger — Batch Tag Editor")
        .open(&mut open)
        .default_size([620.0, 410.0])
        .show(ctx, |ui| {
            ui.label(format!("Selected tracks: {}", dlg.tracks.len()));
            ui.horizontal_wrapped(|ui| {
                for m in MasstaggerMode::ALL {
                    ui.selectable_value(&mut dlg.mode, m, m.label());
                }
            });
            ui.separator();

            let mut fixed_map = HashMap::new();
            let mut pattern_err: Option<String> = None;

            match dlg.mode {
                MasstaggerMode::GuessFromFilename => {
                    ui.horizontal(|ui| {
                        ui.label("Pattern:");
                        ui.add_sized(
                            [ui.available_width().max(120.0), 20.0],
                            egui::TextEdit::singleline(&mut dlg.filename_pattern),
                        );
                    });
                }
                MasstaggerMode::FormatFromValue => {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Target Field:");
                        ui.add_sized(
                            [130.0, 20.0],
                            egui::TextEdit::singleline(&mut dlg.format_target_field),
                        );
                        ui.label("TitleFormat:");
                        ui.add_sized(
                            [ui.available_width().clamp(140.0, 260.0), 20.0],
                            egui::TextEdit::singleline(&mut dlg.format_pattern),
                        );
                    });
                }
                MasstaggerMode::AutoTrackNumber => {
                    ui.horizontal_wrapped(|ui| {
                        ui.checkbox(&mut dlg.auto_num_reset_disc, "Reset numbering per disc");
                        ui.checkbox(&mut dlg.auto_num_zero_pad, "Zero-pad (01, 02...)");
                    });
                }
                MasstaggerMode::CaseConvert => {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Field:");
                        ui.add_sized(
                            [130.0, 20.0],
                            egui::TextEdit::singleline(&mut dlg.case_field),
                        );
                        for mode in CaseTransform::ALL {
                            ui.radio_value(&mut dlg.case_mode, mode, mode.label());
                        }
                    });
                }
                MasstaggerMode::SearchReplace => {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Field:");
                        ui.add_sized(
                            [105.0, 20.0],
                            egui::TextEdit::singleline(&mut dlg.replace_field),
                        );
                        ui.label("Find:");
                        ui.add_sized(
                            [125.0, 20.0],
                            egui::TextEdit::singleline(&mut dlg.replace_find),
                        );
                        ui.label("Replace:");
                        ui.add_sized(
                            [125.0, 20.0],
                            egui::TextEdit::singleline(&mut dlg.replace_with),
                        );
                    });
                    ui.checkbox(&mut dlg.replace_case_sensitive, "Case sensitive");
                }
                MasstaggerMode::FixedFields => {
                    egui::Grid::new("masstagger_fields")
                        .num_columns(2)
                        .show(ui, |ui| {
                            ui.label("Artist (blank = keep):");
                            ui.text_edit_singleline(&mut dlg.set_artist);
                            ui.end_row();
                            ui.label("Album:");
                            ui.text_edit_singleline(&mut dlg.set_album);
                            ui.end_row();
                            ui.label("Album Artist:");
                            ui.text_edit_singleline(&mut dlg.set_album_artist);
                            ui.end_row();
                            ui.label("Date:");
                            ui.text_edit_singleline(&mut dlg.set_date);
                            ui.end_row();
                            ui.label("Genre:");
                            ui.text_edit_singleline(&mut dlg.set_genre);
                            ui.end_row();
                        });
                    for (k, v) in [
                        ("ARTIST", &dlg.set_artist),
                        ("ALBUM", &dlg.set_album),
                        ("ALBUM ARTIST", &dlg.set_album_artist),
                        ("DATE", &dlg.set_date),
                        ("GENRE", &dlg.set_genre),
                    ] {
                        if !v.trim().is_empty() {
                            fixed_map.insert(k.to_string(), v.trim().to_string());
                        }
                    }
                }
            }

            let rule = match dlg.mode {
                MasstaggerMode::GuessFromFilename => MasstaggerRule::GuessFromFilename {
                    pattern: &dlg.filename_pattern,
                },
                MasstaggerMode::FormatFromValue => MasstaggerRule::FormatFromValue {
                    target_field: &dlg.format_target_field,
                    titlefmt_pattern: &dlg.format_pattern,
                },
                MasstaggerMode::AutoTrackNumber => MasstaggerRule::AutoTrackNumber {
                    reset_per_disc: dlg.auto_num_reset_disc,
                    zero_pad: dlg.auto_num_zero_pad,
                },
                MasstaggerMode::CaseConvert => MasstaggerRule::CaseConvert {
                    field: &dlg.case_field,
                    mode: dlg.case_mode,
                },
                MasstaggerMode::SearchReplace => MasstaggerRule::SearchReplace {
                    field: &dlg.replace_field,
                    find: &dlg.replace_find,
                    replace: &dlg.replace_with,
                    case_sensitive: dlg.replace_case_sensitive,
                },
                MasstaggerMode::FixedFields => MasstaggerRule::SetFixedFields(&fixed_map),
            };

            let updates = match compute_masstagger_updates(&dlg.tracks, &rule) {
                Ok(u) => u,
                Err(e) => {
                    pattern_err = Some(e);
                    Vec::new()
                }
            };

            if let Some(err) = pattern_err {
                ui.colored_label(tokens.danger, err);
            }

            ui.separator();
            ui.strong(format!("Preview ({} change(s)):", updates.len()));
            egui::ScrollArea::vertical()
                .id_salt("masstagger_preview_scroll")
                .max_height(175.0)
                .show(ui, |ui| {
                    if updates.is_empty() {
                        ui.colored_label(tokens.text_muted, "No pending tag changes.");
                    } else {
                        for (t, changes) in &updates {
                            let label = t
                                .path
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("track");
                            let summary: Vec<String> = changes
                                .iter()
                                .map(|(k, v)| format!("{k}={v}"))
                                .collect();
                            ui.label(
                                egui::RichText::new(format!("{label} -> {}", summary.join(", ")))
                                    .small()
                                    .monospace(),
                            );
                        }
                    }
                });

            ui.separator();
            if ui
                .add_enabled(!updates.is_empty(), egui::Button::new("Apply & Save Tags"))
                .clicked()
            {
                action = Some(MasstaggerAction::ApplyBatch(updates));
            }
        });

    if action.is_some() {
        dlg.open = false;
    } else {
        dlg.open = open;
    }
    action
}

