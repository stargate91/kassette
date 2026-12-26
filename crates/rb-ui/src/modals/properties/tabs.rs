use super::PropertiesSummaryCache;
use crate::KassetteApp;
use crate::i18n::{t, tf};
use crate::icons::{IconKind, icon_button};
use crate::panes::PendingAction;
use crate::tag_draft::TagEditDraft;
use crate::text_tools::{format_thousands, format_utc_datetime};
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
use crate::widgets::draw_rating_stars;
use eframe::egui;
use egui::{Pos2, Rect, RichText, Sense, Stroke, Vec2};
use rb_core::{Track, TrackId, format_duration_ms};

pub(super) fn draw_table_header(
    ui: &mut egui::Ui,
    tokens: &ThemeTokens,
    name_col_w: f32,
    col1: &str,
    col2: &str,
) {
    let w = ui.available_width().max(120.0);
    let (hdr_rect, _) = ui.allocate_exact_size(Vec2::new(w, 22.0), Sense::hover());
    ui.painter().rect_filled(hdr_rect, 0.0, tokens.bg_header);
    ui.painter().hline(
        hdr_rect.left()..=hdr_rect.right(),
        hdr_rect.bottom(),
        Stroke::new(1.0, tokens.border_subtle),
    );
    let split_x = (hdr_rect.left() + name_col_w).min(hdr_rect.right() - 40.0);
    ui.painter().vline(
        split_x,
        hdr_rect.top()..=hdr_rect.bottom(),
        Stroke::new(1.0, tokens.border_subtle),
    );

    let r1 = Rect::from_min_max(
        Pos2::new(hdr_rect.left() + 8.0, hdr_rect.top()),
        Pos2::new(split_x - 4.0, hdr_rect.bottom()),
    );
    let mut u1 = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(r1)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    u1.add(
        egui::Label::new(RichText::new(col1).small().strong().color(tokens.text_muted))
            .selectable(false)
            .truncate(),
    );

    let r2 = Rect::from_min_max(
        Pos2::new(split_x + 8.0, hdr_rect.top()),
        Pos2::new(hdr_rect.right() - 8.0, hdr_rect.bottom()),
    );
    let mut u2 = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(r2)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    u2.add(
        egui::Label::new(RichText::new(col2).small().strong().color(tokens.text_muted))
            .selectable(false)
            .truncate(),
    );
}

fn draw_section_row(ui: &mut egui::Ui, tokens: &ThemeTokens, title: &str) {
    let w = ui.available_width().max(120.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 22.0), Sense::hover());
    ui.painter().rect_filled(
        rect,
        0.0,
        tokens.accent.gamma_multiply(if tokens.is_dark { 0.10 } else { 0.08 }),
    );
    ui.painter().hline(
        rect.left()..=rect.right(),
        rect.bottom(),
        Stroke::new(1.0, tokens.border_subtle.gamma_multiply(0.65)),
    );
    let inner = rect.shrink2(Vec2::new(8.0, 0.0));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.add(
        egui::Label::new(RichText::new(title).strong().size(12.0).color(tokens.accent))
            .selectable(false)
            .truncate(),
    );
}

fn draw_kv_row(
    ui: &mut egui::Ui,
    tokens: &ThemeTokens,
    row_idx: &mut usize,
    label_w: f32,
    label: &str,
    add_val: impl FnOnce(&mut egui::Ui),
) {
    let idx = *row_idx;
    *row_idx += 1;
    let avail_w = ui.available_width().max(120.0);
    let min_h = 22.0_f32;
    let bg_idx = ui.painter().add(egui::Shape::Noop);
    let resp = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.add_space(8.0);
        ui.add_sized(
            [label_w, min_h],
            egui::Label::new(RichText::new(label).color(tokens.text_muted))
                .selectable(false)
                .truncate(),
        );
        ui.vertical(|ui| {
            ui.set_min_height(min_h);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), add_val);
        });
    });
    let row_rect = Rect::from_min_max(
        Pos2::new(resp.response.rect.left(), resp.response.rect.top()),
        Pos2::new(
            (resp.response.rect.left() + avail_w).max(resp.response.rect.right()),
            resp.response.rect.bottom(),
        ),
    );
    if !idx.is_multiple_of(2) {
        ui.painter()
            .set(bg_idx, egui::Shape::rect_filled(row_rect, 0.0, tokens.row_alt));
    }
}

