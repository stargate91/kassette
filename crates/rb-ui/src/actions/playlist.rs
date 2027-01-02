use crate::SondeApp;
use crate::column_spec::{ColumnSpec, compile_columns};
use crate::playlist_state::PlaylistSortField;
use eframe::egui;
use std::path::PathBuf;
use tracing::error;

#[derive(Default)]
pub(crate) struct PlaylistActions {
    pub(crate) set_playlist_table_id: Option<egui::Id>,
    pub(crate) set_dragging_tab: Option<Option<usize>>,
    pub(crate) reorder_playlist_tab: Option<(usize, usize)>,
    pub(crate) set_dragging_col: Option<Option<usize>>,
    pub(crate) reorder_column: Option<(usize, usize)>,
    pub(crate) duplicate_playlist: Option<usize>,
    pub(crate) export_playlist: Option<usize>,
    pub(crate) sort_playlist: Option<(usize, PlaylistSortField)>,
    pub(crate) sort_selection: Option<PlaylistSortField>,
    pub(crate) toggle_preset_column: Option<(&'static str, &'static str, f32)>,
    pub(crate) reset_default_columns: bool,
    pub(crate) save_filter_as_autoplaylist: Option<String>,
    pub(crate) sync_col_widths: Option<Vec<(usize, f32)>>,
    pub(crate) delete_playlist: Option<usize>,
    pub(crate) new_playlist: bool,
    pub(crate) rename_playlist: Option<usize>,
    pub(crate) commit_rename_playlist: Option<(usize, String)>,
    pub(crate) cancel_rename_playlist: bool,
    pub(crate) edit_autoplaylist: Option<usize>,
    pub(crate) switch_playlist: Option<usize>,
    pub(crate) send_to_playlist: Option<(usize, Vec<rb_core::TrackId>)>,
    pub(crate) toggle_sort_col: Option<usize>,
    pub(crate) clear_sort_col: bool,
    pub(crate) rebuild_filter: bool,
    pub(crate) schedule_filter_debounce: bool,
    pub(crate) click_row: Option<(usize, bool, bool)>,
    pub(crate) click_row_range: Option<(std::ops::Range<usize>, bool, bool)>,
    pub(crate) drop_tracks_to_playlist:
        Option<(Option<usize>, Vec<rb_core::TrackId>, Option<String>)>,
    pub(crate) drop_os_paths_to_playlist: Option<(Option<usize>, Vec<PathBuf>)>,
    pub(crate) drop_os_urls_to_playlist: Option<(Option<usize>, Vec<crate::os_drop::OsDroppedUrl>)>,
    pub(crate) drop_insert_at: Option<usize>,
    pub(crate) set_dragging_row: Option<Option<usize>>,
    pub(crate) drag_drop_reorder: Option<(usize, usize)>,
    pub(crate) remove_selected: bool,
    pub(crate) crop_selected: bool,
    pub(crate) cut_rows: Option<Vec<usize>>,
    pub(crate) copy_rows: Option<Vec<usize>>,
    pub(crate) paste_after_row: Option<Option<usize>>,
    pub(crate) select_all_rows: bool,
    pub(crate) move_row_delta: isize,
    pub(crate) play_row: Option<usize>,
    pub(crate) seek_ms: Option<u64>,
    pub(crate) play_or_add_stream: Option<(String, String, bool)>,
    pub(crate) play_tracks_ids: Option<(Vec<rb_core::TrackId>, bool)>,
    pub(crate) toggle_group_albums: bool,
    pub(crate) toggle_group_collapse: Option<String>,
}

