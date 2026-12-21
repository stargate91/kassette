use crate::musicbrainz::MbReleaseCandidate;
use eframe::egui;
use rb_core::Track;
use rb_library::masstagger::{
    CaseTransform, MasstaggerRule, compute_masstagger_updates,
};
use rb_library::ops::{ConverterFormat, preview_target_path};
use rb_titlefmt::{QueryExpr, TitleFormat};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Default)]
pub struct AutoplaylistDialog {
    pub open: bool,
    pub editing_playlist_idx: Option<usize>,
    pub name: String,
    pub query: String,
}

#[derive(Default)]
pub struct RenamePlaylistDialog {
    pub open: bool,
    pub playlist_idx: Option<usize>,
    pub name: String,
}

pub struct FileOpsDialog {
    pub open: bool,
    pub target_dir: String,
    pub pattern: String,
    pub tracks: Vec<Track>,
}

impl Default for FileOpsDialog {
    fn default() -> Self {
        Self {
            open: false,
            target_dir: String::new(),
            pattern: "%album artist%/%album%/[%discnumber%.]%tracknumber% - %title%".into(),
            tracks: Vec::new(),
        }
    }
}

pub struct ConverterDialog {
    pub open: bool,
    pub output_dir: String,
    pub format: ConverterFormat,
    pub tracks: Vec<Track>,
}

impl Default for ConverterDialog {
    fn default() -> Self {
        Self {
            open: false,
            output_dir: String::new(),
            format: ConverterFormat::Flac,
            tracks: Vec::new(),
        }
    }
}

#[derive(Default)]
pub struct OpenLocationDialog {
    pub open: bool,
    pub url: String,
    pub name: String,
}

const AUTOPLAYLIST_CHIPS: &[(&str, &str)] = &[
    ("Genre", "%genre% HAS Rock"),
    ("Rating >= 4", "%rating% GREATER 3"),
    ("Unplayed", "%play_count% EQUAL 0"),
    ("Top Played", "%play_count% GREATER 5"),
    ("Lossless FLAC", "%codec% IS FLAC"),
    ("AND", "AND"),
    ("OR", "OR"),
    ("NOT", "NOT"),
];

pub fn show_autoplaylist_dialog(
    ctx: &egui::Context,
    dlg: &mut AutoplaylistDialog,
    tracks: &[Track],
) -> Option<(Option<usize>, String, String)> {
    if !dlg.open {
        return None;
    }
    let mut submitted = None;
    let mut open = dlg.open;
    let is_edit = dlg.editing_playlist_idx.is_some();
    let title = if is_edit {
        "Edit Autoplaylist"
    } else {
        "New Autoplaylist"
    };
    egui::Window::new(title)
        .open(&mut open)
        .default_size([480.0, 230.0])
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Name:");
                ui.add_sized([390.0, 22.0], egui::TextEdit::singleline(&mut dlg.name));
            });
            ui.horizontal(|ui| {
                ui.label("Query:");
                ui.add_sized(
                    [390.0, 22.0],
                    egui::TextEdit::singleline(&mut dlg.query)
                        .hint_text("%genre% HAS Rock AND %rating% GREATER 3"),
                );
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("Insert:").small().weak());
                for &(label, snippet) in AUTOPLAYLIST_CHIPS {
                    if ui.small_button(label).clicked() {
                        if !dlg.query.is_empty() && !dlg.query.ends_with(' ') {
                            dlg.query.push(' ');
                        }
                        dlg.query.push_str(snippet);
                    }
                }
            });
            let valid = QueryExpr::parse(&dlg.query);
            match &valid {
                Ok(Some(expr)) => {
                    let count = tracks.iter().filter(|t| expr.matches(t)).count();
                    ui.label(
                        egui::RichText::new(format!("Matches: {count} track(s)"))
                            .small()
                            .color(egui::Color32::from_rgb(100, 210, 140)),
                    );
                }
                Ok(None) => {
                    ui.label(egui::RichText::new("Enter a filter query.").small().weak());
                }
                Err(err) => {
                    ui.colored_label(egui::Color32::LIGHT_RED, format!("Syntax error: {err}"));
                }
            }
            ui.separator();
            ui.horizontal(|ui| {
                let can_submit =
                    !dlg.name.trim().is_empty() && matches!(valid, Ok(Some(_)));
                let btn_lbl = if is_edit { "Save" } else { "Create" };
                if ui.add_enabled(can_submit, egui::Button::new(btn_lbl)).clicked() {
                    submitted = Some((
                        dlg.editing_playlist_idx,
                        dlg.name.trim().to_string(),
                        dlg.query.trim().to_string(),
                    ));
                }
            });
        });
    if submitted.is_some() || !open {
        dlg.open = false;
        dlg.editing_playlist_idx = None;
    } else {
        dlg.open = open;
    }
    submitted
}

