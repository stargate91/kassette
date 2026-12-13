use eframe::egui;
use rb_core::Track;
use rb_library::masstagger::guess_tags_from_filename;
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

pub struct MasstaggerDialog {
    pub open: bool,
    pub mode_guess_from_filename: bool,
    pub filename_pattern: String,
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
            mode_guess_from_filename: true,
            filename_pattern: "%tracknumber% - %title%".into(),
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
        .default_size([560.0, 360.0])
        .show(ctx, |ui| {
            ui.label(format!("Selected tracks: {}", dlg.tracks.len()));
            ui.horizontal(|ui| {
                ui.selectable_value(
                    &mut dlg.mode_guess_from_filename,
                    true,
                    "Guess Values from Filename",
                );
                ui.selectable_value(&mut dlg.mode_guess_from_filename, false, "Set Fixed Fields");
            });
            ui.separator();

            let mut updates: Vec<(Track, HashMap<String, String>)> = Vec::new();
            if dlg.mode_guess_from_filename {
                ui.horizontal(|ui| {
                    ui.label("Pattern:");
                    ui.add_sized(
                        [340.0, 20.0],
                        egui::TextEdit::singleline(&mut dlg.filename_pattern),
                    );
                });
                ui.strong("Preview:");
                egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                    for t in &dlg.tracks {
                        let stem = t
                            .path
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("");
                        if let Some(guessed) =
                            guess_tags_from_filename(stem, &dlg.filename_pattern)
                        {
                            let summary: Vec<String> =
                                guessed.iter().map(|(k, v)| format!("{k}={v}")).collect();
                            ui.label(
                                egui::RichText::new(format!("{stem} -> {}", summary.join(", ")))
                                    .small()
                                    .monospace(),
                            );
                            updates.push((t.clone(), guessed));
                        } else {
                            ui.colored_label(
                                egui::Color32::GRAY,
                                format!("{stem} -> (no match)"),
                            );
                        }
                    }
                });
            } else {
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

                let mut fixed = HashMap::new();
                for (k, v) in [
                    ("ARTIST", &dlg.set_artist),
                    ("ALBUM", &dlg.set_album),
                    ("ALBUM ARTIST", &dlg.set_album_artist),
                    ("DATE", &dlg.set_date),
                    ("GENRE", &dlg.set_genre),
                ] {
                    if !v.trim().is_empty() {
                        fixed.insert(k.to_string(), v.trim().to_string());
                    }
                }
                if !fixed.is_empty() {
                    for t in &dlg.tracks {
                        updates.push((t.clone(), fixed.clone()));
                    }
                }
            }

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

