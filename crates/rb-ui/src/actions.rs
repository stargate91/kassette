use crate::RustbarApp;
use crate::abx::{AbxAction, show_abx_window};
use crate::command_palette::show_command_palette;
use crate::jobs::{
    spawn_album_rg_scan, spawn_converter, spawn_cover_embed, spawn_dr_analysis, spawn_file_ops,
    spawn_lyrics_fetch, spawn_mb_apply, spawn_mb_detail, spawn_mb_search, spawn_radio_search,
    spawn_track_rg_scan,
};
use crate::modals::{
    MasstaggerAction, MbDialogAction, PrefTab, show_autoplaylist_dialog, show_converter_dialog,
    show_dr_report_dialog, show_file_ops_dialog, show_masstagger_dialog, show_musicbrainz_dialog,
    show_open_location_dialog, show_rename_playlist_dialog,
};
use crate::state::{
    ColumnSpec, LibraryViewMode, PlaylistSortField, TagEditDraft, compile_columns,
    eval_facet_value, reorder_manual_track,
};
use crate::theme::ThemeTokens;
use crate::widgets::draw_signal_path_popover;
use eframe::egui;
use rb_audio::AudioCommand;
use rb_core::{Playlist, PlaylistId, Track, TrackId};
use rb_library::masstagger::apply_guessed_tags;
use rb_library::ops::write_track_tags;
use std::path::PathBuf;
use tracing::{error, warn};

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
            let mut pl = Playlist {
                id: PlaylistId(0),
                name: label,
                tracks: ids,
                active_index: None,
                auto_query: None,
            };
            if let Ok(pid) = app.db.save_playlist(&pl) {
                pl.id = pid;
            }
            app.playlists.push(pl);
            app.active_playlist_idx = app.playlists.len() - 1;
            app.selected_rows.clear();
            app.primary_row = None;
            app.rebuild_visible_rows();
        }
        AlbumContextAction::SendToCurrent | AlbumContextAction::AddToCurrent => {
            if app
                .playlists
                .get(app.active_playlist_idx)
                .is_some_and(|pl| pl.auto_query.is_none())
            {
                app.push_undo_snapshot();
                if matches!(kind, AlbumContextAction::SendToCurrent) {
                    app.playlists[app.active_playlist_idx].tracks = ids;
                } else {
                    app.playlists[app.active_playlist_idx].tracks.extend(ids);
                }
                app.save_playlist_persist(app.active_playlist_idx);
                app.rebuild_visible_rows();
            } else {
                let mut pl = Playlist {
                    id: PlaylistId(0),
                    name: label,
                    tracks: ids,
                    active_index: None,
                    auto_query: None,
                };
                if let Ok(pid) = app.db.save_playlist(&pl) {
                    pl.id = pid;
                }
                app.playlists.push(pl);
                app.active_playlist_idx = app.playlists.len() - 1;
                app.rebuild_visible_rows();
            }
        }
    }
}

