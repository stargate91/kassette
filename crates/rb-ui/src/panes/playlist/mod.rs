mod columns;
mod group_header;
mod hero_banner;
mod menus;
mod tab_bar;
mod table;

pub(crate) use columns::sync_playlist_table_state;
pub(crate) use hero_banner::HeroBannerCache;

use crate::SondeApp;
use crate::library_views::ActivePane;
use crate::panes::{DragTracksPayload, PendingAction, pointer_pressed_in_pane};
use crate::playlist_state::PlaylistDisplayRow;
use crate::theme::{ThemeTokens, begin_sonde_scrollbar, restore_sonde_scrollbar};
use columns::{compute_auto_fit_column_width, playlist_col_id, playlist_col_range};
use eframe::egui;
use egui::Sense;
use egui_table::{Column, HeaderRow, Table, TableState};
use menus::draw_empty_playlist_context_menu;
use table::PlaylistTableDelegate;

pub(crate) fn show_playlist_view(
    app: &mut SondeApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    let pane_rect = ui.available_rect_before_wrap();
    if pointer_pressed_in_pane(ui, pane_rect) {
        app.active_pane = ActivePane::Playlist;
    }
    let os_drop = app.os_drop_frame.clone();
    tab_bar::draw_playlist_tab_bar(app, action, tokens, ui, &os_drop);
    ui.separator();

    hero_banner::draw_active_filter_banner(app, action, tokens, ui);

    let table_drop_rect = ui.available_rect_before_wrap();
    let active_is_manual = app.playlist.active_is_manual();
    let can_insert_at_pos = active_is_manual;
    let internal_drag_active = action.playlist.drop_tracks_to_playlist.is_none()
        && egui::DragAndDrop::payload::<DragTracksPayload>(ui.ctx())
            .is_some_and(|p| p.source_playlist_idx != Some(app.playlist.active_idx));
    let os_drag_active = os_drop.hovered
        || (!os_drop.dropped_paths.is_empty()
            && action.playlist.drop_os_paths_to_playlist.is_none()
            && action.tools.drop_artist_image.is_none())
        || (!os_drop.dropped_urls.is_empty()
            && action.playlist.drop_os_urls_to_playlist.is_none());
    let internal_pos = if internal_drag_active {
        ui.ctx()
            .input(|i| i.pointer.interact_pos().or_else(|| i.pointer.latest_pos()))
    } else {
        None
    };
    let internal_in_table = internal_drag_active
        && internal_pos
            .is_some_and(|p| table_drop_rect.contains(p) && ui.ctx().layer_id_at(p) == Some(ui.layer_id()));
    let os_in_table = os_drag_active
        && crate::panes::rect_contains_os_pointer(ui, table_drop_rect, os_drop.cursor_pos);
    let drop_cursor_pos = if os_in_table {
        os_drop.cursor_pos.or(internal_pos)
    } else if internal_in_table {
        internal_pos
    } else {
        None
    };
    let pointer_in_table = internal_in_table || os_in_table;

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
    let frame_input = table::TableFrameInput::capture(ui);
    let body_font = egui::FontSelection::Default.resolve(ui.style());
    let mono_small_font = egui::FontId::new(
        egui::TextStyle::Small.resolve(ui.style()).size,
        egui::FontFamily::Monospace,
    );
    let mut delegate = PlaylistTableDelegate {
        app,
        action,
        tokens,
        backdrop_rendered: app.appearance.backdrop_rendered,
        can_reorder,
        grouped,
        frame_input,
        body_font,
        mono_small_font,
        table_x_range: (table_drop_rect.left(), table_drop_rect.right()),
        last_eval_row: None,
        col0_buf: String::with_capacity(16),
        header_dividers: Vec::with_capacity(app.columns.len()),
        external_drop_pos: (pointer_in_table && can_insert_at_pos)
            .then_some(drop_cursor_pos)
            .flatten(),
        hover_drop_insert: None,
        header_bottom_y: None,
        last_row_bottom: None,
        saved_scroll_style: None,
    };

    let mut table = Table::new()
        .id_salt("playlist_table")
        .num_rows(num_rows)
        .columns(cols)
        .headers([HeaderRow::new(24.0)])
        .highlight_hovered_row(false);
    if let Some((row, align)) = scroll_target {
        table = table.scroll_to_row(row as u64, align);
    }
    let prev_selectable = ui.style().interaction.selectable_labels;
    let prev_table_striped = ui.visuals().table.striped;
    ui.style_mut().interaction.selectable_labels = false;
    ui.visuals_mut().table.striped = false;
    let saved_scroll = begin_sonde_scrollbar(ui);
    delegate.saved_scroll_style = Some(saved_scroll);
    table.show(ui, &mut delegate);
    restore_sonde_scrollbar(ui, &saved_scroll);
    ui.visuals_mut().table.striped = prev_table_striped;
    ui.style_mut().interaction.selectable_labels = prev_selectable;

    let hover_drop_insert = delegate.hover_drop_insert;
    let header_bottom_y = delegate.header_bottom_y;
    let last_row_bottom = delegate.last_row_bottom;
    let header_dividers = std::mem::take(&mut delegate.header_dividers);
    drop(delegate);

    let empty_top = last_row_bottom
        .map(|(_, y)| y)
        .or(header_bottom_y)
        .unwrap_or(table_drop_rect.top() + 24.0);
    let empty_right = (table_drop_rect.right() - 12.0).max(table_drop_rect.left() + 1.0);
    if table_drop_rect.bottom() - empty_top >= 8.0 && empty_right - table_drop_rect.left() >= 8.0 {
        let empty_rect = egui::Rect::from_min_max(
            egui::pos2(table_drop_rect.left(), empty_top),
            egui::pos2(empty_right, table_drop_rect.bottom()),
        );
        let empty_resp = ui.interact(empty_rect, table_id.with("empty_area"), Sense::click());
        empty_resp.context_menu(|ui| draw_empty_playlist_context_menu(app, action, ui));
    }

    let drop_hover_insert = hover_drop_insert.or_else(|| {
        if !(pointer_in_table && can_insert_at_pos && !app.playlist.visible_track_ids.is_empty()) {
            return None;
        }
        let pos = drop_cursor_pos?;
        if let Some((end_idx, bottom_y)) = last_row_bottom
            && header_bottom_y.is_none_or(|hb| pos.y >= hb)
            && pos.y >= bottom_y
        {
            return Some((end_idx, bottom_y.min(table_drop_rect.bottom() - 1.5)));
        }
        None
    });

    if pointer_in_table {
        if let Some((_, line_y)) = drop_hover_insert {
            let p = ui.painter();
            p.line_segment(
                [
                    egui::Pos2::new(table_drop_rect.left() + 2.0, line_y),
                    egui::Pos2::new(table_drop_rect.right() - 2.0, line_y),
                ],
                egui::Stroke::new(2.5, tokens.accent),
            );
        } else if internal_in_table || (os_in_table && os_drop.hovered) {
            ui.painter().rect_stroke(
                table_drop_rect.shrink(1.0),
                4.0,
                egui::Stroke::new(2.0, tokens.accent),
                egui::StrokeKind::Inside,
            );
        }

        let insert_at = drop_hover_insert
            .and_then(|(vis_idx, _)| app.resolve_playlist_insert_idx(app.playlist.active_idx, vis_idx));

        if internal_in_table
            && ui.input(|i| i.pointer.any_released())
            && let Some(taken) = egui::DragAndDrop::take_payload::<DragTracksPayload>(ui.ctx())
        {
            let target = active_is_manual.then_some(app.playlist.active_idx);
            action.playlist.drop_tracks_to_playlist = Some((
                target,
                taken.track_ids.clone(),
                taken.playlist_name.clone(),
            ));
            if target.is_some() {
                action.playlist.drop_insert_at = insert_at;
            }
        }
        if os_in_table {
            let target = active_is_manual.then_some(app.playlist.active_idx);
            if !os_drop.dropped_paths.is_empty()
                && action.playlist.drop_os_paths_to_playlist.is_none()
                && action.tools.drop_artist_image.is_none()
            {
                action.playlist.drop_os_paths_to_playlist = Some((target, os_drop.dropped_paths));
                if target.is_some() {
                    action.playlist.drop_insert_at = insert_at;
                }
            }
            if !os_drop.dropped_urls.is_empty()
                && action.playlist.drop_os_urls_to_playlist.is_none()
            {
                action.playlist.drop_os_urls_to_playlist = Some((target, os_drop.dropped_urls));
                if target.is_some() {
                    action.playlist.drop_insert_at = insert_at;
                }
            }
        }
    }

    // Column resizing is restricted exclusively to the top header row dividers;
    // double-clicking a header divider auto-fits the column to its widest element.
    let grab_r = ui.style().interaction.resize_grab_radius_side.max(4.0);
    let mut updates = Vec::new();
    for &(col_nr, mut x, yrange) in &header_dividers {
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

