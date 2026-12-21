mod hero_banner;
mod tab_bar;
mod table;

use crate::RustbarApp;
use crate::panes::{DragTracksPayload, PendingAction};
use crate::state::PlaylistDisplayRow;
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::Align;
use egui_table::{Column, HeaderRow, Table, TableState};
use table::PlaylistTableDelegate;

pub(crate) fn show_playlist_view(
    app: &mut RustbarApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    let (os_hovered, os_dropped): (bool, Vec<std::path::PathBuf>) = ui.input(|i| {
        (
            !i.raw.hovered_files.is_empty(),
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect(),
        )
    });

    tab_bar::draw_playlist_tab_bar(app, action, tokens, ui, os_hovered, &os_dropped);
    ui.separator();

    hero_banner::draw_active_filter_banner(app, action, tokens, ui);

    let table_drop_rect = ui.available_rect_before_wrap();
    let active_is_manual = app
        .playlists
        .get(app.active_playlist_idx)
        .is_some_and(|p| p.auto_query.is_none());
    let pointer_in_table = ui.rect_contains_pointer(table_drop_rect);

    if pointer_in_table
        && active_is_manual
        && let Some(payload) = egui::DragAndDrop::payload::<DragTracksPayload>(ui.ctx())
        && payload.source_playlist_idx != Some(app.active_playlist_idx)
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
            action.drop_tracks_to_playlist =
                Some((Some(app.active_playlist_idx), taken.track_ids.clone()));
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
        if !os_dropped.is_empty() && action.drop_os_paths_to_playlist.is_none() {
            let target = active_is_manual.then_some(app.active_playlist_idx);
            action.drop_os_paths_to_playlist = Some((target, os_dropped));
        }
    }

    let col_ids: Vec<egui::Id> = (0..app.columns.len())
        .map(|i| egui::Id::unique(("pl_col", i)))
        .collect();
    let cols: Vec<Column> = app
        .columns
        .iter()
        .enumerate()
        .map(|(i, c)| Column::new(c.width).id(col_ids[i]).resizable(true))
        .collect();

    let grouped = app.group_by_album;
    let num_rows = if grouped {
        app.display_rows.len() as u64
    } else {
        app.visible_track_ids.len() as u64
    };
    let scroll_target = app.scroll_to_row.take().and_then(|tr| {
        if grouped {
            app.display_rows
                .iter()
                .position(|d| matches!(d, PlaylistDisplayRow::TrackRow(r) if *r == tr))
                .or_else(|| {
                    app.display_rows.iter().position(|d| {
                        matches!(d, PlaylistDisplayRow::GroupHeader { track_rows, .. } if track_rows.contains(&tr))
                    })
                })
        } else {
            Some(tr)
        }
    });
    let can_reorder = app.manual_reorder_allowed();
    let mut delegate = PlaylistTableDelegate {
        app,
        action,
        tokens,
        can_reorder,
        grouped,
    };

    let mut table = Table::new()
        .id_salt("playlist_table")
        .num_rows(num_rows)
        .columns(cols)
        .headers([HeaderRow::new(24.0)])
        .highlight_hovered_row(true);
    if let Some(row) = scroll_target {
        table = table.scroll_to_row(row as u64, Some(Align::Center));
    }
    table.show(ui, &mut delegate);

    // Sync user column resizing back into ColumnSpec so it persists in PersistedUiState.
    let table_id = TableState::id(ui, egui::IdSalt::new("playlist_table"));
    if app.playlist_table_id != Some(table_id) {
        action.set_playlist_table_id = Some(table_id);
    }
    if let Some(tstate) = TableState::load(ui.ctx(), table_id) {
        let mut updates = Vec::new();
        for (idx, cid) in col_ids.iter().enumerate() {
            if let Some(cs) = tstate.columns.get(cid)
                && let Some(spec) = app.columns.get(idx)
                && (cs.width - spec.width).abs() > 0.5
            {
                updates.push((idx, cs.width));
            }
        }
        if !updates.is_empty() {
            action.sync_col_widths = Some(updates);
        }
    }

    if app.dragging_row.is_some()
        && ui.input(|i| i.pointer.any_released())
        && action.drag_drop_reorder.is_none()
    {
        action.set_dragging_row = Some(None);
    }
}

