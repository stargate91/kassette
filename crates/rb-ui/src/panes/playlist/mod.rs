mod group_header;
mod hero_banner;
mod menus;
mod tab_bar;
mod table;

pub(crate) use hero_banner::HeroBannerCache;

use crate::KassetteApp;
use crate::panes::{DragTracksPayload, PendingAction};
use crate::state::PlaylistDisplayRow;
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{Color32, Sense};
use egui_table::{Column, HeaderRow, Table, TableState};
use rb_core::format_duration_ms;
use table::{PlaylistTableDelegate, format_col0_into};

pub(crate) fn show_playlist_view(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    let (os_hovered, os_dropped): (bool, Vec<std::path::PathBuf>) = ui.input(|i| {
        let hovered = !i.raw.hovered_files.is_empty();
        let dropped = if i.raw.dropped_files.is_empty() {
            Vec::new()
        } else {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        };
        (hovered, dropped)
    });

    tab_bar::draw_playlist_tab_bar(app, action, tokens, ui, os_hovered, &os_dropped);
    ui.separator();

    hero_banner::draw_active_filter_banner(app, action, tokens, ui);

    let table_drop_rect = ui.available_rect_before_wrap();
    let active_is_manual = app.playlist.active_is_manual();
    let pointer_in_table = ui.rect_contains_pointer(table_drop_rect);

    if pointer_in_table
        && action.playlist.drop_tracks_to_playlist.is_none()
        && let Some(payload) = egui::DragAndDrop::payload::<DragTracksPayload>(ui.ctx())
        && payload.source_playlist_idx != Some(app.playlist.active_idx)
    {
        ui.painter().rect_stroke(
            table_drop_rect.shrink(1.0),
            4.0,
            egui::Stroke::new(2.0, tokens.accent),
            egui::StrokeKind::Inside,
        );
        if ui.input(|i| i.pointer.any_released())
            && let Some(taken) = egui::DragAndDrop::take_payload::<DragTracksPayload>(ui.ctx())
        {
            let target = active_is_manual.then_some(app.playlist.active_idx);
            action.playlist.drop_tracks_to_playlist = Some((target, taken.track_ids.clone()));
        }
    }
    if pointer_in_table {
        if os_hovered {
            ui.painter().rect_stroke(
                table_drop_rect.shrink(1.0),
                4.0,
                egui::Stroke::new(2.0, tokens.accent),
                egui::StrokeKind::Inside,
            );
        }
        if !os_dropped.is_empty()
            && action.playlist.drop_os_paths_to_playlist.is_none()
            && action.tools.drop_artist_image.is_none()
        {
            let target = active_is_manual.then_some(app.playlist.active_idx);
            action.playlist.drop_os_paths_to_playlist = Some((target, os_dropped));
        }
    }

    let table_id = TableState::id(ui, egui::IdSalt::new("playlist_table"));
    if app.playlist_table_id != Some(table_id) {
        action.playlist.set_playlist_table_id = Some(table_id);
    }

    // Seed/resync TableState before Table::show so egui_table never triggers its
    // `is_new` / `needs_refit` sizing_pass, which collapses custom-painted columns to tiny widths.
    let col_count = app.columns.len();
    let needs_seed = match TableState::load(ui.ctx(), table_id) {
        None => true,
        Some(ts) => {
            ts.columns.len() != col_count
                || (0..col_count).any(|i| {
                    ts.columns
                        .get(&playlist_col_id(i))
                        .is_none_or(|cs| cs.needs_refit)
                })
        }
    };
    if needs_seed {
        sync_playlist_table_state(ui.ctx(), table_id, &app.columns);
    }

    let cols: Vec<Column> = app
        .columns
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let range = playlist_col_range(i);
            Column::new(range.clamp(c.width))
                .range(range)
                .id(playlist_col_id(i))
                .resizable(false)
        })
        .collect();

    let grouped = app.playlist.group_by_album;
    let num_rows = if grouped {
        app.playlist.display_rows.len() as u64
    } else {
        app.playlist.visible_track_ids.len() as u64
    };
    let scroll_target = app.playlist.scroll_to_row.take().and_then(|(tr, align)| {
        let disp = if grouped {
            app.playlist
                .display_rows
                .iter()
                .position(|d| matches!(d, PlaylistDisplayRow::TrackRow(r) if *r == tr))
                .or_else(|| {
                    app.playlist.display_rows.iter().position(|d| {
                        matches!(d, PlaylistDisplayRow::GroupHeader { track_rows, .. } if track_rows.contains(&tr))
                    })
                })
        } else {
            Some(tr)
        };
        disp.map(|r| (r, align))
    });
    let can_reorder = app.manual_reorder_allowed();
    let mut delegate = PlaylistTableDelegate {
        app,
        action,
        tokens,
        can_reorder,
        grouped,
        table_x_range: (table_drop_rect.left(), table_drop_rect.right()),
        last_eval_row: None,
        col0_buf: String::with_capacity(16),
        header_dividers: Vec::with_capacity(app.columns.len()),
    };

    let mut table = Table::new()
        .id_salt("playlist_table")
        .num_rows(num_rows)
        .columns(cols)
        .headers([HeaderRow::new(24.0)])
        .highlight_hovered_row(true);
    if let Some((row, align)) = scroll_target {
        table = table.scroll_to_row(row as u64, align);
    }
    let prev_selectable = ui.style().interaction.selectable_labels;
    ui.style_mut().interaction.selectable_labels = false;
    table.show(ui, &mut delegate);
    ui.style_mut().interaction.selectable_labels = prev_selectable;

    // Column resizing is restricted exclusively to the top header row dividers;
    // double-clicking a header divider auto-fits the column to its widest element.
    let grab_r = ui.style().interaction.resize_grab_radius_side.max(4.0);
    let mut updates = Vec::new();
    for &(col_nr, mut x, yrange) in &delegate.header_dividers {
        let Some(spec) = app.columns.get(col_nr) else {
            continue;
        };
        let range = playlist_col_range(col_nr);
        let line_rect =
            egui::Rect::from_x_y_ranges(x..=x, yrange).expand2(egui::Vec2::new(grab_r, 0.0));
        let resize_id = table_id.with(playlist_col_id(col_nr)).with("hdr_resize");
        let resize_resp = ui.interact(line_rect, resize_id, Sense::click_and_drag());

        if resize_resp.double_clicked() {
            let fit_w = compute_auto_fit_column_width(app, ui, col_nr);
            if (fit_w - spec.width).abs() > 0.25 {
                updates.push((col_nr, fit_w));
                x += fit_w - spec.width;
            }
        } else if resize_resp.dragged()
            && let Some(pointer) = ui.pointer_latest_pos()
        {
            let new_w = range.clamp(spec.width + pointer.x - x);
            if (new_w - spec.width).abs() > 0.25 {
                updates.push((col_nr, new_w));
                x += new_w - spec.width;
            }
        }

        let dragging_something_else = app.playlist.dragging_col.is_some()
            || (!resize_resp.is_pointer_button_down_on()
                && ui.input(|i| i.pointer.any_down() || i.pointer.any_pressed()));
        let resize_hover = resize_resp.hovered() && !dragging_something_else;
        if resize_hover || resize_resp.is_pointer_button_down_on() {
            ui.set_cursor_icon(egui::CursorIcon::ResizeColumn);
        }
        let stroke = if resize_resp.is_pointer_button_down_on() {
            egui::Stroke::new(2.0, tokens.accent)
        } else if resize_hover {
            egui::Stroke::new(1.5, tokens.accent.gamma_multiply(0.8))
        } else {
            egui::Stroke::new(1.0, tokens.border_subtle)
        };
        ui.painter().vline(x, yrange, stroke);
    }
    if !updates.is_empty() {
        action.playlist.sync_col_widths = Some(updates);
    }

    if app.playlist.dragging_row.is_some()
        && ui.input(|i| i.pointer.any_released())
        && action.playlist.drag_drop_reorder.is_none()
    {
        action.playlist.set_dragging_row = Some(None);
    }
    if app.playlist.dragging_col.is_some()
        && ui.input(|i| i.pointer.any_released())
        && action.playlist.reorder_column.is_none()
    {
        action.playlist.set_dragging_col = Some(None);
    }
}

