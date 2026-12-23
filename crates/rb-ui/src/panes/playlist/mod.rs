mod columns;
mod group_header;
mod hero_banner;
mod menus;
mod tab_bar;
mod table;

pub use columns::ColumnSpec;
pub(crate) use columns::{compile_columns, sync_playlist_table_state};
pub(crate) use hero_banner::HeroBannerCache;

use crate::KassetteApp;
use crate::panes::{DragTracksPayload, PendingAction};
use crate::playlist_state::PlaylistDisplayRow;
use crate::theme::ThemeTokens;
use columns::{compute_auto_fit_column_width, playlist_col_id, playlist_col_range};
use eframe::egui;
use egui::Sense;
use egui_table::{Column, HeaderRow, Table, TableState};
use table::PlaylistTableDelegate;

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
                || app.columns.iter().enumerate().any(|(i, col)| {
                    let expected = playlist_col_range(i).clamp(col.width);
                    ts.columns
                        .get(&playlist_col_id(i))
                        .is_none_or(|cs| cs.needs_refit || (cs.width - expected).abs() > 0.5)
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