pub(super) fn draw_metadata_tab(
    ui: &mut egui::Ui,
    draft: &mut TagEditDraft,
    summary: &PropertiesSummaryCache,
    tokens: &ThemeTokens,
) {
    let avail_w = ui.available_width().max(140.0);
    let label_w = summary.label_w.min((avail_w * 0.36).max(80.0));
    draw_table_header(
        ui,
        tokens,
        label_w + 14.0,
        t("modals.properties.col_name"),
        t("modals.properties.col_value"),
    );

    egui::ScrollArea::vertical()
        .id_salt("props_metadata_scroll")
        .auto_shrink([false, false])
        .show_kassette(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let content_w = ui.available_width().max(120.0);
            let remove_w = 18.0_f32;
            let spacing_x = 6.0_f32;
            let field_w = (content_w - label_w - remove_w - spacing_x * 2.0 - 20.0).max(60.0);
            let mut row_idx = 0_usize;

            for entry in &mut draft.fields {
                if entry.removed {
                    continue;
                }
                let bg_idx = ui.painter().add(egui::Shape::Noop);
                let display_lbl = if entry.is_custom {
                    format!("<{}>", entry.label)
                } else {
                    entry.label.clone()
                };
                let resp = ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = spacing_x;
                    ui.add_space(8.0);
                    ui.add_sized(
                        [label_w, 22.0],
                        egui::Label::new(
                            RichText::new(display_lbl).color(if entry.is_custom {
                                tokens.text_primary
                            } else {
                                tokens.text_muted
                            }),
                        )
                        .truncate(),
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
                            Vec2::new(remove_w, 18.0),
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
                        ui.allocate_exact_size(Vec2::new(remove_w, 18.0), Sense::hover());
                    }
                });
                let row_rect = Rect::from_min_max(
                    resp.response.rect.min,
                    Pos2::new(
                        (resp.response.rect.left() + content_w).max(resp.response.rect.right()),
                        resp.response.rect.bottom(),
                    ),
                );
                if !row_idx.is_multiple_of(2) {
                    ui.painter().set(
                        bg_idx,
                        egui::Shape::rect_filled(row_rect, 0.0, tokens.row_alt),
                    );
                }
                row_idx += 1;
            }

            ui.add_space(3.0);
            let add_btn_w = 56.0_f32;
            let val_w = (content_w - label_w - add_btn_w - spacing_x * 2.0 - 20.0).max(60.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = spacing_x;
                ui.add_space(8.0);
                ui.add_sized(
                    [label_w, 20.0],
                    egui::TextEdit::singleline(&mut draft.new_key)
                        .hint_text(t("modals.properties.add_new_row")),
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
                            .min_size(Vec2::new(add_btn_w, 20.0)),
                    )
                    .clicked()
                {
                    draft.add_custom_field();
                }
            });
            ui.add_space(6.0);
        });
}

