pub mod album_grid;
pub mod album_list;
pub mod playlist;
pub mod properties;
pub mod visuals;

use crate::RustbarApp;
use crate::extra_panes::{
    show_facets_pane, show_insights_pane, show_lyrics_pane, show_queue_pane,
    show_radio_browser_pane, show_vumeter_pane,
};
use crate::jobs::BgJobMsg;
use crate::modals::PrefTab;
use crate::state::{
    ColumnSpec, LibraryViewMode, PlaylistSortField, TagEditDraft, compile_columns,
    eval_facet_value, reorder_manual_track,
};
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::WidgetText;
use egui_tiles::{Behavior, Tile, TileId, Tiles, Tree, UiResponse};
use rb_audio::{scan_album_replay_gain, scan_replay_gain};
use rb_core::{Playlist, PlaylistId, Track, TrackId};
use rb_library::ops::{embed_album_art, write_track_tags};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tracing::{error, warn};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaneKind {
    AlbumList,
    AlbumGrid,
    PlaylistView,
    TrackProperties,
    Artwork,
    Spectrum,
    Console,
    Queue,
    Facets,
    Lyrics,
    VuMeter,
    RadioBrowser,
    Insights,
}

#[derive(Clone, Copy)]
pub(crate) enum AlbumContextAction {
    Play,
    SendToCurrent,
    AddToCurrent,
    SendToNew,
}

