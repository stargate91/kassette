use crate::KassetteApp;
use crate::artwork_cache::CoverSelectionState;
use crate::file_dialogs::{spawn_export_cover, spawn_pick_cover_embed};
use crate::icons::{IconKind, icon_button, paint_icon};
use crate::panes::PendingAction;
use crate::state::TagEditDraft;
use crate::theme::ThemeTokens;
use crate::widgets::draw_rating_stars;
use eframe::egui;
use egui::RichText;
use rb_core::{Track, TrackId, format_duration_ms};

#[derive(Clone)]
pub(crate) struct PropertiesSummaryCache {
    target_ids: Vec<TrackId>,
    metadata_rev: u64,
    artwork_rev: u64,
    fields_sig: (usize, usize),
    label_w: f32,
    cover_state: CoverSelectionState,
    total_ms: u64,
    common_rating: Option<u8>,
    total_bytes: u64,
}

pub(crate) fn show_properties_window(
    app: &mut KassetteApp,
    ctx: &egui::Context,
    tokens: &ThemeTokens,
) {
    if !app.modals.properties_open {
        return;
    }
    let target_ids: Vec<TrackId> = app
        .modals
        .properties_ids
        .iter()
        .copied()
        .filter(|tid| app.catalog.contains(*tid))
        .collect();
    if target_ids.is_empty() {
        app.modals.properties_open = false;
        return;
    }
    let title = if target_ids.len() == 1 {
        let name = app
            .get_track(target_ids[0])
            .and_then(|t| t.tags.get_first("TITLE"))
            .unwrap_or("Track");
        format!("Properties — {name}")
    } else {
        format!("Properties — {} tracks", target_ids.len())
    };

    let mut is_open = app.modals.properties_open;
    let mut action = PendingAction::default();
    let mut close_after = false;
    crate::modals::show_themed_window(
        ctx,
        title,
        &mut is_open,
        tokens,
        [580.0, 560.0],
        true,
        Some("kassette_properties_dialog"),
        |ui| {
            close_after = draw_properties_contents(app, &mut action, *tokens, ui, &target_ids);
        },
    );
    if close_after {
        is_open = false;
    }
    app.modals.properties_open = is_open;
    if !is_open {
        app.modals.properties_ids.clear();
    }
    action.apply(app, ctx);
}