pub(super) fn draw_details_tab(
    ui: &mut egui::Ui,
    first_track: &Track,
    track_count: usize,
    target_ids: &[TrackId],
    summary: &PropertiesSummaryCache,
    tokens: &ThemeTokens,
    action: &mut PendingAction,
) {
    let avail_w = ui.available_width().max(140.0);
    let label_w = (avail_w * 0.34).clamp(96.0, 145.0);
    draw_table_header(
        ui,
        tokens,
        label_w + 14.0,
        t("modals.properties.col_name"),
        t("modals.properties.col_value"),
    );

    egui::ScrollArea::vertical()
        .id_salt("props_details_scroll")
        .auto_shrink([false, false])
        .show_kassette(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let val_max_w = (ui.available_width() - label_w - 28.0).max(80.0);
            let mut row_idx = 0_usize;

            draw_section_row(ui, tokens, t("modals.properties.sec_location"));
            if track_count == 1 {
                let file_name = first_track
                    .path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .map(str::to_owned)
                    .unwrap_or_else(|| first_track.path.to_string_lossy().into_owned());
                let folder_name = first_track
                    .path
                    .parent()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();

                draw_kv_row(ui, tokens, &mut row_idx, label_w, t("modals.properties.file_name"), |ui| {
                    ui.add(wrapped_prop_label(ui, &file_name, val_max_w, tokens.text_primary));
                });
                if !folder_name.is_empty() {
                    draw_kv_row(
                        ui,
                        tokens,
                        &mut row_idx,
                        label_w,
                        t("modals.properties.folder_name"),
                        |ui| {
                            ui.add(wrapped_prop_label(
                                ui,
                                &folder_name,
                                val_max_w,
                                tokens.text_primary,
                            ));
                        },
                    );
                }
                draw_kv_row(ui, tokens, &mut row_idx, label_w, t("modals.properties.file_path"), |ui| {
                    ui.add(wrapped_prop_label(
                        ui,
                        first_track.path.to_string_lossy().as_ref(),
                        val_max_w,
                        tokens.text_primary,
                    ));
                });
                if let Some(sub) = first_track.subsong_index {
                    draw_kv_row(
                        ui,
                        tokens,
                        &mut row_idx,
                        label_w,
                        t("modals.properties.subsong_index"),
                        |ui| {
                            ui.label(sub.to_string());
                        },
                    );
                }
                if first_track.file_size > 0 {
                    let mb_s = format!("{:.1}", first_track.file_size as f64 / (1024.0 * 1024.0));
                    let bytes_s = format_thousands(first_track.file_size);
                    draw_kv_row(
                        ui,
                        tokens,
                        &mut row_idx,
                        label_w,
                        t("modals.properties.file_size"),
                        |ui| {
                            ui.label(tf(
                                "modals.properties.file_size_val",
                                &[("mb", &mb_s), ("bytes", &bytes_s)],
                            ));
                        },
                    );
                }
                if first_track.modified_unix_secs > 0 {
                    let ts = format_utc_datetime(first_track.modified_unix_secs);
                    draw_kv_row(
                        ui,
                        tokens,
                        &mut row_idx,
                        label_w,
                        t("modals.properties.last_modified"),
                        |ui| {
                            ui.label(ts);
                        },
                    );
                }
            } else {
                let count_s = track_count.to_string();
                let mb_s = format!("{:.2}", summary.total_bytes as f64 / (1024.0 * 1024.0));
                draw_kv_row(
                    ui,
                    tokens,
                    &mut row_idx,
                    label_w,
                    t("modals.properties.selected_files"),
                    |ui| {
                        ui.label(tf(
                            "modals.properties.selected_files_val",
                            &[("count", &count_s), ("mb", &mb_s)],
                        ));
                    },
                );
            }

            draw_section_row(ui, tokens, t("modals.properties.sec_general"));
            draw_kv_row(ui, tokens, &mut row_idx, label_w, t("modals.properties.duration"), |ui| {
                ui.label(format_duration_ms(summary.total_ms));
            });
            if track_count == 1 {
                draw_kv_row(
                    ui,
                    tokens,
                    &mut row_idx,
                    label_w,
                    t("modals.properties.sample_rate"),
                    |ui| {
                        ui.label(format!("{} Hz", first_track.audio.sample_rate));
                    },
                );
                draw_kv_row(ui, tokens, &mut row_idx, label_w, t("modals.properties.channels"), |ui| {
                    ui.label(first_track.audio.channels.to_string());
                });
                if let Some(bits) = first_track.audio.bit_depth {
                    draw_kv_row(
                        ui,
                        tokens,
                        &mut row_idx,
                        label_w,
                        t("modals.properties.bits_per_sample"),
                        |ui| {
                            ui.label(bits.to_string());
                        },
                    );
                }
                if let Some(kbps) = first_track.audio.bitrate_kbps {
                    draw_kv_row(ui, tokens, &mut row_idx, label_w, t("modals.properties.bitrate"), |ui| {
                        ui.label(format!("{kbps} kbps"));
                    });
                }
                if !first_track.audio.codec.is_empty() {
                    draw_kv_row(ui, tokens, &mut row_idx, label_w, t("modals.properties.codec"), |ui| {
                        ui.label(&first_track.audio.codec);
                    });
                }
            }

            draw_section_row(ui, tokens, t("modals.properties.sec_playback"));
            draw_kv_row(ui, tokens, &mut row_idx, label_w, t("modals.properties.rating"), |ui| {
                if let Some(new_rating) = draw_rating_stars(ui, summary.common_rating, tokens) {
                    action.tools.set_rating = Some((target_ids.to_vec(), new_rating));
                }
            });
            if track_count == 1 {
                draw_kv_row(
                    ui,
                    tokens,
                    &mut row_idx,
                    label_w,
                    t("modals.properties.play_count"),
                    |ui| {
                        ui.horizontal(|ui| {
                            ui.label(first_track.play_count.to_string());
                            if first_track.play_count > 0
                                && ui.small_button(t("common.reset")).clicked()
                            {
                                action.tools.reset_play_count = Some(vec![first_track.id]);
                            }
                        });
                    },
                );
                if let Some(lp) = first_track.last_played_unix_secs.filter(|&v| v > 0) {
                    draw_kv_row(
                        ui,
                        tokens,
                        &mut row_idx,
                        label_w,
                        t("modals.properties.last_played"),
                        |ui| {
                            ui.label(format_utc_datetime(lp));
                        },
                    );
                }
                if first_track.added_unix_secs > 0 {
                    draw_kv_row(ui, tokens, &mut row_idx, label_w, t("modals.properties.added"), |ui| {
                        ui.label(format_utc_datetime(first_track.added_unix_secs));
                    });
                }
            }
            ui.add_space(6.0);
        });
}