pub fn show_rename_playlist_dialog(
    ctx: &egui::Context,
    dlg: &mut RenamePlaylistDialog,
) -> Option<(usize, String)> {
    if !dlg.open {
        return None;
    }
    let Some(idx) = dlg.playlist_idx else {
        dlg.open = false;
        return None;
    };
    let mut result = None;
    let mut open = dlg.open;
    egui::Window::new("Rename Playlist")
        .open(&mut open)
        .default_size([320.0, 110.0])
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Name:");
                let resp = ui.text_edit_singleline(&mut dlg.name);
                let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if enter && !dlg.name.trim().is_empty() {
                    result = Some((idx, dlg.name.trim().to_string()));
                }
            });
            ui.separator();
            let valid = !dlg.name.trim().is_empty();
            if ui.add_enabled(valid, egui::Button::new("Rename")).clicked() {
                result = Some((idx, dlg.name.trim().to_string()));
            }
        });
    if result.is_some() || !open {
        dlg.open = false;
        dlg.playlist_idx = None;
    } else {
        dlg.open = open;
    }
    result
}

pub fn show_file_ops_dialog(
    ctx: &egui::Context,
    dlg: &mut FileOpsDialog,
) -> Option<(PathBuf, TitleFormat, Vec<Track>)> {
    if !dlg.open {
        return None;
    }
    let mut run_job = None;
    let mut open = dlg.open;
    egui::Window::new("File Operations — Rename / Move")
        .open(&mut open)
        .default_size([620.0, 360.0])
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Base Folder:");
                ui.add_sized([360.0, 20.0], egui::TextEdit::singleline(&mut dlg.target_dir));
                if ui.button("Browse...").clicked()
                    && let Some(dir) = rfd::FileDialog::new().pick_folder()
                {
                    dlg.target_dir = dir.to_string_lossy().into_owned();
                }
            });
            ui.horizontal(|ui| {
                ui.label("Pattern:");
                ui.add_sized([460.0, 20.0], egui::TextEdit::singleline(&mut dlg.pattern));
            });

            let compiled = TitleFormat::compile(&dlg.pattern);
            if let Err(ref e) = compiled {
                ui.colored_label(egui::Color32::LIGHT_RED, format!("Pattern error: {e}"));
            }

            ui.separator();
            ui.strong("Preview:");
            let base = PathBuf::from(dlg.target_dir.trim());
            egui::ScrollArea::vertical().max_height(190.0).show(ui, |ui| {
                if let Ok(ref tf) = compiled {
                    for t in dlg.tracks.iter().take(30) {
                        let dest = preview_target_path(t, &base, tf);
                        ui.label(
                            egui::RichText::new(format!(
                                "{}  ->  {}",
                                t.path.file_name().and_then(|s| s.to_str()).unwrap_or(""),
                                dest.display()
                            ))
                            .small()
                            .monospace(),
                        );
                    }
                }
            });

            ui.separator();
            let ready = !dlg.target_dir.trim().is_empty() && compiled.is_ok() && !dlg.tracks.is_empty();
            if ui.add_enabled(ready, egui::Button::new("Execute Move / Rename")).clicked()
                && let Ok(tf) = compiled
            {
                run_job = Some((base, tf, dlg.tracks.clone()));
            }
        });
    if run_job.is_some() {
        dlg.open = false;
    } else {
        dlg.open = open;
    }
    run_job
}

