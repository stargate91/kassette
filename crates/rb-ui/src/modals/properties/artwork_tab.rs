use super::SlotUiStatus;
use crate::KassetteApp;
use crate::i18n::{t, tf};
use crate::icons::{IconKind, paint_icon};
use crate::panes::PendingAction;
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
use eframe::egui;
use egui::{Pos2, Rect, RichText, Sense, Stroke, Vec2};
use rb_core::{Track, TrackId};
use rb_library::cover_art::PictureSlot;

pub(super) fn draw_artwork_tab(
    ui: &mut egui::Ui,
    app: &KassetteApp,
    first_track: &Track,
    target_ids: &[TrackId],
    any_stream: bool,
    tokens: &ThemeTokens,
    action: &mut PendingAction,
) {
    let tracks: Vec<Track> = target_ids
        .iter()
        .filter_map(|&tid| app.get_track(tid).cloned())
        .collect();
    draw_artwork_slots(
        ui,
        &app.modals.properties_artwork,
        &first_track.path,
        &tracks,
        any_stream,
        tokens,
        action,
    );
}

pub(super) fn draw_artwork_slots(
    ui: &mut egui::Ui,
    artwork_state: &super::PropertiesArtworkState,
    first_path: &std::path::Path,
    tracks: &[Track],
    any_stream: bool,
    tokens: &ThemeTokens,
    action: &mut PendingAction,
) {
    let avail_w = ui.available_width().max(180.0);
    let label_w = (avail_w * 0.23).clamp(80.0, 114.0);
    let thumb_size = Vec2::splat(72.0);
    draw_artwork_table_header(ui, tokens, label_w + 14.0, thumb_size.x + 16.0);

    egui::ScrollArea::vertical()
        .id_salt("props_artwork_scroll")
        .auto_shrink([false, false])
        .show_kassette(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (idx, slot) in PictureSlot::ALL.into_iter().enumerate() {
                draw_artwork_slot_row(
                    ui,
                    idx,
                    slot,
                    artwork_state.slot(slot),
                    label_w,
                    thumb_size,
                    first_path,
                    tracks,
                    any_stream,
                    tokens,
                    action,
                );
            }
        });
}

fn slot_display_name(slot: PictureSlot) -> &'static str {
    match slot {
        PictureSlot::FrontCover => t("modals.properties.front_cover"),
        PictureSlot::BackCover => t("modals.properties.back_cover"),
        PictureSlot::Artist => t("modals.properties.artist_image"),
        PictureSlot::Disc => t("modals.properties.disc_image"),
        PictureSlot::Icon => t("modals.properties.icon_image"),
    }
}