fn add_or_insert_stream_track(
    app: &mut RustbarApp,
    url: &str,
    name: Option<&str>,
    play_now: bool,
) {
    let Some(tid) = app.upsert_imported_track(std::path::Path::new(url), name) else {
        return;
    };
    let target_idx = if app
        .playlists
        .get(app.active_playlist_idx)
        .is_some_and(|pl| pl.auto_query.is_none())
    {
        Some(app.active_playlist_idx)
    } else {
        app.playlists.iter().position(|pl| pl.auto_query.is_none())
    };
    if let Some(idx) = target_idx {
        let pl = &mut app.playlists[idx];
        if !pl.tracks.contains(&tid) {
            pl.tracks.push(tid);
            app.save_playlist_persist(idx);
        }
    } else {
        let mut pl = Playlist {
            id: PlaylistId(0),
            name: "Radio Streams".into(),
            tracks: vec![tid],
            active_index: None,
            auto_query: None,
        };
        if let Ok(pid) = app.db.save_playlist(&pl) {
            pl.id = pid;
        }
        app.playlists.push(pl);
        app.active_playlist_idx = app.playlists.len() - 1;
    }
    app.rebuild_visible_rows();
    if play_now {
        app.play_track_id(tid, None, true);
    } else if let Some(lbl) = name {
        app.log(format!("Added radio station '{lbl}' to playlist."));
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
    pub(crate) switch_playlist: Option<usize>,
    pub(crate) delete_playlist: Option<usize>,
    pub(crate) new_playlist: bool,
    pub(crate) rename_playlist: Option<usize>,
    pub(crate) edit_autoplaylist: Option<usize>,
    pub(crate) toggle_sort_col: Option<usize>,
    pub(crate) scan_rg_tracks: Vec<Track>,
    pub(crate) scan_album_rg_tracks: Option<Vec<Track>>,
    pub(crate) analyze_dr_tracks: Option<(String, Vec<Track>)>,
    pub(crate) save_tags: Option<TagEditDraft>,
    pub(crate) discard_tags: bool,
    pub(crate) set_rating: Option<(Vec<TrackId>, Option<u8>)>,
    pub(crate) open_file_ops: Option<Vec<Track>>,
    pub(crate) open_converter: Option<Vec<Track>>,
    pub(crate) open_masstagger: Option<Vec<Track>>,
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
    pub(crate) toggle_preset_column: Option<(&'static str, &'static str, f32)>,
    pub(crate) reset_default_columns: bool,
    pub(crate) open_prefs_tab: Option<PrefTab>,
    pub(crate) save_filter_as_autoplaylist: Option<String>,
    pub(crate) fetch_lyrics: Option<TrackId>,
    pub(crate) search_radio: Option<(String, String)>,
    pub(crate) play_or_add_stream: Option<(String, String, bool)>,
    pub(crate) play_tracks_ids: Option<(Vec<TrackId>, bool)>,
}

impl PendingAction {
    pub(crate) fn apply(self, app: &mut RustbarApp, ctx: &egui::Context) {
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
            app.cell_cache.borrow_mut().clear();
            if let Some(tid) = app.playlist_table_id {
                egui_table::TableState::reset(ctx, tid);
            }
        }
        if self.reset_default_columns {
            app.columns = ColumnSpec::defaults();
            app.compiled_cols = compile_columns(&app.columns);
            app.cell_cache.borrow_mut().clear();
            if let Some(tid) = app.playlist_table_id {
                egui_table::TableState::reset(ctx, tid);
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
            app.selected_rows.clear();
            app.primary_row = None;
            app.rebuild_visible_rows();
        }
        if let Some((target_pl_idx, tids)) = self.send_to_playlist
            && let Some(pl) = app.playlists.get_mut(target_pl_idx)
        {
            if pl.auto_query.is_none() {
                app.undo_stack.push(crate::state::PlaylistSnapshot {
                    playlist_idx: target_pl_idx,
                    tracks: pl.tracks.clone(),
                });
                if app.undo_stack.len() > 50 {
                    app.undo_stack.remove(0);
                }
                app.redo_stack.clear();
            }
            if let Some(pl) = app.playlists.get_mut(target_pl_idx) {
                pl.tracks.extend(tids);
            }
            app.save_playlist_persist(target_pl_idx);
            if target_pl_idx == app.active_playlist_idx {
                app.rebuild_visible_rows();
                app.queue_next_track();
            }
        }
        if let Some(col_nr) = self.toggle_sort_col
            && col_nr > 0
        {
            let next_asc = match app.sort_col {
                Some((c, asc)) if c == col_nr => !asc,
                _ => true,
            };
            app.sort_col = Some((col_nr, next_asc));
            app.apply_sort(col_nr, next_asc);
            app.rebuild_shuffle_deck();
        }
        if let Some(mode) = self.library_view_mode
            && mode != app.library_view_mode
        {
            app.library_view_mode = mode;
            app.library_node_filter = None;
            app.album_filter = None;
            app.rebuild_album_tree();
            app.rebuild_visible_rows();
        }
        if let Some(filter) = self.album_filter {
            app.album_filter = filter;
            if app.album_filter.is_some() {
                app.library_node_filter = None;
            }
            app.rebuild_visible_rows();
        } else if let Some(node_filter) = self.library_node_filter {
            app.library_node_filter = node_filter;
            if app.library_node_filter.is_some() {
                app.album_filter = None;
            }
            app.rebuild_visible_rows();
        } else if self.rebuild_filter {
            app.rebuild_visible_rows();
        }
        if let Some((key, tid)) = self.select_library_node {
            app.selected_library_key = key;
            app.selected_library_track_id = tid;
            app.selected_rows.clear();
            app.primary_row = None;
            if !app.tag_draft.as_ref().is_some_and(|d| d.dirty) {
                app.tag_draft = None;
            }
        }
        if let Some((ids, start_tid)) = self.play_library_tracks {
            app.play_library_tracks(&ids, start_tid);
        }
        if let Some((row, ctrl, shift)) = self.click_row {
            app.selected_library_track_id = None;
            if shift && let Some(anchor) = app.primary_row {
                let (lo, hi) = if anchor <= row {
                    (anchor, row)
                } else {
                    (row, anchor)
                };
                if !ctrl {
                    app.selected_rows.clear();
                }
                for r in lo..=hi {
                    app.selected_rows.insert(r);
                }
            } else if ctrl {
                if !app.selected_rows.remove(&row) {
                    app.selected_rows.insert(row);
                }
                app.primary_row = Some(row);
            } else {
                app.selected_rows.clear();
                app.selected_rows.insert(row);
                app.primary_row = Some(row);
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
            match target_pl {
                Some(pl_idx)
                    if app
                        .playlists
                        .get(pl_idx)
                        .is_some_and(|p| p.auto_query.is_none()) =>
                {
                    if pl_idx == app.active_playlist_idx {
                        app.push_undo_snapshot();
                    }
                    let pl_name = app.playlists[pl_idx].name.clone();
                    app.playlists[pl_idx].tracks.extend(ids);
                    app.save_playlist_persist(pl_idx);
                    if pl_idx == app.active_playlist_idx {
                        app.rebuild_visible_rows();
                        app.queue_next_track();
                    }
                    app.log(format!("Added {count} track(s) to playlist '{pl_name}'."));
                }
                _ => {
                    let name = format!("Playlist {}", app.playlists.len() + 1);
                    let mut pl = Playlist {
                        id: PlaylistId(0),
                        name: name.clone(),
                        tracks: ids,
                        active_index: None,
                        auto_query: None,
                    };
                    if let Ok(pid) = app.db.save_playlist(&pl) {
                        pl.id = pid;
                    }
                    app.playlists.push(pl);
                    app.active_playlist_idx = app.playlists.len() - 1;
                    app.rebuild_visible_rows();
                    app.log(format!("Created playlist '{name}' with {count} track(s)."));
                }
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
        if let Some((from, to)) = self.drag_drop_reorder
            && app.manual_reorder_allowed()
        {
            app.push_undo_snapshot();
            if let Some(pl) = app.playlists.get_mut(app.active_playlist_idx)
                && reorder_manual_track(&mut pl.tracks, from, to)
            {
                app.save_playlist_persist(app.active_playlist_idx);
                app.primary_row = Some(to);
                app.selected_rows.clear();
                app.selected_rows.insert(to);
                app.dragging_row = None;
                app.rebuild_visible_rows();
                app.playback.sync_playing_row(&app.visible_track_ids);
                app.queue_next_track();
            } else {
                app.undo_stack.pop();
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
            let mut saved = 0_usize;
            let mut errors = 0_usize;
            for tid in &draft.track_ids {
                let Some(&idx) = app.track_index.get(tid) else {
                    continue;
                };
                let mut updated = app.tracks[idx].clone();
                draft.apply_to_tag_map(&mut updated.tags);
                if updated.subsong_index.is_some() {
                    if let Err(e) = app.db.upsert_single_track(&updated) {
                        errors += 1;
                        error!("Failed to save edited CUE tags to DB: {e}");
                    } else {
                        saved += 1;
                    }
                    app.cell_cache.borrow_mut().remove(&updated.id);
                    app.artwork_cache.borrow_mut().invalidate_track(&updated);
                    app.tracks[idx] = updated;
                    continue;
                }
                match write_track_tags(&updated.path, &updated.tags) {
                    Ok(()) => {
                        if let Err(e) = app.db.upsert_single_track(&updated) {
                            errors += 1;
                            error!("Failed to save edited tags to DB: {e}");
                            app.log(format!("Tags written to file, but DB save failed: {e}"));
                        } else {
                            saved += 1;
                        }
                        app.cell_cache.borrow_mut().remove(&updated.id);
                        app.artwork_cache.borrow_mut().invalidate_track(&updated);
                        app.tracks[idx] = updated;
                    }
                    Err(e) => {
                        errors += 1;
                        warn!("Failed to write tags to {}: {e}", updated.path.display());
                        app.log(format!(
                            "Failed to write tags ({}): {e}",
                            updated.path.display()
                        ));
                    }
                }
            }
            app.rebuild_album_tree();
            app.rebuild_facets();
            app.lyrics_track_id = None;
            app.tag_draft = None;
            app.log(format!(
                "Saved tags for {saved} track(s){}.",
                if errors > 0 {
                    format!(" ({errors} error(s))")
                } else {
                    String::new()
                }
            ));
        }
        if let Some(tracks) = self.open_file_ops {
            app.file_ops_dlg.tracks = tracks;
            app.file_ops_dlg.open = true;
        }
        if let Some(tracks) = self.open_converter {
            app.converter_dlg.tracks = tracks;
            app.converter_dlg.open = true;
        }
        if let Some(tracks) = self.open_masstagger {
            app.masstagger_dlg.tracks = tracks;
            app.masstagger_dlg.open = true;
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
            && idx < app.playback.queue.len()
        {
            let tid = app.playback.queue.remove(idx);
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
            app.facets.selected[col_idx] = val_opt;
            app.facets.selected[(col_idx + 1)..].fill(None);
            app.rebuild_facets();
            app.rebuild_visible_rows();
        }
        if let Some((col_idx, val)) = self.facet_play
            && col_idx < app.facets.selected.len()
        {
            app.facets.selected[col_idx] = Some(val.clone());
            app.facets.selected[(col_idx + 1)..].fill(None);
            app.rebuild_facets();
            if let Some(Some(tf)) = app.facets.compiled.get(col_idx) {
                let ids: Vec<TrackId> = app
                    .tracks
                    .iter()
                    .filter(|t| {
                        app.facets.matches_track(t, col_idx) && eval_facet_value(tf, t) == val
                    })
                    .map(|t| t.id)
                    .collect();
                if !ids.is_empty() {
                    let mut pl = Playlist {
                        id: PlaylistId(0),
                        name: format!("Facets: {val}"),
                        tracks: ids,
                        active_index: None,
                        auto_query: None,
                    };
                    if let Ok(pid) = app.db.save_playlist(&pl) {
                        pl.id = pid;
                    }
                    app.playlists.push(pl);
                    app.active_playlist_idx = app.playlists.len() - 1;
                    app.rebuild_visible_rows();
                    app.play_visible_row(0);
                }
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
            && app.lyrics_fetching != Some(tid)
            && let Some(t) = app.get_track(tid).cloned()
        {
            app.lyrics_fetching = Some(tid);
            app.active_bg_jobs += 1;
            let artist = rb_titlefmt::resolve_field("artist", &t).text;
            let title = rb_titlefmt::resolve_field("title", &t).text;
            app.log(format!("Looking up lyrics on LRCLIB for {artist} — {title}..."));
            spawn_lyrics_fetch(tid, t, app.bg_tx.clone());
        }
        if let Some((query, tag)) = self.search_radio
            && !app.radio_searching
        {
            app.radio_searching = true;
            app.radio_error = None;
            app.active_bg_jobs += 1;
            spawn_radio_search(query, tag, app.bg_tx.clone());
        }
        if let Some((url, name, play_now)) = self.play_or_add_stream {
            add_or_insert_stream_track(app, &url, Some(&name), play_now);
        }
        if let Some((mut ids, shuffle)) = self.play_tracks_ids
            && !ids.is_empty()
        {
            if shuffle {
                app.playback.shuffle_slice(&mut ids);
            }
            let first = ids[0];
            app.playback.queue.clear();
            app.playback.queue.extend_from_slice(&ids[1..]);
            app.play_track_id(first, None, true);
        }
    }
}

pub(crate) fn handle_modals_and_dialogs(
    app: &mut RustbarApp,
    ctx: &egui::Context,
    tokens: &ThemeTokens,
) {
    if let Some((edit_idx, name, query)) =
        show_autoplaylist_dialog(ctx, &mut app.autoplaylist_dlg, &app.tracks)
    {
        if let Some(idx) = edit_idx
            && let Some(pl) = app.playlists.get_mut(idx)
        {
            pl.name = name;
            pl.auto_query = Some(query);
            app.save_playlist_persist(idx);
            app.active_playlist_idx = idx;
        } else {
            let mut pl = Playlist {
                id: PlaylistId(0),
                name,
                tracks: Vec::new(),
                active_index: None,
                auto_query: Some(query),
            };
            if let Ok(pid) = app.db.save_playlist(&pl) {
                pl.id = pid;
            }
            app.playlists.push(pl);
            app.active_playlist_idx = app.playlists.len() - 1;
        }
        app.refresh_autoplaylists();
        app.rebuild_visible_rows();
    }

    if let Some((idx, new_name)) =
        show_rename_playlist_dialog(ctx, &mut app.rename_playlist_dlg)
        && let Some(pl) = app.playlists.get_mut(idx)
    {
        pl.name = new_name;
        app.save_playlist_persist(idx);
    }

    if let Some((base_dir, pattern, tracks)) = show_file_ops_dialog(ctx, &mut app.file_ops_dlg) {
        app.active_bg_jobs += 1;
        app.log(format!("Running File Operations on {} track(s)...", tracks.len()));
        spawn_file_ops(
            app.db_path.clone(),
            base_dir,
            pattern,
            tracks,
            app.bg_tx.clone(),
        );
    }

    if let Some((out_dir, fmt, tracks)) = show_converter_dialog(ctx, &mut app.converter_dlg) {
        let total = tracks.len();
        app.active_bg_jobs += 1;
        app.converter_progress = Some((0, total));
        app.log(format!("Converting {total} track(s) to {}...", fmt.label()));
        spawn_converter(out_dir, fmt, tracks, app.bg_tx.clone());
    }

    if let Some(MasstaggerAction::ApplyBatch(updates)) =
        show_masstagger_dialog(ctx, &mut app.masstagger_dlg)
    {
        let mut saved = 0;
        let mut errors = 0;
        for (mut t, guessed) in updates {
            apply_guessed_tags(&mut t.tags, &guessed);
            match write_track_tags(&t.path, &t.tags) {
                Ok(()) => {
                    if let Err(e) = app.db.upsert_single_track(&t) {
                        errors += 1;
                        warn!("Masstagger DB update failed for {}: {e}", t.path.display());
                        app.log(format!("DB error ({}): {e}", t.path.display()));
                    } else {
                        saved += 1;
                    }
                    app.cell_cache.borrow_mut().remove(&t.id);
                    if let Some(&idx) = app.track_index.get(&t.id) {
                        app.tracks[idx] = t;
                    }
                }
                Err(e) => {
                    errors += 1;
                    warn!("Masstagger tag write failed for {}: {e}", t.path.display());
                    app.log(format!("Tag write error ({}): {e}", t.path.display()));
                }
            }
        }
        app.rebuild_album_tree();
        app.tag_draft = None;
        app.log(format!(
            "Masstagger updated {saved} file(s), {errors} error(s)."
        ));
    }

    if let Some(mb_act) = show_musicbrainz_dialog(ctx, &mut app.musicbrainz_dlg) {
        match mb_act {
            MbDialogAction::Search { artist, album } => {
                app.musicbrainz_dlg.searching = true;
                app.musicbrainz_dlg.error = None;
                app.active_bg_jobs += 1;
                spawn_mb_search(artist, album, app.bg_tx.clone());
            }
            MbDialogAction::FetchDetail { mbid, fetch_cover } => {
                app.musicbrainz_dlg.fetching_detail = true;
                app.musicbrainz_dlg.error = None;
                app.active_bg_jobs += 1;
                spawn_mb_detail(mbid, fetch_cover, app.bg_tx.clone());
            }
            MbDialogAction::Apply {
                tracks,
                release,
                cover_bytes,
            } => {
                app.active_bg_jobs += 1;
                app.log(format!(
                    "Applying MusicBrainz release '{}' to {} track(s)...",
                    release.title,
                    tracks.len()
                ));
                spawn_mb_apply(
                    app.db_path.clone(),
                    tracks,
                    release,
                    cover_bytes,
                    app.bg_tx.clone(),
                );
            }
        }
    }

    show_dr_report_dialog(ctx, &mut app.dr_report_dlg);

    if app.signal_path_open {
        let mut sp_open = app.signal_path_open;
        let playing_track = app.playback.playing_track_id.and_then(|id| app.get_track(id));
        let sp = app.audio.metrics.signal_path();
        let dev_label = app
            .active_output_device
            .as_deref()
            .or(app.output_device.as_deref())
            .unwrap_or("Default Output Device");
        draw_signal_path_popover(
            ctx,
            &mut sp_open,
            playing_track,
            &sp,
            &app.dsp_order,
            dev_label,
            tokens,
        );
        app.signal_path_open = sp_open;
    }

    if let Some((url, title)) = show_open_location_dialog(ctx, &mut app.open_location_dlg) {
        add_or_insert_stream_track(app, &url, title.as_deref(), true);
    }

    if let Some(abx_act) = show_abx_window(
        ctx,
        &mut app.abx_state,
        app.audio.metrics.state(),
        app.audio.metrics.position_ms(),
    ) {
        match abx_act {
            AbxAction::PlaySlot { track, seek_ms } => {
                app.playback.abx_playback_active = true;
                let rg = app.playback.linear_gain_for(&track);
                app.audio.send(AudioCommand::QueueNext(None));
                app.audio.send(AudioCommand::PlayTrack {
                    track: *track,
                    replay_gain_linear: rg,
                });
                if seek_ms > 0 {
                    app.audio.send(AudioCommand::SeekMs(seek_ms));
                }
            }
            AbxAction::Stop => {
                app.playback.abx_playback_active = false;
                app.audio.send(AudioCommand::Stop);
            }
        }
    }

    show_command_palette(app, ctx, tokens);
}

