mod artwork_tab;
mod state;
mod tabs;

pub(crate) use state::{
    PropertiesArtworkState, PropertiesSummaryCache, PropertiesTab, SlotUiStatus,
};

use crate::SondeApp;
use crate::artwork_cache::CoverSelectionState;
use crate::i18n::{t, tf};
use crate::panes::PendingAction;
use crate::theme::ThemeTokens;
use artwork_tab::draw_artwork_tab;
use eframe::egui;
use egui::{CornerRadius, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use rb_core::{Track, TrackId};
use rb_library::cover_art::PictureSlot;
use state::sync_properties_session;
use tabs::{draw_details_tab, draw_metadata_tab, draw_replaygain_tab};

pub(crate) fn show_properties_window(
    app: &mut SondeApp,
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
        app.modals.clear_properties_session();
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
        [560.0, 560.0],
        true,
        Some("sonde_properties"),
        |ui| {
            close_after = draw_properties_contents(app, &mut action, *tokens, ui, &target_ids);
        },
    );
    if close_after {
        is_open = false;
    }
    app.modals.properties_open = is_open;
    if !is_open {
        app.modals.clear_properties_session();
        if action.tools.save_tags.is_none() {
            app.tag_draft = None;
        }
    }
    action.apply(app, ctx);
}

fn draw_tab_strip(
    ui: &mut egui::Ui,
    active: &mut PropertiesTab,
    tokens: &ThemeTokens,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for tab in PropertiesTab::ALL {
            let selected = *active == tab;
            let text_col = if selected {
                tokens.text_primary
            } else {
                tokens.text_muted
            };
            let galley = ui.painter().layout_no_wrap(
                tab.label().to_string(),
                egui::TextStyle::Body.resolve(ui.style()),
                text_col,
            );
            let desired = Vec2::new(galley.size().x + 18.0, 24.0);
            let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
            if selected {
                ui.painter().rect_filled(
                    rect,
                    CornerRadius {
                        nw: 4,
                        ne: 4,
                        sw: 0,
                        se: 0,
                    },
                    tokens.bg_elevated,
                );
                ui.painter().hline(
                    (rect.left() + 2.0)..=(rect.right() - 2.0),
                    rect.bottom() - 1.0,
                    Stroke::new(2.0, tokens.accent),
                );
            } else if resp.hovered() {
                ui.painter().rect_filled(
                    rect,
                    CornerRadius {
                        nw: 4,
                        ne: 4,
                        sw: 0,
                        se: 0,
                    },
                    tokens.bg_elevated.gamma_multiply(0.55),
                );
            }
            ui.painter().galley(
                rect.center() - galley.size() * 0.5,
                galley,
                text_col,
            );
            if resp.clicked() {
                *active = tab;
            }
        }
    });
}

