use crate::RustbarApp;
use crate::artwork_cache::ArtworkKey;
use crate::file_dialogs::{spawn_export_cover, spawn_pick_cover_embed};
use crate::icons::{IconKind, icon_button};
use crate::panes::PendingAction;
use crate::state::TagEditDraft;
use crate::theme::ThemeTokens;
use crate::widgets::draw_rating_stars;
use eframe::egui;
use egui::RichText;
use rb_core::{Track, format_duration_ms};

pub(crate) fn show_properties(
    app: &mut RustbarApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    let target_ids = app.selected_track_ids();
    if target_ids.is_empty() {
        ui.label("Select or play a track to inspect & edit properties.");
        return;
    }

    let is_dirty = app.tag_draft.as_ref().is_some_and(|d| d.dirty);
    if app.tag_draft.is_none()
        || (!is_dirty
            && app
                .tag_draft
                .as_ref()
                .is_some_and(|d| d.track_ids != target_ids))
    {
        let target_tracks: Vec<Track> = target_ids
            .iter()
            .filter_map(|&tid| app.get_track(tid).cloned())
            .collect();
        app.tag_draft = Some(TagEditDraft::from_tracks(&target_tracks));
    }

    let editing_other = app
        .tag_draft
        .as_ref()
        .is_some_and(|d| d.dirty && d.track_ids != target_ids);

    let track_count = target_ids.len();
    let Some(first_track_id) = target_ids.first().copied() else {
        return;
    };

    ui.horizontal_wrapped(|ui| {
        let hdr = if track_count == 1 {
            "Properties & Tag Editor".to_string()
        } else {
            format!("Properties ({track_count} tracks)")
        };
        ui.strong(hdr);
        if is_dirty {
            ui.colored_label(tokens.warn, "* Unsaved");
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
            let tracks: Vec<Track> = target_ids
                .iter()
                .filter_map(|&tid| app.get_track(tid).cloned())
                .collect();
            if tracks.len() >= 2 {
                action.scan_album_rg_tracks = Some(tracks);
            } else if let Some(first) = tracks.into_iter().next() {
                action.scan_rg_tracks.push(first);
            }
        }
    });
    if editing_other {
        ui.colored_label(
            tokens.warn,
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
                        let field_w = (ui.available_width() - 28.0).clamp(100.0, 260.0);
                        if ui.add_sized([field_w, 20.0], edit).changed() {
                            entry.changed = true;
                            entry.mixed = false;
                            draft.dirty = true;
                        }
                        if entry.is_custom || (!entry.value.is_empty() || entry.mixed) {
                            if icon_button(
                                ui,
                                IconKind::Close,
                                egui::vec2(18.0, 18.0),
                                "Remove field",
                                false,
                                tokens.danger,
                            )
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
            ui.horizontal_wrapped(|ui| {
                ui.add_sized(
                    [95.0, 20.0],
                    egui::TextEdit::singleline(&mut draft.new_key).hint_text("CUSTOM_KEY"),
                );
                let val_w = (ui.available_width() - 70.0).clamp(90.0, 160.0);
                ui.add_sized(
                    [val_w, 20.0],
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

        let Some(first_track) = app.get_track(first_track_id) else {
            return;
        };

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
                    {
                        let tracks: Vec<Track> = target_ids
                            .iter()
                            .filter_map(|&tid| app.get_track(tid).cloned())
                            .collect();
                        spawn_pick_cover_embed(tracks, app.bg_tx.clone());
                    }
                    if ui
                        .small_button("Export Cover...")
                        .on_hover_text("Save embedded/companion cover art to an image file")
                        .clicked()
                    {
                        spawn_export_cover(first_track.path.clone(), app.bg_tx.clone());
                    }
                });
            });
        });

        ui.separator();
        let total_ms: u64 = target_ids
            .iter()
            .filter_map(|&tid| app.get_track(tid))
            .map(Track::effective_duration_ms)
            .sum();
        let first_rating = first_track.rating;
        let common_rating = if target_ids
            .iter()
            .filter_map(|&tid| app.get_track(tid))
            .all(|t| t.rating == first_rating)
        {
            first_rating
        } else {
            None
        };
        egui::Grid::new("tech_props_grid")
            .num_columns(2)
            .striped(true)
            .show(ui, |ui| {
                ui.strong("Rating");
                if let Some(new_rating) = draw_rating_stars(ui, common_rating, &tokens) {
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
                    ui.add(egui::Label::new(first_track.path.to_string_lossy().as_ref()).wrap());
                    ui.end_row();

                    ui.strong("Audio");
                    ui.add(
                        egui::Label::new(format!(
                            "{} | {} Hz | {} ch{}",
                            first_track.audio.codec,
                            first_track.audio.sample_rate,
                            first_track.audio.channels,
                            first_track
                                .audio
                                .bitrate_kbps
                                .map(|b| format!(" | {b} kbps"))
                                .unwrap_or_default()
                        ))
                        .wrap(),
                    );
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
                    let total_bytes: u64 = target_ids
                        .iter()
                        .filter_map(|&tid| app.get_track(tid))
                        .map(|t| t.file_size)
                        .sum();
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