pub fn show_converter_dialog(
    ctx: &egui::Context,
    dlg: &mut ConverterDialog,
) -> Option<(PathBuf, ConverterFormat, Vec<Track>)> {
    if !dlg.open {
        return None;
    }
    let mut run_job = None;
    let mut open = dlg.open;
    egui::Window::new("Converter (Batch Audio Transcode)")
        .open(&mut open)
        .default_size([500.0, 240.0])
        .show(ctx, |ui| {
            ui.label(format!("Selected tracks: {}", dlg.tracks.len()));
            ui.horizontal(|ui| {
                ui.label("Output Folder:");
                ui.add_sized([280.0, 20.0], egui::TextEdit::singleline(&mut dlg.output_dir));
                if ui.button("Browse...").clicked()
                    && let Some(dir) = rfd::FileDialog::new().pick_folder()
                {
                    dlg.output_dir = dir.to_string_lossy().into_owned();
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Format:");
                for fmt in [
                    ConverterFormat::Flac,
                    ConverterFormat::Mp3Lame,
                    ConverterFormat::Opus,
                    ConverterFormat::AacM4a,
                    ConverterFormat::Wav,
                ] {
                    ui.radio_value(&mut dlg.format, fmt, fmt.label());
                }
            });
            ui.separator();
            let ready = !dlg.output_dir.trim().is_empty() && !dlg.tracks.is_empty();
            if ui.add_enabled(ready, egui::Button::new("Start Conversion")).clicked() {
                run_job = Some((
                    PathBuf::from(dlg.output_dir.trim()),
                    dlg.format,
                    dlg.tracks.clone(),
                ));
            }
        });
    if run_job.is_some() {
        dlg.open = false;
    } else {
        dlg.open = open;
    }
    run_job
}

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
                            [380.0, 20.0],
                            egui::TextEdit::singleline(&mut dlg.filename_pattern),
                        );
                    });
                }
                MasstaggerMode::FormatFromValue => {
                    ui.horizontal(|ui| {
                        ui.label("Target Field:");
                        ui.add_sized(
                            [140.0, 20.0],
                            egui::TextEdit::singleline(&mut dlg.format_target_field),
                        );
                        ui.label("TitleFormat:");
                        ui.add_sized(
                            [260.0, 20.0],
                            egui::TextEdit::singleline(&mut dlg.format_pattern),
                        );
                    });
                }
                MasstaggerMode::AutoTrackNumber => {
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut dlg.auto_num_reset_disc, "Reset numbering per disc");
                        ui.checkbox(&mut dlg.auto_num_zero_pad, "Zero-pad (01, 02...)");
                    });
                }
                MasstaggerMode::CaseConvert => {
                    ui.horizontal(|ui| {
                        ui.label("Field:");
                        ui.add_sized(
                            [140.0, 20.0],
                            egui::TextEdit::singleline(&mut dlg.case_field),
                        );
                        for mode in CaseTransform::ALL {
                            ui.radio_value(&mut dlg.case_mode, mode, mode.label());
                        }
                    });
                }
                MasstaggerMode::SearchReplace => {
                    ui.horizontal(|ui| {
                        ui.label("Field:");
                        ui.add_sized(
                            [110.0, 20.0],
                            egui::TextEdit::singleline(&mut dlg.replace_field),
                        );
                        ui.label("Find:");
                        ui.add_sized(
                            [130.0, 20.0],
                            egui::TextEdit::singleline(&mut dlg.replace_find),
                        );
                        ui.label("Replace:");
                        ui.add_sized(
                            [130.0, 20.0],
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
                ui.colored_label(egui::Color32::from_rgb(235, 100, 95), err);
            }

            ui.separator();
            ui.strong(format!("Preview ({} change(s)):", updates.len()));
            egui::ScrollArea::vertical()
                .id_salt("masstagger_preview_scroll")
                .max_height(175.0)
                .show(ui, |ui| {
                    if updates.is_empty() {
                        ui.colored_label(egui::Color32::GRAY, "No pending tag changes.");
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

pub fn show_open_location_dialog(
    ctx: &egui::Context,
    dlg: &mut OpenLocationDialog,
) -> Option<(String, Option<String>)> {
    if !dlg.open {
        return None;
    }
    let mut submitted = None;
    let mut open = dlg.open;
    egui::Window::new("Open Location (HTTP Radio / Stream)")
        .open(&mut open)
        .default_size([440.0, 140.0])
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("URL:");
                ui.add_sized(
                    [360.0, 20.0],
                    egui::TextEdit::singleline(&mut dlg.url)
                        .hint_text("https://stream.example.com/radio.mp3"),
                );
            });
            ui.horizontal(|ui| {
                ui.label("Title (opt):");
                ui.add_sized(
                    [360.0, 20.0],
                    egui::TextEdit::singleline(&mut dlg.name).hint_text("Optional Station Name"),
                );
            });
            ui.separator();
            let valid = dlg.url.trim().starts_with("http://") || dlg.url.trim().starts_with("https://");
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(valid, egui::Button::new("Add & Play"))
                    .clicked()
                {
                    let name = dlg.name.trim();
                    submitted = Some((
                        dlg.url.trim().to_string(),
                        (!name.is_empty()).then(|| name.to_string()),
                    ));
                }
            });
        });
    if submitted.is_some() || !open {
        dlg.open = false;
    } else {
        dlg.open = open;
    }
    submitted
}

#[derive(Default)]
pub struct DrReportDialog {
    pub open: bool,
    pub title: String,
    pub summary: Option<rb_audio::AlbumDrSummary>,
}

