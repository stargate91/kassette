use crate::RustbarApp;
use crate::jobs::{
    spawn_album_rg_scan, spawn_cover_embed, spawn_dr_analysis, spawn_lyrics_fetch,
    spawn_radio_search, spawn_track_rg_scan,
};
use crate::modals::PrefTab;
use crate::panes::PaneKind;
use crate::playback_order::reorder_manual_selection;
use crate::state::{
    ColumnSpec, LibraryViewMode, PlaylistSortField, TagEditDraft, compile_columns,
    eval_facet_values,
};
use eframe::egui;
use rb_audio::AudioCommand;
use rb_core::{Track, TrackId};
use std::path::PathBuf;
use tracing::error;

#[derive(Clone, Copy)]
pub(crate) enum AlbumContextAction {
    Play,
    SendToCurrent,
    AddToCurrent,
    SendToNew,
}

fn apply_track_batch_context(
    app: &mut RustbarApp,
    kind: AlbumContextAction,
    label: String,
    ids: Vec<TrackId>,
) {
    if ids.is_empty() {
        return;
    }
    match kind {
        AlbumContextAction::Play => {
            app.play_library_tracks(&ids, None);
        }
        AlbumContextAction::SendToNew => {
            app.create_playlist_with_tracks(label, ids);
        }
        AlbumContextAction::SendToCurrent | AlbumContextAction::AddToCurrent => {
            let replace = matches!(kind, AlbumContextAction::SendToCurrent);
            if !app.add_tracks_to_playlist_idx(app.active_playlist_idx, ids.clone(), replace) {
                app.create_playlist_with_tracks(label, ids);
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct PendingAction {
    pub(crate) play_row: Option<usize>,
    pub(crate) click_row: Option<(usize, bool, bool)>,
    pub(crate) select_library_node: Option<(Option<String>, Option<TrackId>)>,
    pub(crate) play_library_tracks: Option<(Vec<TrackId>, Option<TrackId>)>,
    pub(crate) album_filter: Option<Option<(String, Option<String>)>>,
    pub(crate) album_context: Option<(AlbumContextAction, String, Option<String>)>,
    pub(crate) library_node_filter: Option<Option<(String, Vec<TrackId>)>>,
    pub(crate) library_node_context: Option<(AlbumContextAction, String, Vec<TrackId>)>,
    pub(crate) library_view_mode: Option<LibraryViewMode>,
    pub(crate) drop_tracks_to_playlist: Option<(Option<usize>, Vec<TrackId>)>,
    pub(crate) drop_os_paths_to_playlist: Option<(Option<usize>, Vec<PathBuf>)>,
    pub(crate) rebuild_filter: bool,
    pub(crate) schedule_filter_debounce: bool,
    pub(crate) switch_playlist: Option<usize>,
    pub(crate) delete_playlist: Option<usize>,
    pub(crate) new_playlist: bool,
    pub(crate) rename_playlist: Option<usize>,
    pub(crate) edit_autoplaylist: Option<usize>,
    pub(crate) toggle_sort_col: Option<usize>,
    pub(crate) clear_sort_col: bool,
    pub(crate) scan_rg_tracks: Vec<Track>,
    pub(crate) scan_album_rg_tracks: Option<Vec<Track>>,
    pub(crate) analyze_dr_tracks: Option<(String, Vec<Track>)>,
    pub(crate) save_tags: Option<TagEditDraft>,
    pub(crate) discard_tags: bool,
    pub(crate) set_rating: Option<(Vec<TrackId>, Option<u8>)>,
    pub(crate) open_file_ops: Option<Vec<Track>>,
    pub(crate) open_converter: Option<Vec<Track>>,
    pub(crate) open_properties: Option<Option<Vec<usize>>>,
    pub(crate) open_musicbrainz: Option<Vec<Track>>,
    pub(crate) embed_cover: Option<(Vec<Track>, Vec<u8>)>,
    pub(crate) open_abx: Option<(Track, Track)>,
    pub(crate) move_row_delta: isize,
    pub(crate) set_dragging_row: Option<Option<usize>>,
    pub(crate) drag_drop_reorder: Option<(usize, usize)>,
    pub(crate) send_to_playlist: Option<(usize, Vec<TrackId>)>,
    pub(crate) remove_selected: bool,
    pub(crate) queue_add: Option<(Vec<TrackId>, bool)>,
    pub(crate) queue_remove_ids: Vec<TrackId>,
    pub(crate) queue_remove_idx: Option<usize>,
    pub(crate) queue_move: Option<(usize, isize)>,
    pub(crate) queue_flush: bool,
    pub(crate) queue_play_idx: Option<usize>,
    pub(crate) facet_select: Option<(usize, Option<String>)>,
    pub(crate) facet_pattern_change: Option<(usize, String)>,
    pub(crate) facet_reset: bool,
    pub(crate) facet_play: Option<(usize, String)>,
    pub(crate) click_row_range: Option<(std::ops::Range<usize>, bool, bool)>,
    pub(crate) toggle_group_albums: bool,
    pub(crate) toggle_group_collapse: Option<String>,
    pub(crate) seek_ms: Option<u64>,
    pub(crate) sync_col_widths: Option<Vec<(usize, f32)>>,
    pub(crate) set_playlist_table_id: Option<egui::Id>,
    pub(crate) duplicate_playlist: Option<usize>,
    pub(crate) sort_playlist: Option<(usize, PlaylistSortField)>,
    pub(crate) set_dragging_tab: Option<Option<usize>>,
    pub(crate) reorder_playlist_tab: Option<(usize, usize)>,
    pub(crate) set_dragging_col: Option<Option<usize>>,
    pub(crate) reorder_column: Option<(usize, usize)>,
    pub(crate) toggle_preset_column: Option<(&'static str, &'static str, f32)>,
    pub(crate) reset_default_columns: bool,
    pub(crate) open_prefs_tab: Option<PrefTab>,
    pub(crate) save_filter_as_autoplaylist: Option<String>,
    pub(crate) fetch_lyrics: Option<TrackId>,
    pub(crate) search_radio: Option<(String, String)>,
    pub(crate) play_or_add_stream: Option<(String, String, bool)>,
    pub(crate) play_tracks_ids: Option<(Vec<TrackId>, bool)>,
    pub(crate) close_pane: Option<PaneKind>,
    pub(crate) reject_library_os_drop: bool,
}

impl PendingAction {
    pub(crate) fn apply(self, app: &mut RustbarApp, ctx: &egui::Context) {
        if self.reject_library_os_drop {
            app.os_drop_consumed = true;
            app.log("Library folders can only be added in Preferences -> Media Library.");
        }
        if let Some(tid) = self.set_playlist_table_id {
            app.playlist_table_id = Some(tid);
        }
        if let Some(dragging) = self.set_dragging_tab {
            app.dragging_tab = dragging;
        }
        if let Some((from, to)) = self.reorder_playlist_tab {
            app.reorder_playlist_tab(from, to);
            app.dragging_tab = None;
        }
        if let Some(dragging_col) = self.set_dragging_col {
            app.dragging_col = dragging_col;
        }
        if let Some((from, to)) = self.reorder_column {
            reorder_playlist_column(app, ctx, from, to);
            app.dragging_col = None;
        }
        if let Some(idx) = self.duplicate_playlist {
            app.duplicate_playlist(idx);
        }
        if let Some((idx, field)) = self.sort_playlist {
            app.sort_manual_playlist(idx, field);
        }
        if let Some((title, pattern, width)) = self.toggle_preset_column {
            if let Some(pos) = app
                .columns
                .iter()
                .position(|c| c.pattern.eq_ignore_ascii_case(pattern) || c.title.eq_ignore_ascii_case(title))
                && pos > 0
            {
                app.columns.remove(pos);
            } else {
                app.columns.push(ColumnSpec {
                    title: title.into(),
                    pattern: pattern.into(),
                    width,
                });
            }
            app.compiled_cols = compile_columns(&app.columns);
            app.clear_cell_caches();
            if let Some(tid) = app.playlist_table_id {
                crate::panes::playlist::sync_playlist_table_state(ctx, tid, &app.columns);
            }
        }
        if self.reset_default_columns {
            app.columns = ColumnSpec::defaults();
            app.compiled_cols = compile_columns(&app.columns);
            app.clear_cell_caches();
            if let Some(tid) = app.playlist_table_id {
                crate::panes::playlist::sync_playlist_table_state(ctx, tid, &app.columns);
            }
        }
        if let Some(tab) = self.open_prefs_tab {
            app.prefs_state.tab = tab;
            app.prefs_state.open = true;
        }
        if let Some(query) = self.save_filter_as_autoplaylist {
            app.autoplaylist_dlg.editing_playlist_idx = None;
            app.autoplaylist_dlg.name = format!("Auto: {}", query.trim());
            app.autoplaylist_dlg.query = query.trim().to_string();
            app.autoplaylist_dlg.open = true;
        }
        if let Some(widths) = self.sync_col_widths {
            for (idx, w) in widths {
                if let Some(col) = app.columns.get_mut(idx) {
                    col.width = w;
                }
            }
        }
        if let Some(idx) = self.delete_playlist
            && app.playlists.len() > 1
            && idx < app.playlists.len()
        {
            let removed = app.playlists.remove(idx);
            if removed.id.0 > 0
                && let Err(e) = app.db.delete_playlist(removed.id)
            {
                error!("Failed to delete playlist {}: {e}", removed.id.0);
                app.log(format!("DB error deleting playlist: {e}"));
            }
            app.active_playlist_idx = app.active_playlist_idx.min(app.playlists.len() - 1);
            app.rebuild_visible_rows();
        }
        if self.new_playlist {
            app.create_manual_playlist();
        }
        if let Some(idx) = self.rename_playlist
            && let Some(pl) = app.playlists.get(idx)
            && pl.auto_query.is_none()
        {
            app.rename_playlist_dlg.playlist_idx = Some(idx);
            app.rename_playlist_dlg.name = pl.name.clone();
            app.rename_playlist_dlg.open = true;
        }
        if let Some(idx) = self.switch_playlist {
            app.active_playlist_idx = idx;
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
            match app.sort_col {
                Some((c, true)) if c == col_nr => {
                    app.sort_col = Some((col_nr, false));
                    app.apply_sort(col_nr, false);
                }
                Some((c, false)) if c == col_nr => {
                    app.sort_col = None;
                    app.rebuild_visible_rows();
                }
                _ => {
                    app.sort_col = Some((col_nr, true));
                    app.apply_sort(col_nr, true);
                }
            }
            app.rebuild_shuffle_deck();
        }
        if self.clear_sort_col {
            app.sort_col = None;
            app.rebuild_visible_rows();
            app.rebuild_shuffle_deck();
        }
        if let Some(mode) = self.library_view_mode
            && mode != app.library_view_mode
        {
            app.library_view_mode = mode;
            app.library_node_filter = None;
            app.album_filter = None;
            app.invalidate_album_tree();
            app.rebuild_visible_rows();
        }
        if let Some(filter) = self.album_filter {
            if filter.is_some() {
                app.clear_library_browse_filters();
            }
            app.album_filter = filter;
            app.pending_playlist_filter_at = None;
            app.rebuild_visible_rows();
        } else if let Some(node_filter) = self.library_node_filter {
            if node_filter.is_some() {
                app.clear_library_browse_filters();
            }
            app.library_node_filter = node_filter;
            app.pending_playlist_filter_at = None;
            app.rebuild_visible_rows();
        } else if self.rebuild_filter {
            app.pending_playlist_filter_at = None;
            app.rebuild_visible_rows();
        } else if self.schedule_filter_debounce {
            app.pending_playlist_filter_at =
                Some(std::time::Instant::now() + std::time::Duration::from_millis(100));
        }
        if let Some((key, tid)) = self.select_library_node {
            app.selected_library_key = key;
            app.selected_library_track_id = tid;
            app.clear_playlist_selection();
            if !app.tag_draft.as_ref().is_some_and(|d| d.dirty) {
                app.tag_draft = None;
            }
        }
        if let Some((ids, start_tid)) = self.play_library_tracks {
            app.play_library_tracks(&ids, start_tid);
        }
        if let Some((row, ctrl, shift)) = self.click_row {
            app.selected_library_track_id = None;
            if shift {
                app.extend_selection_to_row(row, !ctrl);
            } else if ctrl {
                if !app.selected_rows.remove(&row) {
                    app.selected_rows.insert(row);
                }
                app.primary_row = Some(row);
                app.selection_anchor = Some(row);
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
            && let Some(pl) = app.playlists.get(idx)
            && let Some(ref q) = pl.auto_query
        {
            app.autoplaylist_dlg.editing_playlist_idx = Some(idx);
            app.autoplaylist_dlg.name = pl.name.clone();
            app.autoplaylist_dlg.query = q.clone();
            app.autoplaylist_dlg.open = true;
        }
        if let Some((kind, artist, album)) = self.album_context {
            let ids = app.tracks_for_album_filter(&artist, album.as_deref());
            let label = match &album {
                Some(alb) => format!("{artist} - {alb}"),
                None => artist,
            };
            apply_track_batch_context(app, kind, label, ids);
        }
        if let Some((kind, label, ids)) = self.library_node_context {
            apply_track_batch_context(app, kind, label, ids);
        }
        if let Some((target_pl, ids)) = self.drop_tracks_to_playlist
            && !ids.is_empty()
        {
            let count = ids.len();
            let added_to_existing = target_pl
                .is_some_and(|pl_idx| app.add_tracks_to_playlist_idx(pl_idx, ids.clone(), false));
            if !added_to_existing {
                let name = format!("Playlist {}", app.playlists.len() + 1);
                app.create_playlist_with_tracks(name.clone(), ids);
                app.log(format!("Created playlist '{name}' with {count} track(s)."));
            }
        }
        if let Some((target_pl, paths)) = self.drop_os_paths_to_playlist
            && !paths.is_empty()
        {
            app.os_drop_consumed = true;
            app.import_files_to_playlist(paths, target_pl);
        }
        if let Some(dragging) = self.set_dragging_row {
            app.dragging_row = dragging;
        }
        if let Some((from, to)) = self.drag_drop_reorder {
            app.dragging_row = None;
            if app.manual_reorder_allowed() {
                app.push_undo_snapshot();
                if let Some(pl) = app.playlists.get_mut(app.active_playlist_idx)
                    && let Some(new_sel) =
                        reorder_manual_selection(&mut pl.tracks, &app.selected_rows, from, to)
                {
                    app.save_playlist_persist(app.active_playlist_idx);
                    app.primary_row = new_sel.iter().next().copied();
                    app.selection_anchor = None;
                    app.selected_rows.replace(new_sel);
                    app.rebuild_visible_rows();
                    app.playback.sync_playing_row(&app.visible_track_ids);
                    app.queue_next_track();
                } else {
                    app.undo_stack.pop();
                }
            }
        }
        if self.remove_selected {
            app.remove_selected_from_playlist();
        }
        if self.move_row_delta != 0 {
            app.move_selected_rows(self.move_row_delta);
        }
        if let Some(row) = self.play_row {
            app.play_visible_row(row);
        }
        if let Some(album_tracks) = self.scan_album_rg_tracks {
            app.active_bg_jobs += 1;
            app.log(format!(
                "Scanning Album ReplayGain for {} track(s)...",
                album_tracks.len()
            ));
            spawn_album_rg_scan(album_tracks, app.bg_tx.clone());
        }
        for track in self.scan_rg_tracks {
            app.active_bg_jobs += 1;
            app.log(format!("Scanning ReplayGain for {}...", track.path.display()));
            spawn_track_rg_scan(track, app.bg_tx.clone());
        }
        if let Some((dr_title, dr_tracks)) = self.analyze_dr_tracks {
            app.active_bg_jobs += 1;
            app.log(format!(
                "Analyzing Dynamic Range for {} track(s)...",
                dr_tracks.len()
            ));
            spawn_dr_analysis(dr_title, dr_tracks, app.bg_tx.clone());
        }
        if self.discard_tags {
            app.tag_draft = None;
        }
        if let Some((ids, rating)) = self.set_rating {
            app.set_tracks_rating(&ids, rating);
        }
        if let Some(draft) = self.save_tags {
            let updated: Vec<Track> = draft
                .track_ids
                .iter()
                .filter_map(|tid| {
                    let &idx = app.track_index.get(tid)?;
                    let mut t = app.tracks[idx].clone();
                    draft.apply_to_tag_map(&mut t.tags);
                    Some(t)
                })
                .collect();
            if let Some(ref mut d) = app.tag_draft {
                d.dirty = false;
            }
            app.persist_tag_updates(updated, "Tag Editor");
        }
        if let Some(tracks) = self.open_file_ops {
            app.file_ops_dlg.tracks = tracks;
            app.file_ops_dlg.open = true;
        }
        if let Some(tracks) = self.open_converter {
            app.converter_dlg.tracks = tracks;
            app.converter_dlg.open = true;
        }
        if let Some(rows_opt) = self.open_properties {
            if let Some(rows) = rows_opt
                && !rows.is_empty()
            {
                app.primary_row = rows.first().copied();
                app.selection_anchor = app.primary_row;
                app.selected_rows.replace(rows.into_iter().collect());
                if !app.tag_draft.as_ref().is_some_and(|d| d.dirty) {
                    app.tag_draft = None;
                }
            }
            app.focus_or_open_properties();
        }
        if let Some(tracks) = self.open_musicbrainz
            && !tracks.is_empty()
        {
            let first = &tracks[0];
            app.musicbrainz_dlg.artist_query = first
                .tags
                .get_first("ALBUM ARTIST")
                .or_else(|| first.tags.get_first("ARTIST"))
                .unwrap_or("")
                .to_string();
            app.musicbrainz_dlg.album_query =
                first.tags.get_first("ALBUM").unwrap_or("").to_string();
            app.musicbrainz_dlg.tracks = tracks;
            app.musicbrainz_dlg.candidates.clear();
            app.musicbrainz_dlg.selected_mbid = None;
            app.musicbrainz_dlg.detail = None;
            app.musicbrainz_dlg.error = None;
            app.musicbrainz_dlg.open = true;
        }
        if let Some((tracks, img_bytes)) = self.embed_cover
            && !tracks.is_empty()
        {
            app.active_bg_jobs += 1;
            app.log(format!("Embedding cover art into {} file(s)...", tracks.len()));
            spawn_cover_embed(tracks, img_bytes, app.bg_tx.clone());
        }
        if self.queue_flush {
            app.flush_queue();
        }
        if !self.queue_remove_ids.is_empty() {
            app.remove_tracks_from_queue(&self.queue_remove_ids);
        }
        if let Some(idx) = self.queue_remove_idx
            && app.playback.remove_queue_index(idx)
        {
            app.queue_next_track();
        }
        if let Some((idx, delta)) = self.queue_move
            && app.playback.move_queue_item(idx, delta)
        {
            app.queue_next_track();
        }
        if let Some((tids, front)) = self.queue_add {
            app.enqueue_tracks(&tids, front);
        }
        if let Some(idx) = self.queue_play_idx
            && let Some(tid) = app.playback.take_queue_index(idx)
        {
            app.play_track_id(tid, None, true);
        }
        if self.toggle_group_albums {
            app.group_by_album = !app.group_by_album;
            app.rebuild_display_rows();
        }
        if let Some(group_key) = self.toggle_group_collapse {
            app.toggle_album_group(&group_key);
        }
        if self.facet_reset {
            app.facets.selected.fill(None);
            app.rebuild_facets();
            app.rebuild_visible_rows();
        }
        if let Some((col_idx, pat)) = self.facet_pattern_change
            && col_idx < app.facets.patterns.len()
        {
            app.facets.patterns[col_idx] = pat;
            app.facets.selected[col_idx..].fill(None);
            app.rebuild_facets();
            app.rebuild_visible_rows();
        }
        if let Some((col_idx, val_opt)) = self.facet_select
            && col_idx < app.facets.selected.len()
        {
            if val_opt.is_some() {
                app.album_filter = None;
                app.library_node_filter = None;
            }
            app.facets.selected[col_idx] = val_opt;
            app.facets.selected[(col_idx + 1)..].fill(None);
            app.rebuild_facets();
            app.rebuild_visible_rows();
        }
        if let Some((col_idx, val)) = self.facet_play
            && col_idx < app.facets.selected.len()
        {
            app.album_filter = None;
            app.library_node_filter = None;
            app.facets.selected[col_idx] = Some(val.clone());
            app.facets.selected[(col_idx + 1)..].fill(None);
            app.rebuild_facets();
            if let Some(Some(tf)) = app.facets.compiled.get(col_idx) {
                let pat = app
                    .facets
                    .patterns
                    .get(col_idx)
                    .map(String::as_str)
                    .unwrap_or("");
                let ids: Vec<TrackId> = app
                    .tracks
                    .iter()
                    .filter(|t| {
                        t.in_library
                            && app.facets.matches_track(t, col_idx)
                            && eval_facet_values(pat, tf, t).iter().any(|v| v == &val)
                    })
                    .map(|t| t.id)
                    .collect();
                app.rebuild_visible_rows();
                app.play_library_tracks(&ids, None);
            }
        }
        if let Some((range, ctrl, shift)) = self.click_row_range {
            if !ctrl && !shift {
                app.selected_rows.clear();
            }
            for r in range.clone() {
                app.selected_rows.insert(r);
            }
            app.primary_row = Some(range.start);
            app.selection_anchor = Some(range.start);
            if !app.tag_draft.as_ref().is_some_and(|d| d.dirty) {
                app.tag_draft = None;
            }
            if app.playback.follows_cursor {
                app.queue_next_track();
            }
        }
        if let Some(ms) = self.seek_ms {
            app.audio.send(AudioCommand::SeekMs(ms));
        }
        if let Some((a, b)) = self.open_abx {
            app.abx_state.open_with_tracks(a, b);
        }
        if let Some(tid) = self.fetch_lyrics
            && app.lyrics.fetching != Some(tid)
            && let Some(t) = app.get_track(tid).cloned()
        {
            app.lyrics.fetching = Some(tid);
            app.active_bg_jobs += 1;
            let artist = rb_titlefmt::resolve_field("artist", &t).text;
            let title = rb_titlefmt::resolve_field("title", &t).text;
            app.log(format!("Looking up lyrics on LRCLIB for {artist} — {title}..."));
            spawn_lyrics_fetch(tid, t, app.bg_tx.clone());
        }
        if let Some((query, tag)) = self.search_radio
            && !app.radio.searching
        {
            app.radio.searching = true;
            app.radio.error = None;
            app.active_bg_jobs += 1;
            spawn_radio_search(query, tag, app.bg_tx.clone());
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
        if let Some(kind) = self.close_pane {
            app.close_pane_kind(kind);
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
    app: &mut RustbarApp,
    ctx: &egui::Context,
    from: usize,
    to: usize,
) {
    if from < 1 || to < 1 || from >= app.columns.len() || to >= app.columns.len() || from == to {
        return;
    }
    let col = app.columns.remove(from);
    app.columns.insert(to, col);
    app.sort_col = adjust_sort_col_after_move(app.sort_col, from, to);
    app.compiled_cols = compile_columns(&app.columns);
    app.clear_cell_caches();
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