fn draw_properties_contents(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
    target_ids: &[TrackId],
) -> bool {
    let mut close_modal = false;
    if target_ids.is_empty() {
        ui.label("Select or play a track to inspect & edit properties.");
        return false;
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
        return false;
    };

    ui.horizontal_wrapped(|ui| {
        if is_dirty {
            ui.colored_label(tokens.warn, "* Unsaved");
        }
        if ui
            .add_enabled(is_dirty, egui::Button::new("Save & Close"))
            .clicked()
            && let Some(ref draft) = app.tag_draft
        {
            action.tools.save_tags = Some(draft.clone());
            close_modal = true;
        }
        if ui
            .add_enabled(is_dirty, egui::Button::new("Apply"))
            .clicked()
            && let Some(ref draft) = app.tag_draft
        {
            action.tools.save_tags = Some(draft.clone());
        }
        if is_dirty && ui.button("Discard").clicked() {
            action.tools.discard_tags = true;
        }
        if ui.button("Scan RG").clicked() {
            let tracks: Vec<Track> = target_ids
                .iter()
                .filter_map(|&tid| app.get_track(tid).cloned())
                .collect();
            if tracks.len() >= 2 {
                action.tools.scan_album_rg_tracks = Some(tracks);
            } else if let Some(first) = tracks.into_iter().next() {
                action.tools.scan_rg_tracks.push(first);
            }
        }
        if ui.button("Close").clicked() {
            close_modal = true;
        }
    });
    if editing_other {
        ui.colored_label(
            tokens.warn,
            "Editing unsaved tags from previous selection — Save or Discard to switch.",
        );
    }
    ui.separator();

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
        let content_w = ui.available_width();
        let meta_rev = app.catalog.metadata_rev();
        let art_rev = app.artwork_cache.borrow().loaded_rev();
        let fields_sig = app
            .tag_draft
            .as_ref()
            .map(|d| (d.fields.len(), d.fields.iter().filter(|f| !f.removed).count()))
            .unwrap_or((0, 0));

        let summary_hit = app.caches.properties.as_ref().is_some_and(|c| {
            c.metadata_rev == meta_rev
                && c.artwork_rev == art_rev
                && c.fields_sig == fields_sig
                && c.target_ids == target_ids
        });
        if !summary_hit {
            let label_w = if let Some(ref draft) = app.tag_draft {
                let body_font = egui::TextStyle::Body.resolve(ui.style());
                draft
                    .fields
                    .iter()
                    .filter(|e| !e.removed)
                    .map(|e| {
                        ui.painter()
                            .layout_no_wrap(e.label.clone(), body_font.clone(), tokens.text_primary)
                            .size()
                            .x
                    })
                    .fold(88.0_f32, f32::max)
                    .clamp(88.0, 155.0)
            } else {
                88.0
            };
            let cover_state = {
                let mut cache = app.artwork_cache.borrow_mut();
                cache.inspect_selection_cover(target_ids.iter().filter_map(|&tid| app.get_track(tid)))
            };
            let mut total_ms = 0_u64;
            let mut total_bytes = 0_u64;
            let first_rating = app.get_track(first_track_id).and_then(|t| t.rating);
            let mut rating_matches = true;
            for &tid in target_ids {
                if let Some(t) = app.get_track(tid) {
                    total_ms = total_ms.saturating_add(t.effective_duration_ms());
                    total_bytes = total_bytes.saturating_add(t.file_size);
                    if t.rating != first_rating {
                        rating_matches = false;
                    }
                }
            }
            app.caches.properties = Some(PropertiesSummaryCache {
                target_ids: target_ids.to_vec(),
                metadata_rev: meta_rev,
                artwork_rev: art_rev,
                fields_sig,
                label_w,
                cover_state,
                total_ms,
                common_rating: rating_matches.then_some(first_rating).flatten(),
                total_bytes,
            });
        }
        let summary = app.caches.properties.clone().expect("populated");
        let label_w = summary.label_w;

        if let Some(ref mut draft) = app.tag_draft {
            let field_w = (content_w - label_w - 48.0).max(160.0);

            egui::Grid::new("tag_edit_grid")
                .num_columns(3)
                .striped(true)
                .spacing([8.0, 4.0])
                .show(ui, |ui| {
                    for entry in &mut draft.fields {
                        if entry.removed {
                            continue;
                        }
                        ui.add_sized(
                            [label_w, 20.0],
                            egui::Label::new(RichText::new(&entry.label).strong()).truncate(),
                        );
                        let mut edit = egui::TextEdit::singleline(&mut entry.value);
                        if entry.mixed && !entry.changed {
                            edit = edit.hint_text("<multiple values>");
                        }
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
                            ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::hover());
                        }
                        ui.end_row();
                    }
                });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add_sized(
                    [label_w, 20.0],
                    egui::TextEdit::singleline(&mut draft.new_key).hint_text("CUSTOM_KEY"),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(
                            !draft.new_key.trim().is_empty(),
                            egui::Button::new("+ Field"),
                        )
                        .clicked()
                    {
                        draft.add_custom_field();
                    }
                    let val_w = (ui.available_width() - ui.spacing().item_spacing.x).max(100.0);
                    ui.add_sized(
                        [val_w, 20.0],
                        egui::TextEdit::singleline(&mut draft.new_value).hint_text("Value"),
                    );
                });
            });
        }

        let Some(first_track) = app.get_track(first_track_id) else {
            return;
        };

        ui.separator();
        let cover_state = summary.cover_state;
        ui.horizontal(|ui| {
            let thumb_size = egui::Vec2::splat(42.0);
            match cover_state {
                CoverSelectionState::Single(Some(tid)) => {
                    ui.add(egui::Image::new((tid, thumb_size)).corner_radius(4.0));
                }
                CoverSelectionState::Multiple => {
                    let (rect, _) = ui.allocate_exact_size(thumb_size, egui::Sense::hover());
                    let p = ui.painter_at(rect);
                    let back = rect.shrink2(egui::vec2(5.0, 5.0)).translate(egui::vec2(3.0, -3.0));
                    let front = rect.shrink2(egui::vec2(5.0, 5.0)).translate(egui::vec2(-2.0, 2.0));
                    p.rect_filled(rect, 4.0, tokens.bg_elevated);
                    p.rect_stroke(
                        rect,
                        4.0,
                        egui::Stroke::new(1.0, tokens.border_subtle),
                        egui::StrokeKind::Inside,
                    );
                    p.rect_filled(back, 3.0, tokens.bg_surface);
                    p.rect_stroke(
                        back,
                        3.0,
                        egui::Stroke::new(1.0, tokens.text_muted),
                        egui::StrokeKind::Inside,
                    );
                    p.rect_filled(front, 3.0, tokens.bg_elevated);
                    p.rect_stroke(
                        front,
                        3.0,
                        egui::Stroke::new(1.0, tokens.accent),
                        egui::StrokeKind::Inside,
                    );
                    paint_icon(&p, front.shrink(6.0), IconKind::Disc, tokens.accent);
                }
                CoverSelectionState::Single(None) => {
                    let (rect, _) = ui.allocate_exact_size(thumb_size, egui::Sense::hover());
                    let p = ui.painter_at(rect);
                    p.rect_filled(rect, 4.0, tokens.bg_elevated);
                    p.rect_stroke(
                        rect,
                        4.0,
                        egui::Stroke::new(1.0, tokens.border_subtle),
                        egui::StrokeKind::Inside,
                    );
                    paint_icon(&p, rect.shrink(10.0), IconKind::Disc, tokens.text_muted);
                }
            }
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.strong("Cover Art");
                    match cover_state {
                        CoverSelectionState::Multiple => {
                            ui.label(
                                RichText::new("<multiple values>")
                                    .small()
                                    .color(tokens.warn),
                            );
                        }
                        CoverSelectionState::Single(None) => {
                            ui.label(
                                RichText::new("(none)")
                                    .small()
                                    .color(tokens.text_muted),
                            );
                        }
                        CoverSelectionState::Single(Some(_)) => {}
                    }
                });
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
                    let can_export = matches!(cover_state, CoverSelectionState::Single(Some(_)));
                    let exp_resp = ui.add_enabled(can_export, egui::Button::new("Export Cover...").small());
                    if exp_resp
                        .on_hover_text(if can_export {
                            "Save embedded/companion cover art to an image file"
                        } else {
                            "Select tracks sharing a single cover art to export"
                        })
                        .clicked()
                    {
                        spawn_export_cover(first_track.path.clone(), app.bg_tx.clone());
                    }
                });
            });
        });

        ui.separator();
        let total_ms = summary.total_ms;
        let common_rating = summary.common_rating;
        let prop_val_max_w = (content_w - 140.0).max(160.0);
        egui::Grid::new("tech_props_grid")
            .num_columns(2)
            .striped(true)
            .max_col_width(prop_val_max_w)
            .show(ui, |ui| {
                ui.strong("Rating");
                if let Some(new_rating) = draw_rating_stars(ui, common_rating, &tokens) {
                    action.tools.set_rating = Some((target_ids.to_vec(), new_rating));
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
                    ui.add(wrapped_prop_label(
                        ui,
                        first_track.path.to_string_lossy().as_ref(),
                        prop_val_max_w,
                        tokens.text_primary,
                    ));
                    ui.end_row();

                    ui.strong("Audio");
                    ui.add(wrapped_prop_label(
                        ui,
                        &format!(
                            "{} | {} Hz | {} ch{}",
                            first_track.audio.codec,
                            first_track.audio.sample_rate,
                            first_track.audio.channels,
                            first_track
                                .audio
                                .bitrate_kbps
                                .map(|b| format!(" | {b} kbps"))
                                .unwrap_or_default()
                        ),
                        prop_val_max_w,
                        tokens.text_primary,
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
                    let total_bytes = summary.total_bytes;
                    ui.strong("Selected Files");
                    ui.label(RichText::new(format!(
                        "{track_count} tracks ({:.2} MB)",
                        total_bytes as f64 / (1024.0 * 1024.0)
                    )));
                    ui.end_row();
                }
            });
    });
    close_modal
}

fn wrapped_prop_label(
    ui: &egui::Ui,
    text: &str,
    max_width: f32,
    color: egui::Color32,
) -> egui::Label {
    let mut job = egui::text::LayoutJob::single_section(
        text.to_string(),
        egui::TextFormat {
            font_id: egui::TextStyle::Body.resolve(ui.style()),
            color,
            ..Default::default()
        },
    );
    job.wrap.max_width = max_width;
    job.wrap.break_anywhere = true;
    egui::Label::new(job).wrap()
}