pub fn format_dr_report_text(title: &str, summary: &rb_audio::AlbumDrSummary) -> String {
    let mut out = format!(
        "Kassette Dynamic Range Analysis: {title}\nOfficial DR Value: DR{}\nExact Mean DR: {:.2} dB\n\n",
        summary.album_dr, summary.album_dr_exact
    );
    out.push_str("DR   | Peak     | RMS (Top 20%) | Track\n");
    out.push_str("-----+----------+---------------+----------------------------------------\n");
    for t in &summary.tracks {
        out.push_str(&format!(
            "DR{:<2} | {:>6.2} dB | {:>10.2} dB | {}\n",
            t.dr_score, t.peak_dbfs, t.rms_top20_dbfs, t.title
        ));
    }
    out
}

pub fn show_dr_report_dialog(ctx: &egui::Context, dlg: &mut DrReportDialog) {
    if !dlg.open {
        return;
    }
    let Some(ref summary) = dlg.summary else {
        dlg.open = false;
        return;
    };
    let mut open = dlg.open;
    let heading = if dlg.title.is_empty() {
        "Dynamic Range Analysis".to_string()
    } else {
        format!("Dynamic Range — {}", dlg.title)
    };
    egui::Window::new(heading)
        .open(&mut open)
        .default_size([560.0, 340.0])
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                let badge_col = match summary.album_dr {
                    12..=40 => egui::Color32::from_rgb(76, 195, 118),
                    8..=11 => egui::Color32::from_rgb(235, 185, 65),
                    _ => egui::Color32::from_rgb(235, 95, 95),
                };
                ui.label(
                    egui::RichText::new(format!("DR{}", summary.album_dr))
                        .heading()
                        .strong()
                        .color(badge_col),
                );
                ui.label(format!(
                    "Exact mean: {:.2} dB across {} track(s)",
                    summary.album_dr_exact,
                    summary.tracks.len()
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Save .txt...").clicked()
                        && let Some(dest) = rfd::FileDialog::new()
                            .set_file_name("dr_report.txt")
                            .save_file()
                    {
                        let txt = format_dr_report_text(&dlg.title, summary);
                        let _ = std::fs::write(dest, txt);
                    }
                    if ui.button("Copy Report").clicked() {
                        let txt = format_dr_report_text(&dlg.title, summary);
                        ctx.copy_text(txt);
                    }
                });
            });
            ui.separator();
            egui::ScrollArea::vertical().show(ui, |ui| {
                egui::Grid::new("dr_report_grid")
                    .num_columns(4)
                    .striped(true)
                    .show(ui, |ui| {
                        ui.strong("DR");
                        ui.strong("Peak");
                        ui.strong("RMS (Top 20%)");
                        ui.strong("Track");
                        ui.end_row();
                        for t in &summary.tracks {
                            let col = match t.dr_score {
                                12..=40 => egui::Color32::from_rgb(76, 195, 118),
                                8..=11 => egui::Color32::from_rgb(235, 185, 65),
                                _ => egui::Color32::from_rgb(235, 95, 95),
                            };
                            ui.colored_label(col, format!("DR{}", t.dr_score));
                            ui.label(format!("{:.2} dB", t.peak_dbfs));
                            ui.label(format!("{:.2} dB", t.rms_top20_dbfs));
                            ui.label(&t.title);
                            ui.end_row();
                        }
                    });
            });
        });
    dlg.open = open;
}

pub(crate) struct MusicBrainzDialog {
    pub(crate) open: bool,
    pub(crate) artist_query: String,
    pub(crate) album_query: String,
    pub(crate) tracks: Vec<Track>,
    pub(crate) searching: bool,
    pub(crate) fetching_detail: bool,
    pub(crate) fetch_cover: bool,
    pub(crate) candidates: Vec<MbReleaseCandidate>,
    pub(crate) selected_mbid: Option<String>,
    pub(crate) detail: Option<(MbReleaseCandidate, Option<Vec<u8>>)>,
    pub(crate) error: Option<String>,
}

impl Default for MusicBrainzDialog {
    fn default() -> Self {
        Self {
            open: false,
            artist_query: String::new(),
            album_query: String::new(),
            tracks: Vec::new(),
            searching: false,
            fetching_detail: false,
            fetch_cover: true,
            candidates: Vec::new(),
            selected_mbid: None,
            detail: None,
            error: None,
        }
    }
}

pub(crate) enum MbDialogAction {
    Search { artist: String, album: String },
    FetchDetail { mbid: String, fetch_cover: bool },
    Apply {
        tracks: Vec<Track>,
        release: MbReleaseCandidate,
        cover_bytes: Option<Vec<u8>>,
    },
}