pub(crate) fn playlist_col_id(col_idx: usize) -> egui::Id {
    egui::Id::unique(("pl_col", col_idx))
}

pub(crate) fn playlist_col_range(col_idx: usize) -> egui::Rangef {
    if col_idx == 0 {
        egui::Rangef::new(36.0, 160.0)
    } else {
        egui::Rangef::new(40.0, 1400.0)
    }
}

fn approx_text_weight(s: &str) -> usize {
    s.chars()
        .map(|c| match c {
            'i' | 'l' | 'I' | '1' | '.' | ',' | ':' | ';' | '|' | '!' | '\'' | ' ' | '-' => 1,
            'W' | 'M' | 'w' | 'm' | '@' | '%' | '#' => 3,
            c if !c.is_ascii() => 3,
            _ => 2,
        })
        .sum()
}

pub(crate) fn compute_auto_fit_column_width(
    app: &KassetteApp,
    ui: &egui::Ui,
    col_nr: usize,
) -> f32 {
    let Some(col) = app.columns.get(col_nr) else {
        return playlist_col_range(col_nr).min;
    };

    let item_spacing = ui.spacing().item_spacing.x;
    let header_font = egui::TextStyle::Small.resolve(ui.style());
    let body_font = egui::FontSelection::Default.resolve(ui.style());
    let mono_small_font = egui::FontId::new(header_font.size, egui::FontFamily::Monospace);

    measure_auto_fit_column_width(
        col_nr,
        col,
        app.compiled_cols.get(col_nr).and_then(|o| o.as_ref()),
        &app.playlist,
        &app.catalog,
        &app.playback,
        ui,
        item_spacing,
        header_font,
        body_font,
        mono_small_font,
    )
}