fn draw_artwork_table_header(
    ui: &mut egui::Ui,
    tokens: &ThemeTokens,
    name_col_w: f32,
    pic_col_w: f32,
) {
    let w = ui.available_width().max(160.0);
    let (hdr_rect, _) = ui.allocate_exact_size(Vec2::new(w, 22.0), Sense::hover());
    ui.painter().rect_filled(hdr_rect, 0.0, tokens.bg_header);
    ui.painter().hline(
        hdr_rect.left()..=hdr_rect.right(),
        hdr_rect.bottom(),
        Stroke::new(1.0, tokens.border_subtle),
    );
    let split1_x = (hdr_rect.left() + name_col_w).min(hdr_rect.right() - 120.0);
    let split2_x = (split1_x + pic_col_w).min(hdr_rect.right() - 50.0);
    for split_x in [split1_x, split2_x] {
        ui.painter().vline(
            split_x,
            hdr_rect.top()..=hdr_rect.bottom(),
            Stroke::new(1.0, tokens.border_subtle),
        );
    }

    let cols = [
        (hdr_rect.left() + 8.0, split1_x - 4.0, t("modals.properties.col_name")),
        (split1_x + 8.0, split2_x - 4.0, t("modals.properties.col_picture")),
        (split2_x + 8.0, hdr_rect.right() - 6.0, t("modals.properties.col_details")),
    ];
    for (left, right, label) in cols {
        let r = Rect::from_min_max(Pos2::new(left, hdr_rect.top()), Pos2::new(right, hdr_rect.bottom()));
        let mut cu = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(r)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        cu.add(
            egui::Label::new(RichText::new(label).small().strong().color(tokens.text_muted))
                .selectable(false)
                .truncate(),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_artwork_slot_row(
    ui: &mut egui::Ui,
    idx: usize,
    slot: PictureSlot,
    status: &SlotUiStatus,
    label_w: f32,
    thumb_size: Vec2,
    first_path: &std::path::Path,
    tracks: &[Track],
    any_stream: bool,
    tokens: &ThemeTokens,
    action: &mut PendingAction,
) {
    let row_h = thumb_size.y + 14.0;
    let row_w = ui.available_width().max(180.0);
    let row_top = ui.cursor().top();
    let row_rect = Rect::from_min_size(Pos2::new(ui.cursor().left(), row_top), Vec2::new(row_w, row_h));
    if idx % 2 == 1 {
        ui.painter().rect_filled(row_rect, 0.0, tokens.row_alt);
    }
    ui.painter().hline(
        row_rect.left()..=row_rect.right(),
        row_rect.bottom(),
        Stroke::new(1.0, tokens.border_subtle.gamma_multiply(0.55)),
    );

    ui.allocate_ui_with_layout(
        Vec2::new(row_w, row_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.add_space(8.0);
            ui.add_sized(
                [label_w, thumb_size.y],
                egui::Label::new(
                    RichText::new(slot_display_name(slot)).color(tokens.text_muted),
                )
                .selectable(false)
                .truncate(),
            );
            ui.add_space(6.0);

            match status {
                SlotUiStatus::Loading => {
                    let (rect, _) = ui.allocate_exact_size(thumb_size, Sense::hover());
                    paint_slot_box(&ui.painter_at(rect), rect, tokens);
                    ui.put(rect, egui::Spinner::new().size(18.0));
                }
                SlotUiStatus::Present { texture, .. } => {
                    let (rect, resp) = ui.allocate_exact_size(
                        thumb_size,
                        if any_stream { Sense::hover() } else { Sense::click() },
                    );
                    if let Some(tex) = texture {
                        egui::Image::from_texture(tex)
                            .fit_to_exact_size(thumb_size)
                            .corner_radius(4.0)
                            .paint_at(ui, rect);
                        ui.painter().rect_stroke(
                            rect,
                            4.0,
                            Stroke::new(1.0, tokens.border_subtle),
                            egui::StrokeKind::Inside,
                        );
                    } else {
                        paint_slot_box(&ui.painter_at(rect), rect, tokens);
                        paint_icon(&ui.painter_at(rect), rect.shrink(20.0), IconKind::Disc, tokens.text_muted);
                    }
                    if !any_stream
                        && resp
                            .on_hover_text(t("modals.properties.replace_artwork_tip"))
                            .clicked()
                    {
                        action.tools.pick_embed_cover = Some((tracks.to_vec(), slot));
                    }
                }
                SlotUiStatus::Multiple { .. } => {
                    let (rect, resp) = ui.allocate_exact_size(
                        thumb_size,
                        if any_stream { Sense::hover() } else { Sense::click() },
                    );
                    let p = ui.painter_at(rect);
                    let back = rect.shrink2(Vec2::splat(8.0)).translate(Vec2::new(4.0, -4.0));
                    let front = rect.shrink2(Vec2::splat(8.0)).translate(Vec2::new(-3.0, 3.0));
                    paint_slot_box(&p, rect, tokens);
                    p.rect_filled(back, 3.0, tokens.bg_surface);
                    p.rect_stroke(
                        back,
                        3.0,
                        Stroke::new(1.0, tokens.text_muted),
                        egui::StrokeKind::Inside,
                    );
                    p.rect_filled(front, 3.0, tokens.bg_elevated);
                    p.rect_stroke(
                        front,
                        3.0,
                        Stroke::new(1.0, tokens.accent),
                        egui::StrokeKind::Inside,
                    );
                    paint_icon(&p, front.shrink(10.0), IconKind::Disc, tokens.accent);
                    if !any_stream
                        && resp
                            .on_hover_text(t("modals.properties.embed_artwork_tip"))
                            .clicked()
                    {
                        action.tools.pick_embed_cover = Some((tracks.to_vec(), slot));
                    }
                }
                SlotUiStatus::Absent => {
                    let (rect, resp) = ui.allocate_exact_size(
                        thumb_size,
                        if any_stream { Sense::hover() } else { Sense::click() },
                    );
                    let p = ui.painter_at(rect);
                    paint_slot_box(&p, rect, tokens);
                    let plus_col = if resp.hovered() && !any_stream {
                        tokens.text_primary
                    } else {
                        tokens.text_muted
                    };
                    let c = rect.center();
                    let arm = 7.0;
                    p.line_segment(
                        [Pos2::new(c.x - arm, c.y), Pos2::new(c.x + arm, c.y)],
                        Stroke::new(1.5, plus_col),
                    );
                    p.line_segment(
                        [Pos2::new(c.x, c.y - arm), Pos2::new(c.x, c.y + arm)],
                        Stroke::new(1.5, plus_col),
                    );
                    if !any_stream
                        && resp
                            .on_hover_text(t("modals.properties.embed_artwork_tip"))
                            .clicked()
                    {
                        action.tools.pick_embed_cover = Some((tracks.to_vec(), slot));
                    }
                }
            }

            ui.add_space(12.0);
            let line_h = ui.text_style_height(&egui::TextStyle::Small);
            let spacing_y = 2.0_f32;
            let lines: usize = match status {
                SlotUiStatus::Loading | SlotUiStatus::Absent => 1,
                SlotUiStatus::Multiple { .. } => 2,
                SlotUiStatus::Present { width, height, .. } => {
                    if *width > 0 && *height > 0 { 3 } else { 2 }
                }
            };
            let block_h = lines as f32 * line_h + (lines.saturating_sub(1) as f32) * spacing_y;
            let details_w = (ui.available_width() - 145.0).clamp(90.0, 190.0);
            ui.allocate_ui_with_layout(
                Vec2::new(details_w, block_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.spacing_mut().item_spacing.y = spacing_y;
                    match status {
                        SlotUiStatus::Loading => {
                            ui.label(
                                RichText::new(t("modals.properties.art_loading"))
                                    .small()
                                    .color(tokens.text_muted),
                            );
                        }
                        SlotUiStatus::Present {
                            width,
                            height,
                            byte_len,
                            format_label,
                            is_embedded,
                            ..
                        } => {
                            ui.label(
                                RichText::new(format_art_size(*byte_len))
                                    .small()
                                    .color(tokens.text_primary),
                            );
                            if *width > 0 && *height > 0 {
                                ui.label(
                                    RichText::new(format!("{width}x{height}"))
                                        .small()
                                        .color(tokens.text_primary),
                                );
                            }
                            let fmt_text = if *is_embedded {
                                format_label.clone()
                            } else {
                                tf("modals.properties.art_companion_fmt", &[("fmt", format_label)])
                            };
                            ui.label(RichText::new(fmt_text).small().color(tokens.text_muted));
                        }
                        SlotUiStatus::Multiple { file_count } => {
                            let count_s = file_count.to_string();
                            ui.label(
                                RichText::new(t("modals.properties.art_multiple"))
                                    .small()
                                    .color(tokens.warn),
                            );
                            ui.label(
                                RichText::new(tf(
                                    "modals.properties.art_multiple_count",
                                    &[("count", &count_s)],
                                ))
                                .small()
                                .color(tokens.text_muted),
                            );
                        }
                        SlotUiStatus::Absent => {
                            ui.label(
                                RichText::new(t("modals.properties.art_not_present"))
                                    .small()
                                    .color(tokens.text_muted),
                            );
                        }
                    }
                },
            );

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(10.0);
                ui.spacing_mut().item_spacing.x = 6.0;
                let has_removable_folder = matches!(
                    status,
                    SlotUiStatus::Present {
                        is_embedded: false,
                        ..
                    }
                ) && tracks
                    .iter()
                    .any(|t| !rb_library::metadata::is_video_file(&t.path));
                if !any_stream
                    && (matches!(
                        status,
                        SlotUiStatus::Present {
                            is_embedded: true,
                            ..
                        } | SlotUiStatus::Multiple { .. }
                    ) || has_removable_folder)
                    && ui
                        .button(t("modals.properties.art_remove"))
                        .on_hover_text(t("modals.properties.remove_artwork_tip"))
                        .clicked()
                {
                    action.tools.remove_artwork_slot = Some((tracks.to_vec(), slot));
                }
                if matches!(status, SlotUiStatus::Present { .. })
                    && ui
                        .button(t("modals.properties.art_export"))
                        .on_hover_text(t("modals.properties.export_cover_tip"))
                        .clicked()
                {
                    action.tools.export_cover = Some((first_path.to_path_buf(), slot));
                }
                if !any_stream
                    && ui
                        .button(t("modals.properties.art_embed"))
                        .on_hover_text(t("modals.properties.embed_artwork_tip"))
                        .clicked()
                {
                    action.tools.pick_embed_cover = Some((tracks.to_vec(), slot));
                }
            });
        },
    );
}

fn paint_slot_box(p: &egui::Painter, rect: Rect, tokens: &ThemeTokens) {
    p.rect_filled(rect, 4.0, tokens.bg_elevated);
    p.rect_stroke(
        rect,
        4.0,
        Stroke::new(1.0, tokens.border_subtle),
        egui::StrokeKind::Inside,
    );
}

fn format_art_size(bytes: usize) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{} KB", (bytes + 512) / 1024)
    } else {
        format!("{bytes} B")
    }
}