pub(crate) fn show_musicbrainz_dialog(
    ctx: &egui::Context,
    dlg: &mut MusicBrainzDialog,
) -> Option<MbDialogAction> {
    if !dlg.open {
        return None;
    }
    let mut action = None;
    let mut open = dlg.open;

    egui::Window::new("MusicBrainz & Cover Art Archive Lookup")
        .open(&mut open)
        .default_size([660.0, 440.0])
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Artist:");
                ui.add_sized([180.0, 20.0], egui::TextEdit::singleline(&mut dlg.artist_query));
                ui.label("Album:");
                ui.add_sized([200.0, 20.0], egui::TextEdit::singleline(&mut dlg.album_query));
                if ui
                    .add_enabled(!dlg.searching, egui::Button::new("Search"))
                    .clicked()
                {
                    action = Some(MbDialogAction::Search {
                        artist: dlg.artist_query.clone(),
                        album: dlg.album_query.clone(),
                    });
                }
                if dlg.searching || dlg.fetching_detail {
                    ui.spinner();
                }
            });
            ui.horizontal(|ui| {
                ui.checkbox(
                    &mut dlg.fetch_cover,
                    "Also download & embed front cover from Cover Art Archive",
                );
                ui.label(
                    egui::RichText::new(format!("({} local track(s))", dlg.tracks.len()))
                        .small()
                        .weak(),
                );
            });

            if let Some(ref err) = dlg.error {
                ui.colored_label(egui::Color32::from_rgb(235, 100, 95), err);
            }
            ui.separator();

            ui.columns(2, |cols| {
                cols[0].strong("Release Candidates");
                egui::ScrollArea::vertical()
                    .id_salt("mb_candidates_scroll")
                    .max_height(260.0)
                    .show(&mut cols[0], |ui| {
                        for c in &dlg.candidates {
                            let selected = dlg.selected_mbid.as_deref() == Some(c.mbid.as_str());
                            let lbl = format!(
                                "{} — {} [{} · {} · {} trk]",
                                c.artist, c.title, c.date, c.country, c.track_count
                            );
                            if ui.selectable_label(selected, lbl).clicked() {
                                dlg.selected_mbid = Some(c.mbid.clone());
                                action = Some(MbDialogAction::FetchDetail {
                                    mbid: c.mbid.clone(),
                                    fetch_cover: dlg.fetch_cover,
                                });
                            }
                        }
                    });

                cols[1].strong("Matched Track Preview");
                egui::ScrollArea::vertical()
                    .id_salt("mb_detail_scroll")
                    .max_height(260.0)
                    .show(&mut cols[1], |ui| {
                        if let Some((ref rel, ref cov)) = dlg.detail {
                            let cov_note = cov
                                .as_ref()
                                .map(|b| format!("Cover: {:.0} KB", b.len() as f32 / 1024.0))
                                .unwrap_or_else(|| "No cover downloaded".into());
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} · {} · {}",
                                    rel.label, rel.date, cov_note
                                ))
                                .small()
                                .weak(),
                            );
                            ui.separator();
                            for (idx, t) in rel.tracks.iter().enumerate() {
                                let local_title = dlg
                                    .tracks
                                    .get(idx)
                                    .and_then(|lt| lt.tags.get_first("TITLE"))
                                    .unwrap_or("-");
                                let len_str = t
                                    .length_ms
                                    .map(|ms| format!(" ({})", rb_core::format_duration_ms(ms)))
                                    .unwrap_or_default();
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{}. {}{}  <-  {}",
                                        t.number, t.title, len_str, local_title
                                    ))
                                    .small(),
                                );
                            }
                        } else {
                            ui.colored_label(
                                egui::Color32::GRAY,
                                "Select a release on the left to inspect tracks.",
                            );
                        }
                    });
            });

            ui.separator();
            let can_apply = dlg.detail.is_some() && !dlg.tracks.is_empty() && !dlg.fetching_detail;
            if ui
                .add_enabled(can_apply, egui::Button::new("Apply Tags & Cover"))
                .clicked()
                && let Some((ref release, ref cover_bytes)) = dlg.detail
            {
                action = Some(MbDialogAction::Apply {
                    tracks: dlg.tracks.clone(),
                    release: release.clone(),
                    cover_bytes: cover_bytes.clone(),
                });
            }
        });

    if matches!(action, Some(MbDialogAction::Apply { .. })) {
        dlg.open = false;
    } else {
        dlg.open = open;
    }
    action
}