#[derive(Clone)]
pub(crate) struct DragTracksPayload {
    pub(crate) source_playlist_idx: Option<usize>,
    pub(crate) track_ids: Vec<TrackId>,
    pub(crate) label: String,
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
        AlbumContextAction::SendToNew | AlbumContextAction::Play => {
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
            if matches!(kind, AlbumContextAction::Play) {
                app.play_visible_row(0);
            }
        }
        AlbumContextAction::SendToCurrent | AlbumContextAction::AddToCurrent => {
            if let Some(pl) = app.playlists.get_mut(app.active_playlist_idx)
                && pl.auto_query.is_none()
                && app.active_playlist_idx > 0
            {
                if matches!(kind, AlbumContextAction::SendToCurrent) {
                    pl.tracks = ids;
                } else {
                    pl.tracks.extend(ids);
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

#[derive(Default)]
pub(crate) struct PendingAction {
    pub(crate) play_row: Option<usize>,
    pub(crate) click_row: Option<(usize, bool, bool)>,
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
            && idx > 0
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
            && idx > 0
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
        if let Some((row, ctrl, shift)) = self.click_row {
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
            if app.playback_follows_cursor {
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
                    if pl_idx > 0
                        && app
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
                    let name = format!("Playlist {}", app.playlists.len());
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
                app.playing_row_idx = app
                    .playing_track_id
                    .and_then(|tid| app.visible_track_ids.iter().position(|&id| id == tid));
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
            let tx = app.bg_tx.clone();
            app.active_bg_jobs += 1;
            app.log(format!(
                "Scanning Album ReplayGain for {} track(s)...",
                album_tracks.len()
            ));
            std::thread::spawn(move || match scan_album_replay_gain(&album_tracks) {
                Ok(updates) => {
                    for u in &updates {
                        if let Some(orig) = album_tracks.iter().find(|t| t.id == u.track_id)
                            && orig.subsong_index.is_none()
                        {
                            let mut tags = orig.tags.clone();
                            tags.set_single(
                                "REPLAYGAIN_TRACK_GAIN",
                                format!("{:+.2} dB", u.track_gain_db),
                            );
                            tags.set_single(
                                "REPLAYGAIN_TRACK_PEAK",
                                format!("{:.6}", u.track_peak),
                            );
                            if let Some(ag) = u.album_gain_db {
                                tags.set_single("REPLAYGAIN_ALBUM_GAIN", format!("{ag:+.2} dB"));
                            }
                            if let Some(ap) = u.album_peak {
                                tags.set_single("REPLAYGAIN_ALBUM_PEAK", format!("{ap:.6}"));
                            }
                            if let Err(e) = write_track_tags(&orig.path, &tags) {
                                warn!(
                                    "Failed to write ReplayGain tags to {}: {e}",
                                    orig.path.display()
                                );
                                let _ = tx.send(BgJobMsg::Warning(format!(
                                    "ReplayGain tag write failed for {}: {e}",
                                    orig.path.display()
                                )));
                            }
                        }
                    }
                    let _ = tx.send(BgJobMsg::AlbumReplayGainDone { updates });
                }
                Err(e) => {
                    let _ = tx.send(BgJobMsg::Error(e.to_string()));
                }
            });
        }
        for mut track in self.scan_rg_tracks {
            let tx = app.bg_tx.clone();
            app.active_bg_jobs += 1;
            app.log(format!("Scanning ReplayGain for {}...", track.path.display()));
            std::thread::spawn(move || match scan_replay_gain(&track.path) {
                Ok((gain_db, peak)) => {
                    track.replay_gain.track_gain_db = Some(gain_db);
                    track.replay_gain.track_peak = Some(peak);
                    track
                        .tags
                        .set_single("REPLAYGAIN_TRACK_GAIN", format!("{gain_db:+.2} dB"));
                    track
                        .tags
                        .set_single("REPLAYGAIN_TRACK_PEAK", format!("{peak:.6}"));
                    if track.subsong_index.is_none()
                        && let Err(e) = write_track_tags(&track.path, &track.tags)
                    {
                        warn!(
                            "Failed to write ReplayGain tag to {}: {e}",
                            track.path.display()
                        );
                        let _ = tx.send(BgJobMsg::Warning(format!(
                            "ReplayGain tag write failed for {}: {e}",
                            track.path.display()
                        )));
                    }
                    let _ = tx.send(BgJobMsg::ReplayGainDone { track });
                }
                Err(e) => {
                    let _ = tx.send(BgJobMsg::Error(e.to_string()));
                }
            });
        }
        if let Some((dr_title, dr_tracks)) = self.analyze_dr_tracks {
            let tx = app.bg_tx.clone();
            app.active_bg_jobs += 1;
            app.log(format!(
                "Analyzing Dynamic Range for {} track(s)...",
                dr_tracks.len()
            ));
            std::thread::spawn(move || match rb_audio::analyze_album_dr(&dr_tracks) {
                Ok(summary) => {
                    let _ = tx.send(BgJobMsg::DrAnalysisDone {
                        title: dr_title,
                        summary,
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgJobMsg::Error(format!("DR analysis failed: {e}")));
                }
            });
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
                        app.log(format!("Failed to write tags ({}): {e}", updated.path.display()));
                    }
                }
            }
            app.rebuild_album_tree();
            app.rebuild_facets();
            app.lyrics_track_id = None;
            app.tag_draft = None;
            app.log(format!(
                "Saved tags for {saved} track(s){}.",
                if errors > 0 { format!(" ({errors} error(s))") } else { String::new() }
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
            let tx = app.bg_tx.clone();
            app.active_bg_jobs += 1;
            app.log(format!("Embedding cover art into {} file(s)...", tracks.len()));
            std::thread::spawn(move || {
                let mut embedded_ids = Vec::new();
                let mut errors = Vec::new();
                for t in &tracks {
                    if t.subsong_index.is_some() || t.is_stream() {
                        continue;
                    }
                    match embed_album_art(&t.path, &img_bytes) {
                        Ok(()) => embedded_ids.push(t.id),
                        Err(e) => errors.push(format!("{}: {e}", t.path.display())),
                    }
                }
                let _ = tx.send(BgJobMsg::CoverEmbedded {
                    track_ids: embedded_ids,
                    errors,
                });
            });
        }
        if self.queue_flush {
            app.flush_queue();
        }
        if !self.queue_remove_ids.is_empty() {
            app.remove_tracks_from_queue(&self.queue_remove_ids);
        }
        if let Some(idx) = self.queue_remove_idx
            && idx < app.playback_queue.len()
        {
            app.playback_queue.remove(idx);
            app.queue_next_track();
        }
        if let Some((idx, delta)) = self.queue_move {
            let target = idx as isize + delta;
            if target >= 0 && (target as usize) < app.playback_queue.len() && idx < app.playback_queue.len() {
                app.playback_queue.swap(idx, target as usize);
                app.queue_next_track();
            }
        }
        if let Some((tids, front)) = self.queue_add {
            app.enqueue_tracks(&tids, front);
        }
        if let Some(idx) = self.queue_play_idx
            && idx < app.playback_queue.len()
        {
            let tid = app.playback_queue.remove(idx);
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
            if app.playback_follows_cursor {
                app.queue_next_track();
            }
        }
        if let Some(ms) = self.seek_ms {
            app.audio.send(rb_audio::AudioCommand::SeekMs(ms));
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
            let tx = app.bg_tx.clone();
            let artist = rb_titlefmt::resolve_field("artist", &t).text;
            let title = rb_titlefmt::resolve_field("title", &t).text;
            let album = rb_titlefmt::resolve_field("album", &t).text;
            let dur_secs = t.effective_duration_ms() / 1000;
            app.log(format!("Looking up lyrics on LRCLIB for {artist} — {title}..."));
            std::thread::spawn(move || {
                let result = crate::lyrics_fetch::fetch_lyrics_lrclib(&artist, &title, &album, dur_secs);
                let _ = tx.send(BgJobMsg::LyricsFetched {
                    track_id: tid,
                    result,
                });
            });
        }
        if let Some((query, tag)) = self.search_radio
            && !app.radio_searching
        {
            app.radio_searching = true;
            app.radio_error = None;
            app.active_bg_jobs += 1;
            let tx = app.bg_tx.clone();
            std::thread::spawn(move || {
                let res = crate::radio::search_radio_stations(&query, &tag);
                let _ = tx.send(BgJobMsg::RadioSearchDone(res));
            });
        }
        if let Some((url, name, play_now)) = self.play_or_add_stream
            && let Some(tid) =
                app.upsert_imported_track(std::path::Path::new(&url), Some(&name))
        {
            if let Some(pl) = app.playlists.get_mut(app.active_playlist_idx)
                && pl.auto_query.is_none()
            {
                if !pl.tracks.contains(&tid) {
                    pl.tracks.push(tid);
                    app.save_playlist_persist(app.active_playlist_idx);
                }
            } else if let Some(all_pl) = app.playlists.get_mut(0)
                && !all_pl.tracks.contains(&tid)
            {
                all_pl.tracks.push(tid);
                app.save_playlist_persist(0);
            }
            app.rebuild_visible_rows();
            if play_now {
                app.play_track_id(tid, None, true);
            } else {
                app.log(format!("Added radio station '{name}' to playlist."));
            }
        }
        if let Some((mut ids, shuffle)) = self.play_tracks_ids
            && !ids.is_empty()
        {
            if shuffle && ids.len() > 1 {
                for i in (1..ids.len()).rev() {
                    app.random_seed = crate::state::mix_seed(app.random_seed ^ (i as u64));
                    let j = (app.random_seed as usize) % (i + 1);
                    ids.swap(i, j);
                }
            }
            let first = ids[0];
            app.playback_queue.clear();
            app.playback_queue.extend_from_slice(&ids[1..]);
            app.play_track_id(first, None, true);
        }
    }
}

pub(crate) struct RustbarTileBehavior<'a> {
    pub(crate) app: &'a mut RustbarApp,
    pub(crate) action: &'a mut PendingAction,
    pub(crate) tokens: ThemeTokens,
}

impl<'a> Behavior<PaneKind> for RustbarTileBehavior<'a> {
    fn tab_title_for_pane(&mut self, pane: &PaneKind) -> WidgetText {
        match pane {
            PaneKind::AlbumList => "Album List".into(),
            PaneKind::AlbumGrid => "Album Grid".into(),
            PaneKind::PlaylistView => "Playlist".into(),
            PaneKind::TrackProperties => "Properties".into(),
            PaneKind::Artwork => "Artwork".into(),
            PaneKind::Spectrum => "Spectrum".into(),
            PaneKind::Console => "Console".into(),
            PaneKind::Queue => "Playback Queue".into(),
            PaneKind::Facets => "Facets".into(),
            PaneKind::Lyrics => "Lyrics".into(),
            PaneKind::VuMeter => "Meters & Scope".into(),
            PaneKind::RadioBrowser => "Radio Browser".into(),
            PaneKind::Insights => "Listening Insights".into(),
        }
    }

    fn simplification_options(&self) -> egui_tiles::SimplificationOptions {
        egui_tiles::SimplificationOptions {
            all_panes_must_have_tabs: self.app.layout_editing_mode,
            ..Default::default()
        }
    }

    fn pane_ui(&mut self, ui: &mut egui::Ui, _tile_id: TileId, pane: &mut PaneKind) -> UiResponse {
        egui::Frame::NONE
            .inner_margin(egui::Margin::same(6))
            .show(ui, |ui| match pane {
                PaneKind::AlbumList => album_list::show_album_list(self.app, self.action, ui),
                PaneKind::AlbumGrid => {
                    album_grid::show_album_grid(self.app, self.action, self.tokens, ui)
                }
                PaneKind::PlaylistView => {
                    playlist::show_playlist_view(self.app, self.action, self.tokens, ui)
                }
                PaneKind::TrackProperties => {
                    properties::show_properties(self.app, self.action, ui)
                }
                PaneKind::Artwork => visuals::show_artwork(self.app, ui),
                PaneKind::Spectrum => visuals::show_spectrum(self.app, self.tokens, ui),
                PaneKind::Console => visuals::show_console(self.app, ui),
                PaneKind::Queue => show_queue_pane(self.app, self.action, self.tokens, ui),
                PaneKind::Facets => show_facets_pane(self.app, self.action, ui),
                PaneKind::Lyrics => show_lyrics_pane(self.app, self.action, self.tokens, ui),
                PaneKind::VuMeter => show_vumeter_pane(self.app, self.tokens, ui),
                PaneKind::RadioBrowser => {
                    show_radio_browser_pane(self.app, self.action, self.tokens, ui)
                }
                PaneKind::Insights => show_insights_pane(self.app, self.action, self.tokens, ui),
            });
        UiResponse::None
    }
}

pub(crate) fn has_live_visualizer(tree: &Tree<PaneKind>) -> bool {
    tree.active_tiles().into_iter().any(|tid| {
        matches!(
            tree.tiles.get(tid),
            Some(Tile::Pane(PaneKind::Spectrum | PaneKind::VuMeter))
        )
    })
}

pub(crate) fn default_layout_tree() -> Tree<PaneKind> {
    let mut tiles = Tiles::default();
    let album_list = tiles.insert_pane(PaneKind::AlbumList);
    let artwork = tiles.insert_pane(PaneKind::Artwork);
    let properties = tiles.insert_pane(PaneKind::TrackProperties);
    let left_bottom = tiles.insert_tab_tile(vec![artwork, properties]);
    let left_col = tiles.insert_vertical_tile(vec![album_list, left_bottom]);

    let playlist = tiles.insert_pane(PaneKind::PlaylistView);
    let spectrum = tiles.insert_pane(PaneKind::Spectrum);
    let console = tiles.insert_pane(PaneKind::Console);
    let right_bottom = tiles.insert_tab_tile(vec![spectrum, console]);
    let right_col = tiles.insert_vertical_tile(vec![playlist, right_bottom]);

    let root = tiles.insert_horizontal_tile(vec![left_col, right_col]);
    Tree::new(egui::Id::unique("rustbar_layout"), root, tiles)
}

pub(crate) fn preset_facets_lyrics_tree() -> Tree<PaneKind> {
    let mut tiles = Tiles::default();
    let facets = tiles.insert_pane(PaneKind::Facets);
    let playlist = tiles.insert_pane(PaneKind::PlaylistView);
    let left = tiles.insert_vertical_tile(vec![facets, playlist]);

    let artwork = tiles.insert_pane(PaneKind::Artwork);
    let lyrics = tiles.insert_pane(PaneKind::Lyrics);
    let queue = tiles.insert_pane(PaneKind::Queue);
    let vu = tiles.insert_pane(PaneKind::VuMeter);
    let right = tiles.insert_tab_tile(vec![lyrics, artwork, queue, vu]);

    let root = tiles.insert_horizontal_tile(vec![left, right]);
    Tree::new(egui::Id::unique("rustbar_layout"), root, tiles)
}

pub(crate) fn preset_compact_tree() -> Tree<PaneKind> {
    let mut tiles = Tiles::default();
    let playlist = tiles.insert_pane(PaneKind::PlaylistView);
    let spectrum = tiles.insert_pane(PaneKind::Spectrum);
    let vu = tiles.insert_pane(PaneKind::VuMeter);
    let queue = tiles.insert_pane(PaneKind::Queue);
    let bottom = tiles.insert_tab_tile(vec![spectrum, vu, queue]);
    let root = tiles.insert_vertical_tile(vec![playlist, bottom]);
    Tree::new(egui::Id::unique("rustbar_layout"), root, tiles)
}

pub(crate) fn preset_cover_grid_tree() -> Tree<PaneKind> {
    let mut tiles = Tiles::default();
    let grid = tiles.insert_pane(PaneKind::AlbumGrid);
    let playlist = tiles.insert_pane(PaneKind::PlaylistView);
    let left = tiles.insert_vertical_tile(vec![grid, playlist]);

    let artwork = tiles.insert_pane(PaneKind::Artwork);
    let lyrics = tiles.insert_pane(PaneKind::Lyrics);
    let queue = tiles.insert_pane(PaneKind::Queue);
    let spectrum = tiles.insert_pane(PaneKind::Spectrum);
    let right = tiles.insert_tab_tile(vec![artwork, lyrics, queue, spectrum]);

    let root = tiles.insert_horizontal_tile(vec![left, right]);
    Tree::new(egui::Id::unique("rustbar_layout"), root, tiles)
}