#[allow(clippy::too_many_arguments)]
fn measure_auto_fit_column_width(
    col_nr: usize,
    col: &crate::ColumnSpec,
    compiled_tf: Option<&rb_titlefmt::TitleFormat>,
    playlist: &crate::playlist_state::PlaylistWorkspace,
    catalog: &crate::library_catalog::LibraryCatalog,
    playback: &crate::playback::PlaybackController,
    ui: &egui::Ui,
    item_spacing: f32,
    header_font: egui::FontId,
    body_font: egui::FontId,
    mono_small_font: egui::FontId,
) -> f32 {
    const CELL_H_PAD: f32 = 14.0;
    let range = playlist_col_range(col_nr);

    let mut max_w = ui.fonts_mut(|fonts| {
        fonts
            .layout_no_wrap(col.title.clone(), header_font.clone(), Color32::WHITE)
            .size()
            .x
    }) + CELL_H_PAD;
    if playlist.sort_col.is_some_and(|(c, _)| c == col_nr) {
        max_w += 11.0 + item_spacing;
    }

    if col_nr == 0 {
        let mut buf = String::with_capacity(16);
        let mut best_text = String::new();
        let mut best_weight = 0_usize;
        let mut playing_text: Option<String> = None;

        for (row_idx, &tid) in playlist.visible_track_ids.iter().enumerate() {
            let is_playing = playback.playing_track_id == Some(tid);
            let txt = format_col0_into(playback, row_idx, tid, is_playing, &mut buf);
            if is_playing {
                playing_text = Some(txt.to_string());
            } else {
                let w = approx_text_weight(txt);
                if w >= best_weight {
                    best_weight = w;
                    best_text.clear();
                    best_text.push_str(txt);
                }
            }
        }
        ui.fonts_mut(|fonts| {
            if !best_text.is_empty() {
                let tw = fonts
                    .layout_no_wrap(best_text, mono_small_font.clone(), Color32::WHITE)
                    .size()
                    .x;
                max_w = max_w.max(tw + CELL_H_PAD);
            }
            if let Some(pt) = playing_text {
                let mut pw = 11.0 + CELL_H_PAD;
                if !pt.is_empty() {
                    pw += item_spacing
                        + fonts
                            .layout_no_wrap(pt, mono_small_font, Color32::WHITE)
                            .size()
                            .x;
                }
                max_w = max_w.max(pw);
            }
        });
        return range.clamp(max_w.ceil());
    }

    if col.pattern.trim().eq_ignore_ascii_case("%rating_stars%") {
        return range.clamp(max_w.max(82.0).ceil());
    }

    if let Some(tf) = compiled_tf {
        let mut eval_buf = String::with_capacity(128);
        let mut candidates: Vec<(usize, String)> = Vec::new();
        let mut min_cand_weight = 0_usize;

        for &tid in &playlist.visible_track_ids {
            let Some(track) = catalog.get(tid) else {
                continue;
            };
            tf.evaluate_into(track, &mut eval_buf);
            if eval_buf.is_empty() {
                continue;
            }
            let w = approx_text_weight(&eval_buf);
            if (candidates.len() < 64 || w >= min_cand_weight)
                && !candidates.iter().any(|(_, s)| s == &eval_buf)
            {
                candidates.push((w, eval_buf.clone()));
                if candidates.len() > 96 {
                    candidates.sort_by_key(|a| std::cmp::Reverse(a.0));
                    candidates.truncate(64);
                    min_cand_weight = candidates.last().map(|x| x.0).unwrap_or(0);
                }
            }
        }

        ui.fonts_mut(|fonts| {
            for (_, text) in candidates {
                let tw = fonts
                    .layout_no_wrap(text, body_font.clone(), Color32::WHITE)
                    .size()
                    .x;
                max_w = max_w.max(tw + CELL_H_PAD);
            }
            if col_nr == 1 && playlist.group_by_album {
                for row in &playlist.display_rows {
                    if let PlaylistDisplayRow::GroupHeader {
                        artist,
                        album,
                        date,
                        codec,
                        track_rows,
                        total_ms,
                        ..
                    } = row
                    {
                        let title_line = if date.is_empty() {
                            format!("{artist} — {album}")
                        } else {
                            format!("{artist} — {album} [{date}]")
                        };
                        let title_w = fonts
                            .layout_no_wrap(title_line, body_font.clone(), Color32::WHITE)
                            .size()
                            .x
                            + 16.0
                            + item_spacing
                            + CELL_H_PAD;
                        let sub_line = format!(
                            "{} tracks · {} · {}",
                            track_rows.len(),
                            format_duration_ms(*total_ms),
                            codec
                        );
                        let sub_w = fonts
                            .layout_no_wrap(sub_line, header_font.clone(), Color32::WHITE)
                            .size()
                            .x
                            + CELL_H_PAD;
                        max_w = max_w.max(title_w).max(sub_w);
                    }
                }
            }
        });
    }

    range.clamp(max_w.ceil())
}