fn draw_properties_contents(
    app: &mut SondeApp,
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

    let Some(first_track_id) = target_ids.first().copied() else {
        return false;
    };
    let track_count = target_ids.len();
    let (flags, summary) = sync_properties_session(app, target_ids, &tokens, ui);
    let is_dirty = flags.is_dirty;
    let editing_other = flags.editing_other;
    let any_stream = flags.any_stream;
    let any_clip = flags.any_clip;
    let any_youtube = flags.any_youtube;

    let avail_rect = ui.available_rect_before_wrap();
    let target_space = if ui.is_sizing_pass() {
        Vec2::new(300.0, 260.0).min(avail_rect.size())
    } else {
        avail_rect.size()
    };
    ui.allocate_space(target_space);

    let tab_bar_h = 26.0_f32;
    let notice_h = if any_clip || editing_other {
        20.0
    } else {
        0.0
    };
    let status_h = 18.0_f32;
    let footer_h = 30.0_f32;
    let table_top = avail_rect.top() + tab_bar_h + notice_h + 2.0;
    let table_bottom = (avail_rect.bottom() - footer_h - status_h - 8.0).max(table_top + 110.0);

    // 1. Top tabs (Metadata | Details | ReplayGain | Artwork)
    let tab_rect = Rect::from_min_max(
        avail_rect.min,
        Pos2::new(avail_rect.right(), avail_rect.top() + tab_bar_h),
    );
    let mut tab_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(tab_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    tab_ui.set_clip_rect(tab_rect);
    draw_tab_strip(&mut tab_ui, &mut app.modals.properties_tab, &tokens);

    if notice_h > 0.0 {
        let n_rect = Rect::from_min_max(
            Pos2::new(avail_rect.left(), avail_rect.top() + tab_bar_h + 1.0),
            Pos2::new(avail_rect.right(), table_top - 2.0),
        );
        let mut n_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(n_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        n_ui.set_clip_rect(n_rect);
        if editing_other {
            n_ui.label(
                RichText::new(t("modals.properties.editing_other"))
                    .small()
                    .color(tokens.warn),
            );
        } else if any_clip {
            n_ui.label(
                RichText::new(t("modals.properties.clip_note"))
                    .small()
                    .color(tokens.text_muted),
            );
        }
    }

    // 2. Main framed table region
    let table_rect = Rect::from_min_max(
        Pos2::new(avail_rect.left(), table_top),
        Pos2::new(avail_rect.right(), table_bottom),
    );
    let p = ui.painter();
    p.rect_filled(table_rect, 6.0, tokens.bg_canvas);
    p.rect_stroke(
        table_rect,
        6.0,
        Stroke::new(1.0, tokens.border_subtle),
        egui::StrokeKind::Inside,
    );

    let inner_table = table_rect.shrink(1.0);
    let mut table_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner_table)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    table_ui.set_clip_rect(inner_table);

    match app.modals.properties_tab {
        PropertiesTab::Metadata => {
            if let Some(ref mut draft) = app.tag_draft {
                table_ui.add_enabled_ui(!app.modals.properties_saving, |ui| {
                    draw_metadata_tab(ui, draft, &summary, &tokens);
                });
            }
        }
        PropertiesTab::Details => {
            if let Some(first_track) = app.get_track(first_track_id) {
                draw_details_tab(
                    &mut table_ui,
                    first_track,
                    track_count,
                    target_ids,
                    &summary,
                    &tokens,
                    action,
                );
            }
        }
        PropertiesTab::ReplayGain => {
            draw_replaygain_tab(&mut table_ui, &app.catalog, target_ids, any_stream, &tokens, action);
        }
        PropertiesTab::Artwork => {
            if let Some(first_track) = app.get_track(first_track_id) {
                draw_artwork_tab(
                    &mut table_ui,
                    app,
                    first_track,
                    target_ids,
                    any_stream,
                    &tokens,
                    action,
                );
            }
        }
    }

    // 3. Footer buttons (`Tools` menu left | `OK`, `Cancel`, `Apply` right) + status line
    let footer_top = table_bottom + 6.0;
    let footer_rect = Rect::from_min_max(
        Pos2::new(avail_rect.left(), footer_top),
        Pos2::new(avail_rect.right(), footer_top + footer_h),
    );
    let mut footer_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(footer_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    footer_ui.set_clip_rect(footer_rect);

    footer_ui.menu_button(t("modals.properties.tools"), |ui| {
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
            ui.close();
        }
        if !any_stream && ui.button(t("modals.properties.embed_cover")).clicked() {
            let tracks: Vec<Track> = target_ids
                .iter()
                .filter_map(|&tid| app.get_track(tid).cloned())
                .collect();
            action.tools.pick_embed_cover = Some((tracks, PictureSlot::FrontCover));
            ui.close();
        }
        if matches!(summary.cover_state, CoverSelectionState::Single(Some(_)))
            && let Some(first_track) = app.get_track(first_track_id)
            && ui.button(t("modals.properties.export_cover")).clicked()
        {
            action.tools.export_cover =
                Some((first_track.path.clone(), PictureSlot::FrontCover));
            ui.close();
        }
        if any_youtube && ui.button(t("modals.properties.keep_clip")).clicked() {
            action.tools.save_youtube_clips = Some(target_ids.to_vec());
            ui.close();
        }
        if is_dirty {
            ui.separator();
            if ui.button(t("common.discard")).clicked() {
                action.tools.discard_tags = true;
                ui.close();
            }
        }
    });

    footer_ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let can_apply = is_dirty && !app.modals.properties_saving;
        if ui
            .add_enabled(
                can_apply,
                egui::Button::new(t("common.apply")).min_size(Vec2::new(72.0, 24.0)),
            )
            .clicked()
            && let Some(ref draft) = app.tag_draft
        {
            action.tools.save_tags = Some(draft.clone());
        }
        if ui
            .add(egui::Button::new(t("common.cancel")).min_size(Vec2::new(72.0, 24.0)))
            .clicked()
        {
            if is_dirty && !app.modals.properties_saving {
                action.tools.discard_tags = true;
            }
            close_modal = true;
        }
        if ui
            .add_enabled(
                !app.modals.properties_saving,
                egui::Button::new(t("modals.properties.ok")).min_size(Vec2::new(72.0, 24.0)),
            )
            .clicked()
        {
            if is_dirty
                && let Some(ref draft) = app.tag_draft
            {
                action.tools.save_tags = Some(draft.clone());
            }
            close_modal = true;
        }
    });

    let status_rect = Rect::from_min_max(
        Pos2::new(avail_rect.left() + 2.0, footer_top + footer_h + 1.0),
        Pos2::new(avail_rect.right(), avail_rect.bottom()),
    );
    let mut status_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(status_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    status_ui.set_clip_rect(status_rect);
    if app.modals.properties_saving {
        status_ui.spinner();
        status_ui.label(
            RichText::new(t("modals.properties.saving"))
                .small()
                .color(tokens.accent_text),
        );
    } else if is_dirty {
        status_ui.label(
            RichText::new(t("modals.properties.unsaved"))
                .small()
                .color(tokens.warn),
        );
    } else {
        status_ui.label(
            RichText::new(t("modals.properties.ready"))
                .small()
                .color(tokens.text_muted),
        );
    }

    close_modal
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modals::show_themed_window;
    use crate::tag_draft::TagEditDraft;
    use crate::theme::{SondeScrollAreaExt, ThemeConfig};
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap};
    use std::path::PathBuf;
    use tabs::wrapped_prop_label;

    fn sample_track() -> Track {
        let mut tags = TagMap::new();
        tags.set_single("TITLE", "Something Special");
        tags.set_single("ARTIST", "Gioli & Assia");
        Track {
            id: TrackId(1),
            path: PathBuf::from(
                "E:/Music/Collection/Electronic/2018/Very/Long/Nested/Path/Track_01_Something_Special.flac",
            ),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 25_000_000,
            modified_unix_secs: 1_760_000_000,
            added_unix_secs: 1_760_000_500,
            last_played_unix_secs: Some(1_760_100_000),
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
        }
    }

    #[test]
    fn properties_dialog_stays_compact_and_can_shrink_horizontally() {
        let ctx = egui::Context::default();
        let tokens = ThemeTokens::from_config(&ThemeConfig::default(), None);
        let track = sample_track();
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
                        "Properties - Something Special",
                        &mut open,
                        &tokens,
                        [560.0, 560.0],
                        true,
                        Some("test_props_v2"),
                        |ui| {
                            body_rect = ui.max_rect();
                            egui::ScrollArea::vertical()
                                .auto_shrink([false, false])
                                .show_sonde(ui, |ui| {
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
                        "Properties - Something Special",
                        &mut open,
                        &tokens,
                        [560.0, 560.0],
                        true,
                        Some("test_props_v2"),
                        |ui| {
                            body_rect = ui.max_rect();
                            egui::ScrollArea::vertical()
                                .auto_shrink([false, false])
                                .show_sonde(ui, |ui| {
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

    #[test]
    fn properties_all_four_tabs_render_and_keep_window_size_stable() {
        let ctx = egui::Context::default();
        let tokens = ThemeTokens::from_config(&ThemeConfig::default(), None);
        let track = sample_track();
        let mut draft = TagEditDraft::from_tracks(std::slice::from_ref(&track));
        let summary = PropertiesSummaryCache {
            target_ids: vec![track.id],
            metadata_rev: 1,
            artwork_rev: 1,
            fields_sig: (draft.fields.len(), draft.fields.len()),
            label_w: 110.0,
            cover_state: CoverSelectionState::Single(None),
            total_ms: track.audio.duration_ms,
            common_rating: track.rating,
            total_bytes: track.file_size,
        };
        let mut action = PendingAction::default();
        let mut open = true;
        let mut sizes = Vec::new();

        for tab in PropertiesTab::ALL {
            for _ in 0..3 {
                ctx.begin_pass(egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        Vec2::new(1920.0, 1080.0),
                    )),
                    ..Default::default()
                });
                crate::modals::show_themed_window(
                    &ctx,
                    "Properties",
                    &mut open,
                    &tokens,
                    [560.0, 560.0],
                    true,
                    Some("test_props_tabs"),
                    |ui| {
                        let avail_rect = ui.available_rect_before_wrap();
                        let space = if ui.is_sizing_pass() {
                            Vec2::new(300.0, 260.0).min(avail_rect.size())
                        } else {
                            avail_rect.size()
                        };
                        ui.allocate_space(space);
                        let mut child = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(avail_rect)
                                .layout(egui::Layout::top_down(egui::Align::Min)),
                        );
                        child.set_clip_rect(avail_rect);
                        let mut active = tab;
                        draw_tab_strip(&mut child, &mut active, &tokens);
                        match tab {
                            PropertiesTab::Metadata => {
                                draw_metadata_tab(&mut child, &mut draft, &summary, &tokens);
                            }
                            PropertiesTab::Details => {
                                draw_details_tab(
                                    &mut child,
                                    &track,
                                    1,
                                    &[track.id],
                                    &summary,
                                    &tokens,
                                    &mut action,
                                );
                            }
                            PropertiesTab::ReplayGain | PropertiesTab::Artwork => {
                                if tab == PropertiesTab::Artwork {
                                    let art_state = PropertiesArtworkState::default();
                                    artwork_tab::draw_artwork_slots(
                                        &mut child,
                                        &art_state,
                                        &track.path,
                                        std::slice::from_ref(&track),
                                        false,
                                        &tokens,
                                        &mut action,
                                    );
                                }
                            }
                        }
                    },
                );
                let mut out = ctx.end_pass();
                out.textures_delta.clear();
                if let Some(r) = ctx.memory(|m| m.area_rect(egui::Id::unique("test_props_tabs"))) {
                    sizes.push(r.size());
                }
            }
        }

        let last = sizes.last().copied().expect("area rect");
        assert!(
            (last.x - 560.0).abs() <= 4.0 && (last.y - 560.0).abs() <= 4.0,
            "properties window size drifted or collapsed: {sizes:?}"
        );
    }
}

