use crate::RustbarApp;
use crate::artwork_cache::ArtworkKey;
use crate::panes::PendingAction;
use crate::state::TagEditDraft;
use crate::widgets::draw_rating_stars;
use eframe::egui;
use egui::{Color32, RichText};
use rb_core::{Track, TrackId, format_duration_ms};
use rb_library::ops::export_album_art;

pub(crate) fn show_properties(
    app: &mut RustbarApp,
    action: &mut PendingAction,
    ui: &mut egui::Ui,
) {
    let mut target_tracks = app.selected_tracks();
    if target_tracks.is_empty()
        && let Some(tid) = app.playback.playing_track_id
        && let Some(t) = app.get_track(tid)
    {
        target_tracks.push(t.clone());
    }

    if target_tracks.is_empty() {
        ui.label("Select or play a track to inspect & edit properties.");
        return;
    }

    let target_ids: Vec<TrackId> = target_tracks.iter().map(|t| t.id).collect();
    let is_dirty = app.tag_draft.as_ref().is_some_and(|d| d.dirty);
    if app.tag_draft.is_none()
        || (!is_dirty
            && app
                .tag_draft
                .as_ref()
                .is_some_and(|d| d.track_ids != target_ids))
    {
        app.tag_draft = Some(TagEditDraft::from_tracks(&target_tracks));
    }

    let editing_other = app
        .tag_draft
        .as_ref()
        .is_some_and(|d| d.dirty && d.track_ids != target_ids);

    let track_count = target_tracks.len();
    let first_track = &target_tracks[0];

    ui.horizontal(|ui| {
        let hdr = if track_count == 1 {
            "Properties & Tag Editor".to_string()
        } else {
            format!("Properties ({track_count} tracks)")
        };
        ui.strong(hdr);
        if is_dirty {
            ui.colored_label(Color32::from_rgb(235, 175, 65), "* Unsaved");
        }
        if ui
            .add_enabled(is_dirty, egui::Button::new("Save Tags"))
            .clicked()
            && let Some(ref draft) = app.tag_draft
        {
            action.save_tags = Some(draft.clone());
        }
        if is_dirty && ui.button("Discard").clicked() {
            action.discard_tags = true;
        }
        if ui.button("Scan RG").clicked() {
            if track_count >= 2 {
                action.scan_album_rg_tracks = Some(target_tracks.clone());
            } else {
                action.scan_rg_tracks.push(first_track.clone());
            }
        }
    });
    if editing_other {
        ui.colored_label(
            Color32::from_rgb(235, 175, 65),
            "Editing unsaved tags from previous selection — Save or Discard to switch.",
        );
    }
    ui.separator();

    egui::ScrollArea::vertical().show(ui, |ui| {
        if let Some(ref mut draft) = app.tag_draft {
            egui::Grid::new("tag_edit_grid")
                .num_columns(3)
                .striped(true)
                .show(ui, |ui| {
                    for entry in &mut draft.fields {
                        if entry.removed {
                            continue;
                        }
                        ui.strong(&entry.label);
                        let mut edit = egui::TextEdit::singleline(&mut entry.value);
                        if entry.mixed && !entry.changed {
                            edit = edit.hint_text("<multiple values>");
                        }
                        if ui.add_sized([220.0, 20.0], edit).changed() {
                            entry.changed = true;
                            entry.mixed = false;
                            draft.dirty = true;
                        }
                        if entry.is_custom || (!entry.value.is_empty() || entry.mixed) {
                            if ui
                                .small_button("x")
                                .on_hover_text("Remove field")
                                .clicked()
                            {
                                entry.value.clear();
                                entry.mixed = false;
                                entry.changed = true;
                                if entry.is_custom {
                                    entry.removed = true;
                                }
                                draft.dirty = true;
                            }
                        } else {
                            ui.label("");
                        }
                        ui.end_row();
                    }
                });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add_sized(
                    [110.0, 20.0],
                    egui::TextEdit::singleline(&mut draft.new_key).hint_text("CUSTOM_KEY"),
                );
                ui.add_sized(
                    [150.0, 20.0],
                    egui::TextEdit::singleline(&mut draft.new_value).hint_text("Value"),
                );
                if ui
                    .add_enabled(!draft.new_key.trim().is_empty(), egui::Button::new("+ Field"))
                    .clicked()
                {
                    draft.add_custom_field();
                }
            });
        }

        ui.separator();
        ui.horizontal(|ui| {
            let thumb = app
                .artwork_cache
                .borrow_mut()
                .get_or_request_thumb(&ArtworkKey::for_track(first_track), &first_track.path)
                .map(|(id, _)| id);
            if let Some(tid) = thumb {
                ui.add(egui::Image::new((tid, egui::Vec2::splat(42.0))).corner_radius(4.0));
            }
            ui.vertical(|ui| {
                ui.strong("Cover Art");
                ui.horizontal(|ui| {
                    if ui
                        .small_button("Embed Cover...")
                        .on_hover_text("Embed JPEG/PNG/WebP cover image into selected file(s)")
                        .clicked()
                        && let Some(img_path) = rfd::FileDialog::new()
                            .add_filter("Images", &["jpg", "jpeg", "png", "webp", "gif"])
                            .pick_file()
                        && let Ok(bytes) = std::fs::read(img_path)
                    {
                        action.embed_cover = Some((target_tracks.clone(), bytes));
                    }
                    if ui
                        .small_button("Export Cover...")
                        .on_hover_text("Save embedded/companion cover art to an image file")
                        .clicked()
                        && let Some(dest) = rfd::FileDialog::new()
                            .set_file_name("cover.jpg")
                            .save_file()
                    {
                        let _ = export_album_art(&first_track.path, &dest);
                    }
                });
            });
        });

        ui.separator();
        let total_ms: u64 = target_tracks.iter().map(Track::effective_duration_ms).sum();
        egui::Grid::new("tech_props_grid")
            .num_columns(2)
            .striped(true)
            .show(ui, |ui| {
                ui.strong("Rating");
                let common_rating = target_tracks
                    .first()
                    .and_then(|t| target_tracks.iter().all(|o| o.rating == t.rating).then_some(t.rating))
                    .flatten();
                if let Some(new_rating) = draw_rating_stars(ui, common_rating) {
                    action.set_rating = Some((target_ids.clone(), new_rating));
                }
                ui.end_row();

                ui.strong("Duration");
                ui.label(format_duration_ms(total_ms));
                ui.end_row();

                if track_count == 1 {
                    ui.strong("Play Count");
                    ui.label(first_track.play_count.to_string());
                    ui.end_row();

                    ui.strong("Path");
                    ui.label(first_track.path.to_string_lossy().as_ref());
                    ui.end_row();

                    ui.strong("Audio");
                    ui.label(format!(
                        "{} | {} Hz | {} ch{}",
                        first_track.audio.codec,
                        first_track.audio.sample_rate,
                        first_track.audio.channels,
                        first_track
                            .audio
                            .bitrate_kbps
                            .map(|b| format!(" | {b} kbps"))
                            .unwrap_or_default()
                    ));
                    ui.end_row();

                    if let Some(g) = first_track.replay_gain.track_gain_db {
                        ui.strong("ReplayGain Track");
                        ui.label(format!(
                            "{g:+.2} dB (peak {:.4})",
                            first_track.replay_gain.track_peak.unwrap_or(0.0)
                        ));
                        ui.end_row();
                    }
                    if let Some(ag) = first_track.replay_gain.album_gain_db {
                        ui.strong("ReplayGain Album");
                        ui.label(format!(
                            "{ag:+.2} dB (peak {:.4})",
                            first_track.replay_gain.album_peak.unwrap_or(0.0)
                        ));
                        ui.end_row();
                    }
                } else {
                    let total_bytes: u64 = target_tracks.iter().map(|t| t.file_size).sum();
                    ui.strong("Selected Files");
                    ui.label(RichText::new(format!(
                        "{track_count} tracks ({:.2} MB)",
                        total_bytes as f64 / (1024.0 * 1024.0)
                    )));
                    ui.end_row();
                }
            });
    });
}