impl PlaylistActions {
    pub(crate) fn apply(
        self,
        app: &mut SondeApp,
        ctx: &egui::Context,
        library_filter_updated: bool,
    ) {
        if let Some(tid) = self.set_playlist_table_id {
            app.playlist_table_id = Some(tid);
        }
        if let Some(dragging) = self.set_dragging_tab {
            app.playlist.dragging_tab = dragging;
        }
        if let Some((from, to)) = self.reorder_playlist_tab {
            app.playlist.renaming_tab = None;
            app.reorder_playlist_tab(from, to);
            app.playlist.dragging_tab = None;
        }
        if let Some(dragging_col) = self.set_dragging_col {
            app.playlist.dragging_col = dragging_col;
        }
        if let Some((from, to)) = self.reorder_column {
            reorder_playlist_column(app, ctx, from, to);
            app.playlist.dragging_col = None;
        }
        if let Some(idx) = self.duplicate_playlist {
            app.duplicate_playlist(idx);
        }
        if let Some(idx) = self.export_playlist {
            app.spawn_export_playlist_dialog(idx);
        }
        if let Some((idx, field)) = self.sort_playlist {
            app.sort_manual_playlist(idx, field);
        }
        if let Some(field) = self.sort_selection {
            app.sort_selection_in_playlist(field);
        }
        if let Some((title, pattern, width)) = self.toggle_preset_column {
            ColumnSpec::toggle_preset(&mut app.columns, title, pattern, width);
            app.compiled_cols = compile_columns(&app.columns);
            app.catalog.clear_cell_caches();
            if let Some(tid) = app.playlist_table_id {
                crate::panes::playlist::sync_playlist_table_state(ctx, tid, &app.columns);
            }
        }
        if self.reset_default_columns {
            app.columns = ColumnSpec::defaults();
            app.compiled_cols = compile_columns(&app.columns);
            app.catalog.clear_cell_caches();
            if let Some(tid) = app.playlist_table_id {
                crate::panes::playlist::sync_playlist_table_state(ctx, tid, &app.columns);
            }
        }
        if let Some(query) = self.save_filter_as_autoplaylist {
            app.modals.autoplaylist.editing_playlist_idx = None;
            app.modals.autoplaylist.name = format!("Auto: {}", query.trim());
            app.modals.autoplaylist.query = query.trim().to_string();
            app.modals.autoplaylist.open = true;
        }
        if let Some(widths) = self.sync_col_widths {
            for (idx, w) in widths {
                if let Some(col) = app.columns.get_mut(idx) {
                    col.width = w;
                }
            }
            if let Some(tid) = app.playlist_table_id {
                crate::panes::playlist::sync_playlist_table_state(ctx, tid, &app.columns);
            }
            ctx.request_repaint();
        }
        if let Some(idx) = self.delete_playlist
            && app.playlist.playlists.len() > 1
            && idx < app.playlist.playlists.len()
        {
            app.playlist.renaming_tab = None;
            let pl_id = app.playlist.playlists[idx].id;
            if pl_id.0 > 0
                && let Err(e) = app.write_db_sync(move |db| db.delete_playlist(pl_id))
            {
                error!("Failed to delete playlist {}: {e}", pl_id.0);
                app.log(format!("DB error deleting playlist: {e}"));
                return;
            }
            app.playlist.playlists.remove(idx);
            app.playlist.active_idx = app.playlist.active_idx.min(app.playlist.playlists.len() - 1);
            app.rebuild_visible_rows();
        }
        if self.new_playlist {
            app.playlist.renaming_tab = None;
            app.create_manual_playlist();
        }
        if self.cancel_rename_playlist {
            app.playlist.renaming_tab = None;
        }
        if let Some((idx, new_name)) = self.commit_rename_playlist {
            app.playlist.renaming_tab = None;
            let trimmed = new_name.trim();
            if !trimmed.is_empty()
                && let Some(prev_name) = app
                    .playlist
                    .playlists
                    .get(idx)
                    .filter(|pl| pl.auto_query.is_none())
                    .map(|pl| pl.name.clone())
            {
                app.playlist.playlists[idx].name = trimmed.to_string();
                if !app.save_playlist_persist(idx) {
                    app.playlist.playlists[idx].name = prev_name;
                }
            }
        }
        if let Some(idx) = self.rename_playlist
            && let Some(pl) = app.playlist.playlists.get(idx)
            && pl.auto_query.is_none()
        {
            app.playlist.renaming_tab = Some((idx, pl.name.clone(), true));
        }
        if let Some(idx) = self.switch_playlist {
            app.playlist.active_idx = idx;
            app.clear_library_browse_filters();
            app.clear_playlist_selection();
            app.rebuild_visible_rows();
        }
        if let Some((target_pl_idx, tids)) = self.send_to_playlist {
            app.add_tracks_to_playlist_idx(target_pl_idx, tids, false);
        }
        if let Some(col_nr) = self.toggle_sort_col
            && col_nr > 0
        {
            match app.playlist.sort_col {
                Some((c, true)) if c == col_nr => {
                    app.playlist.sort_col = Some((col_nr, false));
                    app.apply_sort(col_nr, false);
                }
                Some((c, false)) if c == col_nr => {
                    let sel_snap = app.playlist.capture_selection_snapshot();
                    app.playlist.sort_col = None;
                    app.rebuild_visible_rows();
                    if let Some(snap) = sel_snap {
                        app.playlist.restore_selection_and_scroll(snap);
                    }
                }
                _ => {
                    app.playlist.sort_col = Some((col_nr, true));
                    app.apply_sort(col_nr, true);
                }
            }
            app.rebuild_shuffle_deck();
        }
        if self.clear_sort_col {
            let sel_snap = app.playlist.capture_selection_snapshot();
            app.playlist.sort_col = None;
            app.rebuild_visible_rows();
            if let Some(snap) = sel_snap {
                app.playlist.restore_selection_and_scroll(snap);
            }
            app.rebuild_shuffle_deck();
        }
        if !library_filter_updated {
            if self.rebuild_filter {
                app.playlist.pending_filter_at = None;
                app.rebuild_visible_rows();
            } else if self.schedule_filter_debounce {
                app.playlist.pending_filter_at =
                    Some(std::time::Instant::now() + std::time::Duration::from_millis(100));
            }
        }
        if let Some((row, ctrl, shift)) = self.click_row {
            app.browser.selected_track_id = None;
            if shift {
                app.extend_selection_to_row(row, !ctrl);
            } else if ctrl {
                if !app.playlist.selected_rows.remove(&row) {
                    app.playlist.selected_rows.insert(row);
                }
                app.playlist.primary_row = Some(row);
                app.playlist.selection_anchor = Some(row);
            } else {
                app.select_single_row(row);
            }
            if !app.tag_draft.as_ref().is_some_and(|d| d.dirty) {
                app.tag_draft = None;
            }
            if app.playback.follows_cursor {
                app.queue_next_track();
            }
        }
        if let Some(idx) = self.edit_autoplaylist
            && let Some(pl) = app.playlist.playlists.get(idx)
            && let Some(ref q) = pl.auto_query
        {
            app.modals.autoplaylist.editing_playlist_idx = Some(idx);
            app.modals.autoplaylist.name = pl.name.clone();
            app.modals.autoplaylist.query = q.clone();
            app.modals.autoplaylist.open = true;
        }
        let insert_at = self.drop_insert_at;
        if let Some((target_pl, ids, suggested_name)) = self.drop_tracks_to_playlist
            && !ids.is_empty()
        {
            let count = ids.len();
            match target_pl {
                Some(pl_idx) => {
                    if !app.insert_tracks_to_playlist_idx_at(pl_idx, ids, insert_at, false) {
                        app.log(
                            "Cannot add tracks to this playlist (it may be an autoplaylist).",
                        );
                    }
                }
                None => {
                    let name = suggested_name
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| app.playlist.next_default_playlist_name());
                    app.create_playlist_with_tracks(name.clone(), ids);
                    app.log(format!("Created playlist '{name}' with {count} track(s)."));
                }
            }
        }
        if let Some((target_pl, paths)) = self.drop_os_paths_to_playlist
            && !paths.is_empty()
        {
            app.os_drop_consumed = true;
            app.import_files_to_playlist_at(paths, target_pl, insert_at);
        }
        if let Some((target_pl, urls)) = self.drop_os_urls_to_playlist
            && !urls.is_empty()
        {
            app.os_drop_consumed = true;
            app.import_dropped_urls_at(urls, Some(target_pl), insert_at);
        }
        if let Some(dragging) = self.set_dragging_row {
            app.playlist.dragging_row = dragging;
        }
        if let Some((from, to)) = self.drag_drop_reorder {
            app.playlist.dragging_row = None;
            if let Some(pl_idx) = app.playlist.drag_drop_reorder(from, to, &app.facets) {
                app.save_playlist_persist(pl_idx);
                app.rebuild_visible_rows();
                app.playback.sync_playing_row(&app.playlist.visible_track_ids);
                app.queue_next_track();
            }
        }
        if self.remove_selected {
            app.remove_selected_from_playlist();
        }
        if self.crop_selected {
            app.crop_selected_from_playlist();
        }
        if let Some(rows) = self.cut_rows {
            app.cut_selected_tracks(Some(rows));
        }
        if let Some(rows) = self.copy_rows {
            app.copy_selected_tracks(Some(rows));
        }
        if let Some(after_row) = self.paste_after_row {
            app.paste_clipboard_tracks(after_row);
        }
        if self.select_all_rows {
            app.playlist.selection_anchor = None;
            app.playlist
                .selected_rows
                .replace((0..app.playlist.visible_track_ids.len()).collect());
            if !app.playlist.visible_track_ids.is_empty() {
                app.playlist.primary_row = Some(0);
            }
        }
        if self.move_row_delta != 0 {
            app.move_selected_rows(self.move_row_delta);
        }
        if let Some(row) = self.play_row {
            app.play_visible_row(row);
        }
        if let Some(ms) = self.seek_ms {
            app.seek_to_ms(ms);
        }
        if let Some((url, name, play_now)) = self.play_or_add_stream {
            app.add_or_insert_stream_track(&url, Some(&name), play_now);
        }
        if let Some((mut ids, shuffle)) = self.play_tracks_ids
            && !ids.is_empty()
        {
            if shuffle {
                app.playback.shuffle_slice(&mut ids);
            }
            app.play_library_tracks(&ids, None);
        }
        if self.toggle_group_albums {
            app.playlist.group_by_album = !app.playlist.group_by_album;
            app.rebuild_display_rows();
        }
        if let Some(group_key) = self.toggle_group_collapse {
            app.toggle_album_group(&group_key);
        }
        if let Some((range, ctrl, shift)) = self.click_row_range {
            if !ctrl && !shift {
                app.playlist.selected_rows.clear();
            }
            for r in range.clone() {
                app.playlist.selected_rows.insert(r);
            }
            app.playlist.primary_row = Some(range.start);
            app.playlist.selection_anchor = Some(range.start);
            if !app.tag_draft.as_ref().is_some_and(|d| d.dirty) {
                app.tag_draft = None;
            }
            if app.playback.follows_cursor {
                app.queue_next_track();
            }
        }
    }
}