pub(super) fn draw_replaygain_tab(
    ui: &mut egui::Ui,
    app: &KassetteApp,
    target_ids: &[TrackId],
    any_stream: bool,
    tokens: &ThemeTokens,
    action: &mut PendingAction,
) {
    let avail_w = ui.available_width().max(140.0);
    let label_w = (avail_w * 0.36).clamp(100.0, 150.0);
    draw_table_header(
        ui,
        tokens,
        label_w + 14.0,
        t("modals.properties.col_name"),
        t("modals.properties.col_value"),
    );

    let rg_row = |extract: fn(&Track) -> Option<String>| -> (String, bool) {
        let mut first: Option<Option<String>> = None;
        for &tid in target_ids {
            let Some(trk) = app.get_track(tid) else {
                continue;
            };
            let v = extract(trk);
            match &first {
                None => first = Some(v),
                Some(prev) if prev != &v => {
                    return (t("modals.properties.multiple_values").to_string(), true);
                }
                _ => {}
            }
        }
        match first.flatten() {
            Some(s) => (s, false),
            None => (t("modals.properties.rg_not_set").to_string(), true),
        }
    };

    let (tg, tg_muted) = rg_row(|tr| tr.replay_gain.track_gain_db.map(|g| format!("{g:+.2} dB")));
    let (tp, tp_muted) = rg_row(|tr| tr.replay_gain.track_peak.map(|p| format!("{p:.6}")));
    let (ag, ag_muted) = rg_row(|tr| tr.replay_gain.album_gain_db.map(|g| format!("{g:+.2} dB")));
    let (ap, ap_muted) = rg_row(|tr| tr.replay_gain.album_peak.map(|p| format!("{p:.6}")));

    egui::ScrollArea::vertical()
        .id_salt("props_rg_scroll")
        .auto_shrink([false, false])
        .show_kassette(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let mut row_idx = 0_usize;
            for (lbl, val, muted) in [
                (t("modals.properties.rg_track_gain"), tg, tg_muted),
                (t("modals.properties.rg_track_peak"), tp, tp_muted),
                (t("modals.properties.rg_album_gain"), ag, ag_muted),
                (t("modals.properties.rg_album_peak"), ap, ap_muted),
            ] {
                draw_kv_row(ui, tokens, &mut row_idx, label_w, lbl, |ui| {
                    ui.label(
                        RichText::new(val).color(if muted {
                            tokens.text_muted
                        } else {
                            tokens.text_primary
                        }),
                    );
                });
            }

            if !any_stream {
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    if ui.button(t("modals.properties.scan_rg")).clicked() {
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
                });
            }
        });
}

pub(crate) fn wrapped_prop_label(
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