/// Writes `columns` widths directly into `egui_table::TableState` with `needs_refit = false`
/// so adding/reordering/resetting columns preserves their configured widths instead of triggering
/// an `auto_size` pass.
pub(crate) fn sync_playlist_table_state(
    ctx: &egui::Context,
    table_id: egui::Id,
    columns: &[crate::ColumnSpec],
) {
    let mut state = TableState::default();
    for (idx, col) in columns.iter().enumerate() {
        let range = playlist_col_range(idx);
        state.columns.insert(
            playlist_col_id(idx),
            egui_table::ColumnState {
                width: range.clamp(col.width),
                needs_refit: false,
            },
        );
    }
    state.store(ctx, table_id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ColumnSpec;
    use crate::library_catalog::LibraryCatalog;
    use crate::playback::PlaybackController;
    use crate::playlist_state::PlaylistWorkspace;
    use rb_core::{AudioProperties, Playlist, PlaylistId, ReplayGainInfo, TagMap, Track, TrackId};
    use std::path::PathBuf;

    fn make_track(id: i64, title: &str) -> Track {
        let mut tags = TagMap::new();
        tags.set_single("TITLE", title.to_string());
        Track {
            id: TrackId(id),
            path: PathBuf::from(format!("/music/{id}.flac")),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 100,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties::default(),
            replay_gain: ReplayGainInfo::default(),
            tags,
            rating: None,
            play_count: 0,
            in_library: true,
        }
    }

    #[test]
    fn sync_playlist_table_state_preserves_widths_without_refit() {
        let ctx = egui::Context::default();
        let table_id = egui::Id::unique("test_playlist_table");
        let cols = ColumnSpec::defaults();

        sync_playlist_table_state(&ctx, table_id, &cols);
        let loaded = TableState::load(&ctx, table_id).expect("TableState should be stored");
        assert_eq!(loaded.columns.len(), cols.len());
        for (idx, col) in cols.iter().enumerate() {
            let cs = loaded
                .columns
                .get(&playlist_col_id(idx))
                .expect("column state missing");
            assert!((cs.width - col.width).abs() < 0.01);
            assert!(!cs.needs_refit);
        }
    }

    #[test]
    fn auto_fit_column_width_fits_longest_track_value_and_clamps() {
        let t_short = make_track(1, "Hi");
        let t_long = make_track(
            2,
            "An Exceptionally Long Track Title For Auto Fit Width Measurement",
        );
        let catalog = LibraryCatalog::new(vec![t_short, t_long], vec![PathBuf::from("/music")]);
        let mut pl_ws = PlaylistWorkspace::new(
            vec![Playlist {
                id: PlaylistId(1),
                name: "Main".into(),
                tracks: vec![TrackId(1), TrackId(2)],
                active_index: None,
                auto_query: None,
            }],
            false,
            Default::default(),
        );
        pl_ws.visible_track_ids = vec![TrackId(1), TrackId(2)];
        let playback = PlaybackController::new(
            rb_core::ReplayGainMode::Off,
            0.0,
            false,
            rb_core::PlaybackOrder::Default,
            1.0,
            false,
            false,
            true,
        );

        let col_title = ColumnSpec {
            title: "Title".into(),
            pattern: "%title%".into(),
            width: 80.0,
        };
        let col_rating = ColumnSpec {
            title: "Rating".into(),
            pattern: "%rating_stars%".into(),
            width: 50.0,
        };
        let tf_title = rb_titlefmt::TitleFormat::compile(&col_title.pattern).unwrap();

        let ctx = egui::Context::default();
        let mut measured_long = 0.0_f32;
        let mut measured_short = 0.0_f32;
        let mut measured_rating = 0.0_f32;
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let item_spacing = ui.spacing().item_spacing.x;
            let header_font = egui::TextStyle::Small.resolve(ui.style());
            let body_font = egui::FontSelection::Default.resolve(ui.style());
            let mono_small_font =
                egui::FontId::new(header_font.size, egui::FontFamily::Monospace);

            measured_long = measure_auto_fit_column_width(
                1,
                &col_title,
                Some(&tf_title),
                &pl_ws,
                &catalog,
                &playback,
                ui,
                item_spacing,
                header_font.clone(),
                body_font.clone(),
                mono_small_font.clone(),
            );
            measured_rating = measure_auto_fit_column_width(
                2,
                &col_rating,
                None,
                &pl_ws,
                &catalog,
                &playback,
                ui,
                item_spacing,
                header_font.clone(),
                body_font.clone(),
                mono_small_font.clone(),
            );

            pl_ws.visible_track_ids = vec![TrackId(1)];
            measured_short = measure_auto_fit_column_width(
                1,
                &col_title,
                Some(&tf_title),
                &pl_ws,
                &catalog,
                &playback,
                ui,
                item_spacing,
                header_font,
                body_font,
                mono_small_font,
            );
        });
        out.textures_delta.clear();

        assert!(measured_long > measured_short + 150.0);
        assert!(measured_short >= playlist_col_range(1).min);
        assert!(measured_rating >= 82.0);
    }
}

