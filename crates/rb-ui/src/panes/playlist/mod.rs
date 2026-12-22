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
        && active_is_manual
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
            action.playlist.drop_tracks_to_playlist =
                Some((Some(app.playlist.active_idx), taken.track_ids.clone()));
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
        if !os_dropped.is_empty() && action.playlist.drop_os_paths_to_playlist.is_none() {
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
                .resizable(true)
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

    // Sync user column resizing back into ColumnSpec only when pointer interacted near the table.
    let pointer_interacted = ui.input(|i| {
        i.pointer.any_released() || (pointer_in_table && i.pointer.any_down())
    });
    if pointer_interacted && let Some(tstate) = TableState::load(ui.ctx(), table_id) {
        let mut updates = Vec::new();
        for (idx, spec) in app.columns.iter().enumerate() {
            if let Some(cs) = tstate.columns.get(&playlist_col_id(idx))
                && (cs.width - spec.width).abs() > 0.5
            {
                updates.push((idx, cs.width));
            }
        }
        if !updates.is_empty() {
            action.playlist.sync_col_widths = Some(updates);
        }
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
}

