use crate::KassetteApp;
use crate::artwork_cache::CoverSelectionState;
use crate::file_dialogs::{spawn_export_cover, spawn_pick_cover_embed};
use crate::i18n::{t, tf};
use crate::icons::{IconKind, icon_button, paint_icon};
use crate::panes::PendingAction;
use crate::tag_draft::TagEditDraft;
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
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
            .unwrap_or_else(|| t("modals.properties.track_fallback"));
        tf("modals.properties.title_single", &[("name", name)])
    } else {
        let count_s = target_ids.len().to_string();
        tf("modals.properties.title_multi", &[("count", &count_s)])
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
        Some("kassette_properties"),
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
        ui.label(t("modals.properties.empty_prompt"));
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
    let (any_stream, any_clip, any_youtube) = target_ids.iter().fold(
        (false, false, false),
        |(st, cl, yt), tid| {
            if let Some(t) = app.get_track(*tid) {
                let is_st = t.is_stream();
                let is_yt = is_st && rb_services::ytdlp::is_youtube_url(&t.path.to_string_lossy());
                let is_cl = is_st || rb_library::metadata::is_video_file(&t.path);
                (st || is_st, cl || is_cl, yt || is_yt)
            } else {
                (st, cl, yt)
            }
        },
    );

    ui.horizontal_wrapped(|ui| {
        if is_dirty {
            ui.colored_label(tokens.warn, t("modals.properties.unsaved"));
        }
        if ui
            .add_enabled(is_dirty, egui::Button::new(t("modals.properties.save_close")))
            .clicked()
            && let Some(ref draft) = app.tag_draft
        {
            action.tools.save_tags = Some(draft.clone());
            close_modal = true;
        }
        if ui
            .add_enabled(is_dirty, egui::Button::new(t("common.apply")))
            .clicked()
            && let Some(ref draft) = app.tag_draft
        {
            action.tools.save_tags = Some(draft.clone());
        }
        if is_dirty && ui.button(t("common.discard")).clicked() {
            action.tools.discard_tags = true;
        }
        if !any_stream && ui.button(t("modals.properties.scan_rg")).clicked() {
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
        if any_youtube
            && ui
                .button(t("modals.properties.keep_clip"))
                .on_hover_text(t("modals.properties.keep_clip_tip"))
                .clicked()
        {
            action.tools.save_youtube_clips = Some(target_ids.to_vec());
        }
        if ui.button(t("common.close")).clicked() {
            close_modal = true;
        }
    });
    if any_clip {
        ui.label(
            RichText::new(t("modals.properties.clip_note"))
                .small()
                .color(tokens.text_muted),
        );
    }
    if editing_other {
        ui.colored_label(tokens.warn, t("modals.properties.editing_other"));
    }
    ui.separator();

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show_kassette(ui, |ui| {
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
        let label_w = summary.label_w.min((content_w * 0.34).max(64.0));
        let spacing_x = ui.spacing().item_spacing.x;

        if let Some(ref mut draft) = app.tag_draft {
            let remove_w = 18.0_f32;
            let field_w = (content_w - label_w - remove_w - spacing_x * 2.0 - 4.0).max(60.0);
            let mut row_idx = 0_usize;

            for entry in &mut draft.fields {
                if entry.removed {
                    continue;
                }
                let row_resp = ui.horizontal(|ui| {
                    ui.add_sized(
                        [label_w, 20.0],
                        egui::Label::new(RichText::new(&entry.label).strong()).truncate(),
                    );
                    let mut edit = egui::TextEdit::singleline(&mut entry.value);
                    if entry.mixed && !entry.changed {
                        edit = edit.hint_text(t("modals.properties.multiple_values"));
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
                            egui::vec2(remove_w, 18.0),
                            t("modals.properties.remove_field"),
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
                        ui.allocate_exact_size(egui::vec2(remove_w, 18.0), egui::Sense::hover());
                    }
                });
                if !row_idx.is_multiple_of(2) {
                    ui.painter().rect_filled(
                        row_resp.response.rect.expand2(egui::vec2(2.0, 1.0)),
                        2.0,
                        tokens.bg_elevated.gamma_multiply(0.35),
                    );
                }
                row_idx += 1;
            }

            ui.add_space(4.0);
            let add_btn_w = 56.0_f32;
            let val_w = (content_w - label_w - add_btn_w - spacing_x * 2.0 - 4.0).max(60.0);
            ui.horizontal(|ui| {
                ui.add_sized(
                    [label_w, 20.0],
                    egui::TextEdit::singleline(&mut draft.new_key)
                        .hint_text(t("modals.properties.custom_key_hint")),
                );
                ui.add_sized(
                    [val_w, 20.0],
                    egui::TextEdit::singleline(&mut draft.new_value)
                        .hint_text(t("modals.properties.value_hint")),
                );
                if ui
                    .add_enabled(
                        !draft.new_key.trim().is_empty(),
                        egui::Button::new(t("modals.properties.add_field"))
                            .min_size(egui::vec2(add_btn_w, 20.0)),
                    )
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
                    ui.strong(t("modals.properties.cover_art"));
                    match cover_state {
                        CoverSelectionState::Multiple => {
                            ui.label(
                                RichText::new(t("modals.properties.multiple_values"))
                                    .small()
                                    .color(tokens.warn),
                            );
                        }
                        CoverSelectionState::Single(None) => {
                            ui.label(
                                RichText::new(t("modals.properties.none_parens"))
                                    .small()
                                    .color(tokens.text_muted),
                            );
                        }
                        CoverSelectionState::Single(Some(_)) => {}
                    }
                });
                ui.horizontal(|ui| {
                    if !any_stream
                        && ui
                            .small_button(t("modals.properties.embed_cover"))
                            .on_hover_text(t("modals.properties.embed_cover_tip"))
                            .clicked()
                    {
                        let tracks: Vec<Track> = target_ids
                            .iter()
                            .filter_map(|&tid| app.get_track(tid).cloned())
                            .collect();
                        spawn_pick_cover_embed(tracks, app.bg_tx.clone());
                    }
                    let can_export = matches!(cover_state, CoverSelectionState::Single(Some(_)));
                    let exp_resp = ui.add_enabled(
                        can_export,
                        egui::Button::new(t("modals.properties.export_cover")).small(),
                    );
                    if exp_resp
                        .on_hover_text(if can_export {
                            t("modals.properties.export_cover_tip")
                        } else {
                            t("modals.properties.export_cover_disabled_tip")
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
        let tech_label_w = (content_w * 0.34).clamp(72.0, 130.0);
        let prop_val_max_w = (content_w - tech_label_w - ui.spacing().item_spacing.x - 8.0).max(80.0);

        let mut tech_row_idx = 0_usize;
        let mut draw_tech_row = |ui: &mut egui::Ui, label: &str, add_val: &mut dyn FnMut(&mut egui::Ui)| {
            let row_resp = ui.horizontal(|ui| {
                ui.add_sized(
                    [tech_label_w, 18.0],
                    egui::Label::new(RichText::new(label).strong()).truncate(),
                );
                add_val(ui);
            });
            if !tech_row_idx.is_multiple_of(2) {
                ui.painter().rect_filled(
                    row_resp.response.rect.expand2(egui::vec2(2.0, 1.0)),
                    2.0,
                    tokens.bg_elevated.gamma_multiply(0.35),
                );
            }
            tech_row_idx += 1;
        };

        draw_tech_row(ui, t("modals.properties.rating"), &mut |ui| {
            if let Some(new_rating) = draw_rating_stars(ui, common_rating, &tokens) {
                action.tools.set_rating = Some((target_ids.to_vec(), new_rating));
            }
        });
        draw_tech_row(ui, t("modals.properties.duration"), &mut |ui| {
            ui.label(format_duration_ms(total_ms));
        });

        if track_count == 1 {
            draw_tech_row(ui, t("modals.properties.play_count"), &mut |ui| {
                ui.horizontal(|ui| {
                    ui.label(first_track.play_count.to_string());
                    if first_track.play_count > 0 && ui.small_button(t("common.reset")).clicked() {
                        action.tools.reset_play_count = Some(vec![first_track.id]);
                    }
                });
            });
            draw_tech_row(ui, t("modals.properties.path"), &mut |ui| {
                ui.add(wrapped_prop_label(
                    ui,
                    first_track.path.to_string_lossy().as_ref(),
                    prop_val_max_w,
                    tokens.text_primary,
                ));
            });
            draw_tech_row(ui, t("modals.properties.audio"), &mut |ui| {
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
            });
            if let Some(g) = first_track.replay_gain.track_gain_db {
                draw_tech_row(ui, t("modals.properties.rg_track"), &mut |ui| {
                    let g_s = format!("{g:+.2}");
                    let p_s = format!("{:.4}", first_track.replay_gain.track_peak.unwrap_or(0.0));
                    ui.label(tf(
                        "modals.properties.rg_peak_val",
                        &[("gain", &g_s), ("peak", &p_s)],
                    ));
                });
            }
            if let Some(ag) = first_track.replay_gain.album_gain_db {
                draw_tech_row(ui, t("modals.properties.rg_album"), &mut |ui| {
                    let g_s = format!("{ag:+.2}");
                    let p_s = format!("{:.4}", first_track.replay_gain.album_peak.unwrap_or(0.0));
                    ui.label(tf(
                        "modals.properties.rg_peak_val",
                        &[("gain", &g_s), ("peak", &p_s)],
                    ));
                });
            }
        } else {
            let total_bytes = summary.total_bytes;
            let count_s = track_count.to_string();
            let mb_s = format!("{:.2}", total_bytes as f64 / (1024.0 * 1024.0));
            draw_tech_row(ui, t("modals.properties.selected_files"), &mut |ui| {
                ui.label(RichText::new(tf(
                    "modals.properties.selected_files_val",
                    &[("count", &count_s), ("mb", &mb_s)],
                )));
            });
        }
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

#[cfg(test)]
mod tests {
    use super::wrapped_prop_label;
    use crate::modals::show_themed_window;
    use crate::tag_draft::TagEditDraft;
    use crate::theme::{KassetteScrollAreaExt, ThemeConfig, ThemeTokens};
    use eframe::egui;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap, Track, TrackId};
    use std::path::PathBuf;

    #[test]
    fn properties_dialog_stays_compact_and_can_shrink_horizontally() {
        let ctx = egui::Context::default();
        let tokens = ThemeTokens::from_config(&ThemeConfig::default(), None);
        let mut tags = TagMap::new();
        tags.set_single("TITLE", "Something Special");
        tags.set_single("ARTIST", "Gioli & Assia");
        let track = Track {
            id: TrackId(1),
            path: PathBuf::from(
                "E:/Music/Collection/Electronic/2018/Very/Long/Nested/Path/Track_01_Something_Special.flac",
            ),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 25_000_000,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties {
                sample_rate: 44_100,
                channels: 2,
                bit_depth: Some(16),
                bitrate_kbps: Some(897),
                duration_ms: 163_000,
                codec: "FLAC".into(),
            },
            replay_gain: ReplayGainInfo::default(),
            tags,
            rating: Some(5),
            play_count: 1,
            in_library: true,
        };
        let mut draft = TagEditDraft::from_tracks(std::slice::from_ref(&track));
        let mut open = true;
        let mut body_rect = egui::Rect::NOTHING;

        for _ in 0..4 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1920.0, 1080.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    show_themed_window(
                        ui.ctx(),
                        "Properties — Something Special",
                        &mut open,
                        &tokens,
                        [580.0, 560.0],
                        true,
                        Some("test_props_v2"),
                        |ui| {
                            body_rect = ui.max_rect();
                            egui::ScrollArea::vertical()
                                .auto_shrink([false, false])
                                .show_kassette(ui, |ui| {
                                    let content_w = ui.available_width();
                                    let label_w = 88.0_f32.min((content_w * 0.34).max(64.0));
                                    let spacing_x = ui.spacing().item_spacing.x;
                                    let field_w =
                                        (content_w - label_w - 18.0 - spacing_x * 2.0 - 4.0)
                                            .max(60.0);
                                    for entry in &mut draft.fields {
                                        ui.horizontal(|ui| {
                                            ui.add_sized(
                                                [label_w, 20.0],
                                                egui::Label::new(&entry.label).truncate(),
                                            );
                                            ui.add_sized(
                                                [field_w, 20.0],
                                                egui::TextEdit::singleline(&mut entry.value),
                                            );
                                        });
                                    }
                                    let val_w =
                                        (content_w - label_w - 56.0 - spacing_x * 2.0 - 4.0)
                                            .max(60.0);
                                    ui.horizontal(|ui| {
                                        ui.add_sized(
                                            [label_w, 20.0],
                                            egui::TextEdit::singleline(&mut draft.new_key),
                                        );
                                        ui.add_sized(
                                            [val_w, 20.0],
                                            egui::TextEdit::singleline(&mut draft.new_value),
                                        );
                                        let _ = ui.button("+ Field");
                                    });
                                    let tech_label_w = (content_w * 0.34).clamp(72.0, 130.0);
                                    let prop_val_max_w =
                                        (content_w - tech_label_w - spacing_x - 8.0).max(80.0);
                                    ui.horizontal(|ui| {
                                        ui.add_sized(
                                            [tech_label_w, 18.0],
                                            egui::Label::new("Path").truncate(),
                                        );
                                        ui.add(wrapped_prop_label(
                                            ui,
                                            track.path.to_string_lossy().as_ref(),
                                            prop_val_max_w,
                                            tokens.text_primary,
                                        ));
                                    });
                                });
                        },
                    );
                },
            );
            out.textures_delta.clear();
        }

        assert!(
            body_rect.width() <= 600.0,
            "properties opened too wide: {}",
            body_rect.width()
        );

        // Simulate dragging the right window edge inward to shrink horizontally by 180 px.
        let right_edge = egui::pos2(body_rect.right() + 12.0, body_rect.center().y);
        for step in 0..=4 {
            let x = right_edge.x - (step as f32 * 45.0);
            let mut events = vec![egui::Event::PointerMoved(egui::pos2(x, right_edge.y))];
            if step == 0 {
                events.push(egui::Event::PointerButton {
                    pos: right_edge,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            if step == 4 {
                events.push(egui::Event::PointerButton {
                    pos: egui::pos2(x, right_edge.y),
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1920.0, 1080.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    show_themed_window(
                        ui.ctx(),
                        "Properties — Something Special",
                        &mut open,
                        &tokens,
                        [580.0, 560.0],
                        true,
                        Some("test_props_v2"),
                        |ui| {
                            body_rect = ui.max_rect();
                            egui::ScrollArea::vertical()
                                .auto_shrink([false, false])
                                .show_kassette(ui, |ui| {
                                    let content_w = ui.available_width();
                                    let label_w = 88.0_f32.min((content_w * 0.34).max(64.0));
                                    let spacing_x = ui.spacing().item_spacing.x;
                                    let field_w =
                                        (content_w - label_w - 18.0 - spacing_x * 2.0 - 4.0)
                                            .max(60.0);
                                    for entry in &mut draft.fields {
                                        ui.horizontal(|ui| {
                                            ui.add_sized(
                                                [label_w, 20.0],
                                                egui::Label::new(&entry.label).truncate(),
                                            );
                                            ui.add_sized(
                                                [field_w, 20.0],
                                                egui::TextEdit::singleline(&mut entry.value),
                                            );
                                        });
                                    }
                                });
                        },
                    );
                },
            );
            out.textures_delta.clear();
        }
        assert!(
            body_rect.width() <= 450.0,
            "properties failed to shrink horizontally when dragged: {}",
            body_rect.width()
        );
    }
}