fn adjust_sort_col_after_move(
    sort_col: Option<(usize, bool)>,
    from: usize,
    to: usize,
) -> Option<(usize, bool)> {
    let (sc, asc) = sort_col?;
    let new_sc = if sc == from {
        to
    } else if from < to && sc > from && sc <= to {
        sc - 1
    } else if to < from && sc >= to && sc < from {
        sc + 1
    } else {
        sc
    };
    Some((new_sc, asc))
}

fn reorder_playlist_column(
    app: &mut SondeApp,
    ctx: &egui::Context,
    from: usize,
    to: usize,
) {
    if from < 1 || to < 1 || from >= app.columns.len() || to >= app.columns.len() || from == to {
        return;
    }
    let col = app.columns.remove(from);
    app.columns.insert(to, col);
    app.playlist.sort_col = adjust_sort_col_after_move(app.playlist.sort_col, from, to);
    app.compiled_cols = compile_columns(&app.columns);
    app.catalog.clear_cell_caches();
    if let Some(tid) = app.playlist_table_id {
        crate::panes::playlist::sync_playlist_table_state(ctx, tid, &app.columns);
    }
}

#[cfg(test)]
mod tests {
    use super::adjust_sort_col_after_move;

    #[test]
    fn adjust_sort_col_tracks_column_reordering() {
        assert_eq!(adjust_sort_col_after_move(Some((2, true)), 2, 5), Some((5, true)));
        assert_eq!(adjust_sort_col_after_move(Some((4, false)), 2, 5), Some((3, false)));
        assert_eq!(adjust_sort_col_after_move(Some((3, true)), 5, 2), Some((4, true)));
        assert_eq!(adjust_sort_col_after_move(Some((1, true)), 2, 5), Some((1, true)));
        assert_eq!(adjust_sort_col_after_move(None, 2, 5), None);
    }
}

