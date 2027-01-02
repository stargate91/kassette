use crate::SondeApp;
use crate::playlist_view::PlaylistSortField;
use rb_core::{Playlist, PlaylistId, Track, TrackId};
use tracing::{error, warn};

impl SondeApp {
    pub(crate) fn toggle_album_group(&mut self, key: &str) {
        self.playlist
            .toggle_album_group(key, &self.catalog, self.appearance.theme.row_height);
    }

    pub(crate) fn rebuild_display_rows(&mut self) {
        self.playlist
            .rebuild_display_rows(&self.catalog, self.appearance.theme.row_height);
    }

    pub(crate) fn save_playlist_persist(&mut self, pl_idx: usize) -> bool {
        let Some(pl_snapshot) = self.playlist.playlists.get(pl_idx).cloned() else {
            return false;
        };
        if pl_snapshot.id.0 > 0
            && self
                .db
                .enqueue(crate::jobs::DbWriteMsg::SavePlaylist(pl_snapshot.clone()))
        {
            return true;
        }
        if pl_snapshot.id.0 > 0 && self.db.writer.is_some() {
            warn!(
                "DB writer channel closed while queueing save for playlist '{}'; writing synchronously",
                pl_snapshot.name
            );
            self.console_log
                .push("Warning: failed to queue playlist save; writing synchronously.".to_string());
        }
        let pl_for_db = pl_snapshot.clone();
        match self.write_db_sync(move |db| db.save_playlist(&pl_for_db)) {
            Ok(pid) => {
                if let Some(pl) = self.playlist.playlists.get_mut(pl_idx) {
                    pl.id = pid;
                }
                true
            }
            Err(e) => {
                error!("Failed to save playlist '{}': {e}", pl_snapshot.name);
                self.console_log
                    .push(format!("Failed to save playlist '{}': {e}", pl_snapshot.name));
                false
            }
        }
    }

    pub(crate) fn has_library_browse_filter(&self) -> bool {
        self.playlist.has_browse_filter() || self.facets.has_active_filter()
    }

    pub(crate) fn clear_library_browse_filters(&mut self) {
        self.playlist.clear_browse_filters();
        self.browser.clear_grid_selection();
        if self.facets.has_active_filter() {
            self.facets.selected.fill(None);
            self.facets.matching_ids = None;
            self.trigger_facets_rebuild();
        }
    }

    pub(crate) fn manual_reorder_allowed(&self) -> bool {
        self.playlist.manual_reorder_allowed(&self.facets)
    }

    pub(crate) fn can_remove_from_active_playlist(&self) -> bool {
        self.playlist.can_remove_from_active(&self.facets)
    }

    pub(crate) fn create_manual_playlist(&mut self) {
        let name = self.playlist.next_default_playlist_name();
        self.create_playlist_with_tracks(name, Vec::new());
    }

    pub(crate) fn create_playlist_with_tracks(&mut self, name: String, tracks: Vec<TrackId>) {
        self.clear_library_browse_filters();
        let mut pl = Playlist {
            id: PlaylistId(0),
            name,
            tracks,
            active_index: None,
            auto_query: None,
        };
        let pl_clone = pl.clone();
        match self.write_db_sync(move |db| db.save_playlist(&pl_clone)) {
            Ok(pid) => pl.id = pid,
            Err(e) => {
                error!("Failed to persist new playlist '{}': {e}", pl.name);
                self.console_log
                    .push(format!("Failed to save playlist '{}': {e}", pl.name));
                return;
            }
        }
        self.playlist.playlists.push(pl);
        self.playlist.active_idx = self.playlist.playlists.len() - 1;
        self.clear_playlist_selection();
        self.rebuild_visible_rows();
    }

    pub(crate) fn clear_playlist_selection(&mut self) {
        self.playlist.clear_selection();
    }

    pub(crate) fn select_single_row(&mut self, row: usize) {
        self.playlist.select_single_row(row);
    }

    pub(crate) fn extend_selection_to_row(&mut self, target: usize, clear_existing: bool) {
        self.playlist.extend_selection_to_row(target, clear_existing);
    }

    /// Maps a visual track insertion boundary (`0..=visible_track_ids.len()`) to the target
    /// index inside `pl.tracks` (materialized if sorted) for an active manual playlist.
    pub(crate) fn resolve_playlist_insert_idx(
        &self,
        pl_idx: usize,
        vis_insert_idx: usize,
    ) -> Option<usize> {
        if pl_idx != self.playlist.active_idx || !self.playlist.active_is_manual() {
            return None;
        }
        let pl = self.playlist.playlists.get(pl_idx)?;
        if self.playlist.search_query.trim().is_empty()
            && !self.has_library_browse_filter()
            && !self.facets.has_active_filter()
        {
            return Some(vis_insert_idx.min(pl.tracks.len()));
        }
        let slots = self.playlist.visible_slot_indices(pl_idx);
        if slots.is_empty() {
            return None;
        }
        if let Some(&pos) = slots.get(vis_insert_idx) {
            Some(pos)
        } else {
            slots.last().map(|&last| last + 1)
        }
    }

    pub(crate) fn add_tracks_to_playlist_idx(
        &mut self,
        target_pl_idx: usize,
        ids: Vec<TrackId>,
        replace: bool,
    ) -> bool {
        self.insert_tracks_to_playlist_idx_at(target_pl_idx, ids, None, replace)
    }

    pub(crate) fn insert_tracks_to_playlist_idx_at(
        &mut self,
        target_pl_idx: usize,
        ids: Vec<TrackId>,
        insert_at: Option<usize>,
        replace: bool,
    ) -> bool {
        if ids.is_empty()
            || !self
                .playlist
                .playlists
                .get(target_pl_idx)
                .is_some_and(|pl| pl.auto_query.is_none())
        {
            return false;
        }
        self.push_undo_snapshot_for(target_pl_idx);
        let count = ids.len();
        let pl_name = self.playlist.playlists[target_pl_idx].name.clone();
        if replace {
            if target_pl_idx == self.playlist.active_idx {
                self.playlist.sort_col = None;
            }
            self.playlist.playlists[target_pl_idx].tracks = ids;
        } else if let Some(idx) = insert_at {
            self.playlist.materialize_sort_if_active(target_pl_idx);
            let tracks = &mut self.playlist.playlists[target_pl_idx].tracks;
            let pos = idx.min(tracks.len());
            tracks.splice(pos..pos, ids);
        } else {
            self.playlist.playlists[target_pl_idx].tracks.extend(ids);
        }
        self.save_playlist_persist(target_pl_idx);
        if target_pl_idx == self.playlist.active_idx {
            self.clear_library_browse_filters();
            self.clear_playlist_selection();
            self.rebuild_visible_rows();
            self.queue_next_track();
        }
        self.log(if replace {
            format!("Sent {count} track(s) to playlist '{pl_name}'.")
        } else {
            format!("Added {count} track(s) to playlist '{pl_name}'.")
        });
        true
    }

    pub(crate) fn refresh_autoplaylists(&mut self) {
        self.playlist.refresh_autoplaylists(&self.catalog);
    }

    pub(crate) fn refresh_active_autoplaylist_if_stale(&mut self) {
        if self.playlist.has_stale_active_autoplaylist() {
            self.rebuild_visible_rows();
        }
    }

    pub(crate) fn ensure_autoplaylist_fresh(&mut self, pl_idx: usize) {
        self.playlist.ensure_autoplaylist_fresh(pl_idx, &self.catalog);
    }

    pub(crate) fn rebuild_visible_rows(&mut self) {
        self.playlist
            .ensure_autoplaylist_fresh(self.playlist.active_idx, &self.catalog);
        if self.views.facets_dirty && self.facets.has_active_filter() {
            self.ensure_facets();
        }
        self.playlist.rebuild_visible_rows(
            &self.catalog,
            &self.facets,
            &self.columns,
            &self.compiled_cols,
            self.appearance.theme.row_height,
        );
        self.sync_playing_row_idx();
        self.rebuild_shuffle_deck();
    }

    pub(crate) fn apply_sort(&mut self, col_nr: usize, asc: bool) {
        let sel_snap = self.playlist.capture_selection_snapshot();
        self.playlist.apply_sort(
            col_nr,
            asc,
            &self.catalog,
            &self.columns,
            &self.compiled_cols,
            self.appearance.theme.row_height,
        );
        if let Some(snap) = sel_snap {
            self.playlist.restore_selection_and_scroll(snap);
        }
        self.sync_playing_row_idx();
    }

    pub(crate) fn duplicate_playlist(&mut self, idx: usize) {
        self.ensure_autoplaylist_fresh(idx);
        let Some(src) = self.playlist.playlists.get(idx) else {
            return;
        };
        let tracks =
            if idx == self.playlist.active_idx && !self.playlist.visible_track_ids.is_empty() {
                self.playlist.visible_track_ids.clone()
            } else {
                src.tracks.clone()
            };
        let name = format!("{} (Copy)", src.name);
        self.create_playlist_with_tracks(name, tracks);
    }

    pub(crate) fn spawn_export_playlist_dialog(&mut self, idx: usize) {
        self.ensure_autoplaylist_fresh(idx);
        let Some(pl) = self.playlist.playlists.get(idx) else {
            return;
        };
        let raw_name = pl.name.clone();
        let ids: Vec<TrackId> =
            if idx == self.playlist.active_idx && !self.playlist.visible_track_ids.is_empty() {
                self.playlist.visible_track_ids.clone()
            } else {
                pl.tracks.clone()
            };
        let tracks: Vec<Track> = ids
            .iter()
            .filter_map(|tid| self.get_track(*tid).cloned())
            .collect();
        crate::file_dialogs::spawn_export_playlist(raw_name, tracks, self.bg_tx.clone());
    }

    pub(crate) fn spawn_export_active_playlist_dialog(&self) {
        let raw_name = self
            .playlist
            .active_playlist()
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "playlist".into());
        let visible: Vec<Track> = self
            .playlist
            .visible_track_ids
            .iter()
            .filter_map(|tid| self.get_track(*tid).cloned())
            .collect();
        crate::file_dialogs::spawn_export_playlist(raw_name, visible, self.bg_tx.clone());
    }

    pub(crate) fn reorder_playlist_tab(&mut self, from: usize, to: usize) {
        self.playlist.reorder_tab(from, to);
        let ordered_ids: Vec<PlaylistId> = self.playlist.playlists.iter().map(|p| p.id).collect();
        if !self
            .db
            .enqueue(crate::jobs::DbWriteMsg::ReorderPlaylists(ordered_ids.clone()))
        {
            warn!("DB writer unavailable for playlist tab reorder; falling back to sync write");
            if let Err(e) = self.write_db_sync(move |db| db.reorder_playlists(&ordered_ids)) {
                error!("Failed persisting playlist tab order synchronously: {e}");
                self.log(format!("DB error saving playlist tab order: {e}"));
            }
        }
    }

    pub(crate) fn sort_manual_playlist(&mut self, idx: usize, field: PlaylistSortField) {
        let sel_snap = (idx == self.playlist.active_idx)
            .then(|| self.playlist.capture_selection_snapshot())
            .flatten();
        if self.playlist.sort_manual_playlist(
            idx,
            field,
            &mut self.playback.random_seed,
            &self.catalog,
        ) {
            self.save_playlist_persist(idx);
            if idx == self.playlist.active_idx {
                self.rebuild_visible_rows();
                if let Some(snap) = sel_snap {
                    self.playlist.restore_selection_and_scroll(snap);
                }
                self.queue_next_track();
            }
        }
    }

    pub(crate) fn sort_selection_in_playlist(&mut self, field: PlaylistSortField) {
        let Some(pl_idx) = self.playlist.sort_selected_in_active_playlist(
            field,
            &self.facets,
            &mut self.playback.random_seed,
            &self.catalog,
        ) else {
            return;
        };
        self.save_playlist_persist(pl_idx);
        self.rebuild_visible_rows();
        self.queue_next_track();
    }

    pub(crate) fn push_undo_snapshot_for(&mut self, pl_idx: usize) {
        self.playlist.push_undo_snapshot_for(pl_idx);
    }

    pub(crate) fn undo_playlist_edit(&mut self) {
        let Some(pl_idx) = self.playlist.undo() else {
            return;
        };
        self.save_playlist_persist(pl_idx);
        self.rebuild_visible_rows();
        self.queue_next_track();
        self.log("Undid playlist edit.");
    }

    pub(crate) fn redo_playlist_edit(&mut self) {
        let Some(pl_idx) = self.playlist.redo() else {
            return;
        };
        self.save_playlist_persist(pl_idx);
        self.rebuild_visible_rows();
        self.queue_next_track();
        self.log("Redid playlist edit.");
    }

    pub(crate) fn remove_selected_from_playlist(&mut self) {
        let Some(pl_idx) = self.playlist.remove_selected(&self.facets) else {
            return;
        };
        self.save_playlist_persist(pl_idx);
        self.rebuild_visible_rows();
        self.queue_next_track();
    }

    pub(crate) fn crop_selected_from_playlist(&mut self) {
        let Some(pl_idx) = self.playlist.crop_selected(&self.facets) else {
            return;
        };
        self.save_playlist_persist(pl_idx);
        self.rebuild_visible_rows();
        self.queue_next_track();
    }

    pub(crate) fn clear_active_playlist(&mut self) {
        let Some(pl_idx) = self.playlist.clear_active(&self.facets) else {
            return;
        };
        self.save_playlist_persist(pl_idx);
        self.rebuild_visible_rows();
        self.queue_next_track();
        self.log("Cleared active playlist.");
    }

    pub(crate) fn remove_duplicates_from_playlist(&mut self) {
        let Some((pl_idx, removed)) = self
            .playlist
            .remove_duplicates(&self.facets, &self.catalog)
        else {
            self.log("No duplicate tracks in active playlist.");
            return;
        };
        self.save_playlist_persist(pl_idx);
        self.rebuild_visible_rows();
        self.queue_next_track();
        self.log(format!("Removed {removed} duplicate item(s) from playlist."));
    }

    pub(crate) fn remove_dead_items_from_playlist(&mut self) {
        let Some((pl_idx, removed)) = self
            .playlist
            .remove_dead_items(&self.facets, &self.catalog)
        else {
            self.log("No dead items in active playlist.");
            return;
        };
        self.save_playlist_persist(pl_idx);
        self.rebuild_visible_rows();
        self.queue_next_track();
        self.log(format!("Removed {removed} dead item(s) from playlist."));
    }

    fn format_tracks_for_os_clipboard(&self, ids: &[TrackId]) -> String {
        ids.iter()
            .filter_map(|id| self.catalog.get(*id))
            .map(|t| t.path.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub(crate) fn select_all_in_active_pane(&mut self) {
        match self.active_pane {
            crate::library_views::ActivePane::Library => {
                crate::actions::select_all_in_library(self);
            }
            crate::library_views::ActivePane::Playlist => {
                self.playlist.selection_anchor = None;
                self.playlist
                    .selected_rows
                    .replace((0..self.playlist.visible_track_ids.len()).collect());
                if !self.playlist.visible_track_ids.is_empty() {
                    self.playlist.primary_row = Some(0);
                }
            }
        }
    }

    pub(crate) fn copy_selected_tracks(&mut self, rows_override: Option<Vec<usize>>) -> usize {
        let ids: Vec<TrackId> = match rows_override {
            Some(rows) => rows
                .into_iter()
                .filter_map(|r| self.playlist.visible_track_ids.get(r).copied())
                .filter(|tid| self.catalog.contains(*tid))
                .collect(),
            None => self.selected_track_ids(),
        };
        if ids.is_empty() {
            return 0;
        }
        let count = ids.len();
        self.playlist.pending_os_clipboard_text = Some(self.format_tracks_for_os_clipboard(&ids));
        self.playlist.clipboard_tracks = ids;
        self.log(format!("Copied {count} track(s)."));
        count
    }

    pub(crate) fn cut_selected_tracks(&mut self, rows_override: Option<Vec<usize>>) -> usize {
        if rows_override.is_none()
            && self.active_pane == crate::library_views::ActivePane::Library
        {
            self.log("Cannot cut directly from the Library browser; select playlist tracks to cut.");
            return 0;
        }
        if !self.can_remove_from_active_playlist() {
            self.log("Cannot cut tracks from an autoplaylist or filtered library view.");
            return 0;
        }
        let rows: Vec<usize> = rows_override
            .unwrap_or_else(|| self.playlist.selected_rows.iter().copied().collect());
        let ids: Vec<TrackId> = rows
            .iter()
            .filter_map(|&r| self.playlist.visible_track_ids.get(r).copied())
            .filter(|tid| self.catalog.contains(*tid))
            .collect();
        if ids.is_empty() {
            return 0;
        }
        let count = ids.len();
        let Some(pl_idx) = self.playlist.remove_rows(&rows, &self.facets) else {
            return 0;
        };
        self.playlist.pending_os_clipboard_text = Some(self.format_tracks_for_os_clipboard(&ids));
        self.playlist.clipboard_tracks = ids;
        self.save_playlist_persist(pl_idx);
        self.rebuild_visible_rows();
        self.queue_next_track();
        self.log(format!("Cut {count} track(s)."));
        count
    }

    pub(crate) fn paste_clipboard_tracks(&mut self, insert_after_row: Option<usize>) -> usize {
        let ids: Vec<TrackId> = self
            .playlist
            .clipboard_tracks
            .iter()
            .copied()
            .filter(|tid| self.catalog.contains(*tid))
            .collect();
        if ids.is_empty() {
            return 0;
        }
        let active_idx = self.playlist.active_idx;
        if !self.playlist.active_is_manual() {
            self.log("Cannot paste tracks into an autoplaylist.");
            return 0;
        }
        let prev_len = self
            .playlist
            .playlists
            .get(active_idx)
            .map_or(0, |pl| pl.tracks.len());
        let insert_at = if self.playlist.visible_track_ids.is_empty() {
            None
        } else if let Some(vis_row) = insert_after_row.or(self.playlist.primary_row) {
            let boundary = (vis_row + 1).min(self.playlist.visible_track_ids.len());
            self.resolve_playlist_insert_idx(active_idx, boundary)
        } else {
            None
        };
        let count = ids.len();
        if !self.insert_tracks_to_playlist_idx_at(active_idx, ids, insert_at, false) {
            return 0;
        }
        let start_row = insert_at.unwrap_or(prev_len);
        let new_len = self.playlist.visible_track_ids.len();
        let end_row = (start_row + count).min(new_len);
        if self.playlist.search_query.trim().is_empty() && start_row < end_row {
            self.playlist
                .selected_rows
                .replace((start_row..end_row).collect());
            self.playlist.selection_anchor = Some(start_row);
            self.playlist.primary_row = Some(end_row - 1);
            self.playlist.scroll_to_row = Some((start_row, None));
        }
        count
    }

    pub(crate) fn move_selected_rows(&mut self, delta: isize) {
        let Some(pl_idx) = self.playlist.move_selected_rows(delta, &self.facets) else {
            return;
        };
        self.save_playlist_persist(pl_idx);
        self.rebuild_visible_rows();
        self.queue_next_track();
    }

    pub(crate) fn selected_total_duration_ms(&self) -> u64 {
        self.playlist.selected_total_duration_ms(&self.catalog)
    }

    pub(crate) fn selected_library_track_ids(&self) -> Vec<TrackId> {
        use crate::album_cards::GridEntityMode;
        use crate::library_views::LibraryBrowserPaneMode;
        use crate::panes::library::collect_selected_grid_tracks;

        match self.browser.pane_mode {
            LibraryBrowserPaneMode::Grid => match self.browser.grid_mode {
                GridEntityMode::Albums if !self.browser.selected_albums.is_empty() => {
                    let cards = &self.views.album_cards.data;
                    collect_selected_grid_tracks(
                        &self.browser.album_grid_cache.indices,
                        |ci| {
                            let c = &cards[ci];
                            self.browser
                                .selected_albums
                                .contains(&(c.artist_lower.clone(), c.album_lower.clone()))
                        },
                        |ci| &cards[ci].track_ids,
                    )
                }
                GridEntityMode::Artists if !self.browser.selected_artists.is_empty() => {
                    let cards = &self.views.track_artist_cards;
                    collect_selected_grid_tracks(
                        &self.browser.artist_grid_cache.indices,
                        |ci| {
                            self.browser
                                .selected_artists
                                .contains(&cards[ci].artist_lower)
                        },
                        |ci| &cards[ci].track_ids,
                    )
                }
                _ => {
                    if let Some((ref art, ref alb_opt)) = self.playlist.album_filter {
                        if self.playlist.album_filter_by_track_artist && alb_opt.is_none() {
                            self.catalog.tracks_for_track_artist(art)
                        } else {
                            self.catalog.tracks_for_album_filter(art, alb_opt.as_deref())
                        }
                    } else {
                        Vec::new()
                    }
                }
            },
            LibraryBrowserPaneMode::Tree => {
                if !self.browser.selected_tree_track_ids.is_empty() {
                    self.browser
                        .selected_tree_track_ids
                        .iter()
                        .copied()
                        .filter(|tid| self.catalog.contains(*tid))
                        .collect()
                } else if let Some(tid) = self.browser.selected_track_id
                    && self.catalog.contains(tid)
                {
                    vec![tid]
                } else if self.browser.selected_key.is_none() {
                    self.catalog.cached_all_library_ids.as_ref().clone()
                } else {
                    Vec::new()
                }
            }
            LibraryBrowserPaneMode::Facets => {
                if self.facets.has_active_filter() {
                    self.playlist.visible_track_ids.clone()
                } else {
                    Vec::new()
                }
            }
        }
    }

    pub(crate) fn selected_track_ids(&self) -> Vec<TrackId> {
        let out = if self.active_pane == crate::library_views::ActivePane::Library {
            let lib = self.selected_library_track_ids();
            if !lib.is_empty() {
                lib
            } else {
                self.playlist.selected_playlist_track_ids(&self.catalog)
            }
        } else {
            let pl = self.playlist.selected_playlist_track_ids(&self.catalog);
            if !pl.is_empty() {
                pl
            } else {
                self.selected_library_track_ids()
            }
        };
        if !out.is_empty() {
            return out;
        }
        if let Some(tid) = self.playback.playing_track_id
            && self.catalog.contains(tid)
        {
            return vec![tid];
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::PlaylistActions;
    use crate::panes::{DragTracksPayload, PendingAction, playlist::show_playlist_view};
    use crate::theme::apply_theme;
    use eframe::egui;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(1);

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(name: &str) -> Self {
            let id = SEQ.fetch_add(1, Ordering::Relaxed);
            let p = std::env::temp_dir().join(format!(
                "sonde_pl_ops_{name}_{}_{}",
                std::process::id(),
                id
            ));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn make_dummy_track(dir: &Path, stem: &str, title: &str) -> Track {
        let mut tags = TagMap::new();
        tags.set_single("ARTIST", "Tester");
        tags.set_single("ALBUM", "Alb");
        tags.set_single("TITLE", title);
        Track {
            id: TrackId(0),
            path: dir.join(format!("{stem}.flac")),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 100,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties {
                duration_ms: 180_000,
                sample_rate: 44_100,
                channels: 2,
                codec: "FLAC".into(),
                bit_depth: Some(16),
                bitrate_kbps: None,
            },
            replay_gain: ReplayGainInfo::default(),
            tags,
            rating: None,
            play_count: 0,
            in_library: true,
        }
    }

    fn seed_dummy_tracks(app: &mut SondeApp, dir: &Path, count: usize) -> Vec<TrackId> {
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let trk = make_dummy_track(dir, &format!("t{i}"), &format!("Track {i}"));
            let t_clone = trk.clone();
            let tid = app
                .write_db_sync(move |db| db.upsert_single_track(&t_clone))
                .unwrap();
            let mut stored = trk;
            stored.id = tid;
            app.catalog.upsert_track(stored, true);
            out.push(tid);
        }
        out
    }

    #[test]
    fn insert_tracks_at_index_splices_clamps_and_supports_undo() {
        let tmp = TestDir::new("splice");
        let ctx = egui::Context::default();
        let mut app = SondeApp::new_for_test(
            &ctx,
            tmp.0.join("library.db"),
            Vec::new(),
            false,
            None,
        );
        let ids = seed_dummy_tracks(&mut app, &tmp.0, 5);
        app.add_tracks_to_playlist_idx(0, vec![ids[0], ids[1], ids[2]], false);

        assert!(app.insert_tracks_to_playlist_idx_at(0, vec![ids[3]], Some(1), false));
        assert_eq!(
            app.playlist.playlists[0].tracks,
            vec![ids[0], ids[3], ids[1], ids[2]]
        );

        assert!(app.insert_tracks_to_playlist_idx_at(0, vec![ids[4]], Some(0), false));
        assert_eq!(
            app.playlist.playlists[0].tracks,
            vec![ids[4], ids[0], ids[3], ids[1], ids[2]]
        );

        app.undo_playlist_edit();
        assert_eq!(
            app.playlist.playlists[0].tracks,
            vec![ids[0], ids[3], ids[1], ids[2]]
        );

        // Beyond-len index safely appends at end via action dispatch.
        PlaylistActions {
            drop_tracks_to_playlist: Some((Some(0), vec![ids[4]], None)),
            drop_insert_at: Some(999),
            ..Default::default()
        }
        .apply(&mut app, &ctx, false);
        assert_eq!(
            app.playlist.playlists[0].tracks,
            vec![ids[0], ids[3], ids[1], ids[2], ids[4]]
        );
    }

    #[test]
    fn resolve_playlist_insert_idx_handles_filters_and_active_sort() {
        let tmp = TestDir::new("resolve");
        let ctx = egui::Context::default();
        let mut app = SondeApp::new_for_test(
            &ctx,
            tmp.0.join("library.db"),
            Vec::new(),
            false,
            None,
        );
        let ids = seed_dummy_tracks(&mut app, &tmp.0, 4);
        app.add_tracks_to_playlist_idx(0, ids.clone(), false);

        assert_eq!(app.resolve_playlist_insert_idx(0, 2), Some(2));
        assert_eq!(app.resolve_playlist_insert_idx(0, 99), Some(4));

        // Quick filter shows subset [ids[2]]; before row 0 -> pl index 2, after row 0 -> 3.
        app.playlist.search_query = "t2".into();
        app.rebuild_visible_rows();
        assert_eq!(app.playlist.visible_track_ids, vec![ids[2]]);
        assert_eq!(app.resolve_playlist_insert_idx(0, 0), Some(2));
        assert_eq!(app.resolve_playlist_insert_idx(0, 1), Some(3));

        // Active sort still allows positional insertion at the visible sorted boundary.
        app.playlist.search_query.clear();
        app.playlist.sort_col = Some((1, true));
        app.apply_sort(1, true);
        assert_eq!(app.resolve_playlist_insert_idx(0, 1), Some(1));
    }

    #[test]
    fn dropping_tracks_onto_sorted_playlist_row_materializes_sort_and_inserts_at_row() {
        let tmp = TestDir::new("sorted_drop");
        let ctx = egui::Context::default();
        let mut app = SondeApp::new_for_test(
            &ctx,
            tmp.0.join("library.db"),
            Vec::new(),
            false,
            None,
        );
        app.playlist.group_by_album = false;
        let ids = seed_dummy_tracks(&mut app, &tmp.0, 4);
        app.add_tracks_to_playlist_idx(0, vec![ids[0], ids[1], ids[2]], false);

        // Sort descending by Title column (col 3): visible becomes [ids[2], ids[1], ids[0]].
        let title_col = app
            .columns
            .iter()
            .position(|c| c.pattern.contains("%title%"))
            .expect("title column");
        app.playlist.sort_col = Some((title_col, false));
        app.apply_sort(title_col, false);
        assert_eq!(
            app.playlist.visible_track_ids,
            vec![ids[2], ids[1], ids[0]]
        );

        // Drop ids[3] at visual row 1 (between ids[2] and ids[1]).
        let insert_at = app.resolve_playlist_insert_idx(0, 1);
        assert_eq!(insert_at, Some(1));
        PlaylistActions {
            drop_tracks_to_playlist: Some((Some(0), vec![ids[3]], None)),
            drop_insert_at: insert_at,
            ..Default::default()
        }
        .apply(&mut app, &ctx, false);

        assert!(app.playlist.sort_col.is_none());
        assert_eq!(
            app.playlist.playlists[0].tracks,
            vec![ids[2], ids[3], ids[1], ids[0]]
        );
        assert_eq!(
            app.playlist.visible_track_ids,
            vec![ids[2], ids[3], ids[1], ids[0]]
        );

        // Manual reorder also works right after sorting (foobar2000 behavior).
        app.playlist.sort_col = Some((title_col, true));
        app.apply_sort(title_col, true);
        assert!(app.manual_reorder_allowed());
        app.playlist.select_single_row(0);
        app.move_selected_rows(1);
        assert!(app.playlist.sort_col.is_none());
        assert_eq!(
            app.playlist.playlists[0].tracks,
            vec![ids[1], ids[0], ids[2], ids[3]]
        );
    }

    #[test]
    fn dropping_external_tracks_onto_playlist_row_inserts_at_cursor_position() {
        let tmp = TestDir::new("ui_drop");
        let ctx = egui::Context::default();
        let mut app = SondeApp::new_for_test(
            &ctx,
            tmp.0.join("library.db"),
            Vec::new(),
            false,
            None,
        );
        app.playlist.group_by_album = false;
        let ids = seed_dummy_tracks(&mut app, &tmp.0, 4);
        app.add_tracks_to_playlist_idx(0, vec![ids[0], ids[1], ids[2]], false);
        let tokens = apply_theme(&ctx, &app.appearance.theme, None);

        // First frame without pointer release to seed TableState / layout geometry.
        let mut out1 = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(700.0, 360.0),
                )),
                ..Default::default()
            },
            |ui| {
                let mut act = PendingAction::default();
                show_playlist_view(&mut app, &mut act, tokens, ui);
            },
        );
        out1.textures_delta.clear();

        // Compute Y coordinate on the upper half of row 1 (after tab bar + separator + 24px header).
        // Let's probe the row center from visible geometry by querying cell spacing: tab_bar (~24px)
        // + separator (~6px) + header (24px) + row 0 (row_height) -> row 1 starts around ~78px.
        let drag_pos = egui::pos2(240.0, 82.0);
        ctx.set_dragged_id(egui::Id::unique("external_album_drag"));
        egui::DragAndDrop::set_payload(
            &ctx,
            DragTracksPayload {
                source_playlist_idx: None,
                track_ids: vec![ids[3]],
                label: "Dropped".into(),
                playlist_name: Some("Dropped".into()),
            },
        );

        let mut drop_action = PendingAction::default();
        let mut out2 = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(700.0, 360.0),
                )),
                events: vec![
                    egui::Event::PointerMoved(drag_pos),
                    egui::Event::PointerButton {
                        pos: drag_pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ui| {
                show_playlist_view(&mut app, &mut drop_action, tokens, ui);
            },
        );
        out2.textures_delta.clear();

        let inserted_at = drop_action
            .playlist
            .drop_insert_at
            .expect("expected positional insertion index from drop over row");
        assert!(
            inserted_at <= 2,
            "expected drop near top rows instead of bottom append (got {inserted_at})"
        );
        drop_action.apply(&mut app, &ctx);
        assert_eq!(app.playlist.playlists[0].tracks[inserted_at], ids[3]);
    }

    #[test]
    fn copy_cut_and_paste_work_across_playlists_with_undo_and_duplicate_preservation() {
        let tmp = TestDir::new("clipboard");
        let ctx = egui::Context::default();
        let mut app = SondeApp::new_for_test(
            &ctx,
            tmp.0.join("library.db"),
            Vec::new(),
            false,
            None,
        );
        let ids = seed_dummy_tracks(&mut app, &tmp.0, 4);
        app.add_tracks_to_playlist_idx(0, vec![ids[0], ids[1], ids[2]], false);

        // Copy tracks 0 and 1, then paste after row 1 -> [0, 1, 0, 1, 2].
        app.playlist.selected_rows.replace([0, 1].into_iter().collect());
        app.playlist.primary_row = Some(1);
        assert_eq!(app.copy_selected_tracks(None), 2);
        assert_eq!(app.paste_clipboard_tracks(None), 2);
        assert_eq!(
            app.playlist.playlists[0].tracks,
            vec![ids[0], ids[1], ids[0], ids[1], ids[2]]
        );
        assert_eq!(
            app.playlist.selected_rows.iter().copied().collect::<Vec<_>>(),
            vec![2, 3]
        );

        // Cut only the pasted duplicate at row 2 (`ids[0]`), keeping row 0 untouched.
        app.playlist.selected_rows.replace([2].into_iter().collect());
        app.playlist.primary_row = Some(2);
        assert_eq!(app.cut_selected_tracks(None), 1);
        assert_eq!(
            app.playlist.playlists[0].tracks,
            vec![ids[0], ids[1], ids[1], ids[2]]
        );

        // Paste into a second playlist, then undo back cleanly.
        app.create_manual_playlist();
        assert_eq!(app.playlist.active_idx, 1);
        assert_eq!(app.paste_clipboard_tracks(None), 1);
        assert_eq!(app.playlist.playlists[1].tracks, vec![ids[0]]);
        app.undo_playlist_edit();
        assert!(app.playlist.playlists[1].tracks.is_empty());
    }

    #[test]
    fn keyboard_copy_cut_paste_events_work_across_playlists_and_empty_playlist() {
        let tmp = TestDir::new("kbd_clipboard");
        let ctx = egui::Context::default();
        let mut app = SondeApp::new_for_test(
            &ctx,
            tmp.0.join("library.db"),
            Vec::new(),
            false,
            None,
        );
        let ids = seed_dummy_tracks(&mut app, &tmp.0, 3);
        app.add_tracks_to_playlist_idx(0, vec![ids[0], ids[1], ids[2]], false);
        app.active_pane = crate::library_views::ActivePane::Playlist;
        app.playlist.selected_rows.replace([0, 2].into_iter().collect());
        app.playlist.primary_row = Some(2);

        // Simulated egui-winit `Event::Copy` (what Ctrl+C produces in desktop runs).
        let mut out = ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::Copy],
                ..Default::default()
            },
            |ui| crate::actions::handle_shortcuts(&mut app, ui.ctx()),
        );
        out.textures_delta.clear();
        assert_eq!(app.playlist.clipboard_tracks, vec![ids[0], ids[2]]);
        assert!(app.playlist.pending_os_clipboard_text.is_some());

        // Switch to empty second playlist and paste via `Event::Paste`.
        app.create_manual_playlist();
        assert_eq!(app.playlist.active_idx, 1);
        assert!(app.playlist.playlists[1].tracks.is_empty());
        let mut out2 = ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::Paste("dummy".into())],
                ..Default::default()
            },
            |ui| crate::actions::handle_shortcuts(&mut app, ui.ctx()),
        );
        out2.textures_delta.clear();
        assert_eq!(app.playlist.playlists[1].tracks, vec![ids[0], ids[2]]);

        // Cut track 0 from playlist 1 via `Event::Cut`.
        app.playlist.select_single_row(0);
        let mut out3 = ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::Cut],
                ..Default::default()
            },
            |ui| crate::actions::handle_shortcuts(&mut app, ui.ctx()),
        );
        out3.textures_delta.clear();
        assert_eq!(app.playlist.playlists[1].tracks, vec![ids[2]]);
        assert_eq!(app.playlist.clipboard_tracks, vec![ids[0]]);
    }

    #[test]
    fn library_grid_and_tree_ctrl_a_and_ctrl_c_respect_active_pane_and_paste_into_playlist() {
        let tmp = TestDir::new("lib_ctrl_a_c");
        let ctx = egui::Context::default();
        let mut app = SondeApp::new_for_test(
            &ctx,
            tmp.0.join("library.db"),
            Vec::new(),
            false,
            None,
        );
        let ids = seed_dummy_tracks(&mut app, &tmp.0, 3);
        // Set distinct artists/albums so Grid has multiple cards.
        for (idx, (art, alb)) in [
            ("Artist One", "Album A"),
            ("Artist Two", "Album B"),
            ("Artist Three", "Album C"),
        ]
        .iter()
        .enumerate()
        {
            if let Some(mut t) = app.catalog.get(ids[idx]).cloned() {
                t.tags.set_single("ARTIST", *art);
                t.tags.set_single("ALBUM", *alb);
                app.catalog.upsert_track(t, true);
            }
        }
        app.catalog.refresh_library_ids();
        app.views.invalidate_album_views();
        app.ensure_album_cards();
        app.ensure_album_tree();

        // Populate playlist 0 and verify it is NOT selected when Library is active.
        app.add_tracks_to_playlist_idx(0, vec![ids[0], ids[1], ids[2]], false);
        app.playlist.clear_selection();

        // 1. Grid (Artists): render once to populate artist_grid_cache.indices, focus Library.
        app.active_pane = crate::library_views::ActivePane::Library;
        app.browser.pane_mode = crate::library_views::LibraryBrowserPaneMode::Grid;
        app.browser.grid_mode = crate::album_cards::GridEntityMode::Artists;
        let tokens = apply_theme(&ctx, &app.appearance.theme, None);
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 500.0),
                )),
                ..Default::default()
            },
            |ui| {
                let mut act = PendingAction::default();
                crate::panes::library::show_library_pane(&mut app, &mut act, tokens, ui);
                act.apply(&mut app, ui.ctx());
            },
        );
        out.textures_delta.clear();

        // Ctrl+A in Artist Grid selects all 3 artists and leaves playlist.selected_rows empty!
        let mut out_a = ctx.run_ui(
            egui::RawInput {
                events: vec![
                    egui::Event::ModifiersChanged(egui::Modifiers::CTRL),
                    egui::Event::Key {
                        key: egui::Key::A,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::CTRL,
                    },
                ],
                ..Default::default()
            },
            |ui| crate::actions::handle_shortcuts(&mut app, ui.ctx()),
        );
        out_a.textures_delta.clear();
        assert_eq!(app.browser.selected_artists.len(), 3);
        assert!(app.playlist.selected_rows.is_empty());

        // Ctrl+C copies all 3 artists' tracks, then paste into an empty playlist 1.
        let mut out_c = ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::Copy],
                ..Default::default()
            },
            |ui| crate::actions::handle_shortcuts(&mut app, ui.ctx()),
        );
        out_c.textures_delta.clear();
        assert_eq!(app.playlist.clipboard_tracks.len(), 3);

        app.create_manual_playlist();
        app.active_pane = crate::library_views::ActivePane::Playlist;
        let mut out_v = ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::Paste("paths".into())],
                ..Default::default()
            },
            |ui| crate::actions::handle_shortcuts(&mut app, ui.ctx()),
        );
        out_v.textures_delta.clear();
        assert_eq!(app.playlist.playlists[1].tracks.len(), 3);

        // 2. Tree mode: Ctrl+A selects visible tree rows without touching playlist.selected_rows.
        app.active_pane = crate::library_views::ActivePane::Library;
        app.browser.pane_mode = crate::library_views::LibraryBrowserPaneMode::Tree;
        app.playlist.clear_selection();
        let mut out_t = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 500.0),
                )),
                ..Default::default()
            },
            |ui| {
                let mut act = PendingAction::default();
                crate::panes::library::show_library_pane(&mut app, &mut act, tokens, ui);
                act.apply(&mut app, ui.ctx());
            },
        );
        out_t.textures_delta.clear();

        let mut out_ta = ctx.run_ui(
            egui::RawInput {
                events: vec![
                    egui::Event::ModifiersChanged(egui::Modifiers::CTRL),
                    egui::Event::Key {
                        key: egui::Key::A,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::CTRL,
                    },
                ],
                ..Default::default()
            },
            |ui| crate::actions::handle_shortcuts(&mut app, ui.ctx()),
        );
        out_ta.textures_delta.clear();
        assert!(!app.browser.selected_keys.is_empty());
        assert_eq!(app.browser.selected_tree_track_ids.len(), 3);
        assert!(app.playlist.selected_rows.is_empty());

        // Escape in Tree clears tree selection cleanly.
        let mut out_tesc = ctx.run_ui(
            egui::RawInput {
                events: vec![
                    egui::Event::ModifiersChanged(egui::Modifiers::NONE),
                    egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ui| crate::actions::handle_shortcuts(&mut app, ui.ctx()),
        );
        out_tesc.textures_delta.clear();
        assert!(app.browser.selected_keys.is_empty());
        assert!(app.browser.selected_key.is_none());
        assert!(app.browser.selected_tree_track_ids.is_empty());

        // Escape in Grid after Ctrl+A clears grid selection and browse filter cleanly.
        app.browser.pane_mode = crate::library_views::LibraryBrowserPaneMode::Grid;
        app.browser.grid_mode = crate::album_cards::GridEntityMode::Albums;
        let mut out_g = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 500.0),
                )),
                ..Default::default()
            },
            |ui| {
                let mut act = PendingAction::default();
                crate::panes::library::show_library_pane(&mut app, &mut act, tokens, ui);
                act.apply(&mut app, ui.ctx());
            },
        );
        out_g.textures_delta.clear();
        let mut out_ga = ctx.run_ui(
            egui::RawInput {
                events: vec![
                    egui::Event::ModifiersChanged(egui::Modifiers::CTRL),
                    egui::Event::Key {
                        key: egui::Key::A,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::CTRL,
                    },
                ],
                ..Default::default()
            },
            |ui| crate::actions::handle_shortcuts(&mut app, ui.ctx()),
        );
        out_ga.textures_delta.clear();
        assert_eq!(app.browser.selected_albums.len(), 3);
        let mut out_gesc = ctx.run_ui(
            egui::RawInput {
                events: vec![
                    egui::Event::ModifiersChanged(egui::Modifiers::NONE),
                    egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ui| crate::actions::handle_shortcuts(&mut app, ui.ctx()),
        );
        out_gesc.textures_delta.clear();
        assert!(app.browser.selected_albums.is_empty());
        assert!(!app.has_library_browse_filter());
    }

    #[test]
    fn tree_navigation_up_down_plus_minus_properties_and_drop_blocking() {
        let tmp = TestDir::new("tree_nav");
        let ctx = egui::Context::default();
        let mut app = SondeApp::new_for_test(
            &ctx,
            tmp.0.join("library.db"),
            Vec::new(),
            false,
            None,
        );
        let ids = seed_dummy_tracks(&mut app, &tmp.0, 2);
        for (idx, (art, alb)) in [("Alpha", "Album 1"), ("Beta", "Album 2")].iter().enumerate() {
            if let Some(mut t) = app.catalog.get(ids[idx]).cloned() {
                t.tags.set_single("ARTIST", *art);
                t.tags.set_single("ALBUM", *alb);
                app.catalog.upsert_track(t, true);
            }
        }
        app.catalog.refresh_library_ids();
        app.views.invalidate_album_views();
        app.ensure_album_tree();

        app.active_pane = crate::library_views::ActivePane::Library;
        app.browser.pane_mode = crate::library_views::LibraryBrowserPaneMode::Tree;
        app.browser.clear_tree_selection();
        let init_vol = app.playback.volume;
        let tokens = apply_theme(&ctx, &app.appearance.theme, None);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 500.0));

        // Render once so `tree_cache.flat_rows` is built.
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                let mut act = PendingAction::default();
                crate::panes::library::show_library_pane(&mut app, &mut act, tokens, ui);
                act.apply(&mut app, ui.ctx());
            },
        )
        .textures_delta
        .clear();
        assert_eq!(app.browser.tree_cache.flat_rows.len(), 2);

        let send_key = |app: &mut SondeApp, key: egui::Key, mods: egui::Modifiers| {
            ctx.run_ui(
                egui::RawInput {
                    events: vec![
                        egui::Event::ModifiersChanged(mods),
                        egui::Event::Key {
                            key,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: mods,
                        },
                    ],
                    ..Default::default()
                },
                |ui| crate::actions::handle_shortcuts(app, ui.ctx()),
            )
            .textures_delta
            .clear();
        };

        // ArrowDown moves from All Music (row 0) to first artist node ("Alpha").
        send_key(&mut app, egui::Key::ArrowDown, egui::Modifiers::NONE);
        let first_key = app.browser.selected_key.clone().expect("first artist selected");
        assert!(app.playlist.selected_rows.is_empty());

        // '+' expands "Alpha" without changing playback volume!
        send_key(&mut app, egui::Key::Plus, egui::Modifiers::NONE);
        assert!(app.browser.tree_cache.is_expanded(&first_key, false));
        assert!((app.playback.volume - init_vol).abs() < 1e-6);
        assert!(app.browser.tree_cache.flat_rows.len() > 2);

        // ArrowDown moves into first child of "Alpha", then '-' jumps back to parent "Alpha".
        send_key(&mut app, egui::Key::ArrowDown, egui::Modifiers::NONE);
        assert_ne!(app.browser.selected_key.as_deref(), Some(first_key.as_str()));
        send_key(&mut app, egui::Key::Minus, egui::Modifiers::NONE);
        assert_eq!(app.browser.selected_key.as_deref(), Some(first_key.as_str()));

        // Second '-' collapses "Alpha".
        send_key(&mut app, egui::Key::Minus, egui::Modifiers::NONE);
        assert!(!app.browser.tree_cache.is_expanded(&first_key, false));

        // Alt+Enter opens Properties for the selected Tree node's track(s).
        send_key(&mut app, egui::Key::Enter, egui::Modifiers::ALT);
        assert!(app.modals.properties_open);
        assert_eq!(app.modals.properties_ids, vec![ids[0]]);
        app.modals.properties_open = false;

        // Dropping OS URLs or paths onto Tree is rejected (`os_drop_consumed = true`).
        app.os_drop_frame.cursor_pos = Some(egui::pos2(200.0, 200.0));
        app.os_drop_frame.dropped_urls = vec![crate::os_drop::OsDroppedUrl {
            url: "https://example.com/stream".into(),
            title: None,
        }];
        app.os_drop_consumed = false;
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                let mut act = PendingAction::default();
                crate::panes::library::show_library_pane(&mut app, &mut act, tokens, ui);
                act.apply(&mut app, ui.ctx());
            },
        )
        .textures_delta
        .clear();
        assert!(app.os_drop_consumed);
    }

    #[test]
    fn tree_typeahead_jumps_incrementally_and_cycles_without_triggering_mute() {
        let tmp = TestDir::new("tree_typeahead");
        let ctx = egui::Context::default();
        let mut app = SondeApp::new_for_test(
            &ctx,
            tmp.0.join("library.db"),
            Vec::new(),
            false,
            None,
        );
        let artists = [
            "23Hz",
            "A Small, Good Thing",
            "Above & Beyond",
            "Access Denied",
            "Adam F",
            "Madonna",
        ];
        let ids = seed_dummy_tracks(&mut app, &tmp.0, artists.len());
        for (idx, art) in artists.iter().enumerate() {
            if let Some(mut t) = app.catalog.get(ids[idx]).cloned() {
                t.tags.set_single("ARTIST", *art);
                t.tags.set_single("ALBUM", "Alb");
                app.catalog.upsert_track(t, true);
            }
        }
        app.catalog.refresh_library_ids();
        app.views.invalidate_album_views();
        app.ensure_album_tree();

        app.active_pane = crate::library_views::ActivePane::Library;
        app.browser.pane_mode = crate::library_views::LibraryBrowserPaneMode::Tree;
        app.browser.clear_tree_selection();

        let tokens = apply_theme(&ctx, &app.appearance.theme, None);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 500.0));
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                let mut act = PendingAction::default();
                crate::panes::library::show_library_pane(&mut app, &mut act, tokens, ui);
                act.apply(&mut app, ui.ctx());
            },
        )
        .textures_delta
        .clear();
        assert_eq!(app.browser.tree_cache.flat_rows.len(), artists.len());

        let type_char = |app: &mut SondeApp, ch: &str, key: egui::Key| {
            ctx.run_ui(
                egui::RawInput {
                    events: vec![
                        egui::Event::Key {
                            key,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        },
                        egui::Event::Text(ch.to_string()),
                    ],
                    ..Default::default()
                },
                |ui| crate::actions::handle_shortcuts(app, ui.ctx()),
            )
            .textures_delta
            .clear();
        };

        // Typing "access" incrementally: 'a' -> "A Small, Good Thing", then 'c' -> "Access Denied",
        // then "cess" keeps selection on "Access Denied".
        type_char(&mut app, "a", egui::Key::A);
        assert_eq!(app.browser.selected_tree_track_ids, vec![ids[1]]);
        assert_eq!(app.browser.scroll_to_tree_row, Some(2));

        type_char(&mut app, "c", egui::Key::C);
        assert_eq!(app.browser.selected_tree_track_ids, vec![ids[3]]);
        assert_eq!(app.browser.scroll_to_tree_row, Some(4));

        for (ch, k) in [
            ("c", egui::Key::C),
            ("e", egui::Key::E),
            ("s", egui::Key::S),
            ("s", egui::Key::S),
        ] {
            type_char(&mut app, ch, k);
            assert_eq!(app.browser.selected_tree_track_ids, vec![ids[3]]);
        }
        assert_eq!(app.browser.tree_typeahead, "access");

        // After timeout expires, typing 'm' jumps to "Madonna" and does NOT trigger ToggleMute!
        app.browser.tree_typeahead_at =
            Some(std::time::Instant::now() - std::time::Duration::from_secs(2));
        assert!(!app.playback.muted);
        type_char(&mut app, "m", egui::Key::M);
        assert_eq!(app.browser.selected_tree_track_ids, vec![ids[5]]);
        assert!(!app.playback.muted);

        // Repeated 'a' cycles through 'A...' artists when "aa" has no match.
        app.browser.tree_typeahead_at =
            Some(std::time::Instant::now() - std::time::Duration::from_secs(2));
        type_char(&mut app, "a", egui::Key::A);
        assert_eq!(app.browser.selected_tree_track_ids, vec![ids[1]]);
        type_char(&mut app, "a", egui::Key::A);
        assert_eq!(app.browser.selected_tree_track_ids, vec![ids[2]]);
        type_char(&mut app, "a", egui::Key::A);
        assert_eq!(app.browser.selected_tree_track_ids, vec![ids[3]]);

        // Multi-word prefix with Space ("a small") works without toggling playback.
        app.browser.clear_tree_selection();
        let t0 = std::time::Instant::now();
        crate::actions::tree_typeahead_input(&mut app, "a", t0);
        assert_eq!(app.browser.selected_tree_track_ids, vec![ids[1]]);
        type_char(&mut app, " ", egui::Key::Space);
        assert_eq!(app.browser.tree_typeahead, "a ");
        assert_eq!(app.browser.selected_tree_track_ids, vec![ids[1]]);
    }

    #[test]
    fn empty_playlist_right_click_opens_context_menu_with_paste() {
        let tmp = TestDir::new("empty_pl_ctx");
        let ctx = egui::Context::default();
        let mut app = SondeApp::new_for_test(
            &ctx,
            tmp.0.join("library.db"),
            Vec::new(),
            false,
            None,
        );
        let ids = seed_dummy_tracks(&mut app, &tmp.0, 2);
        app.playlist.clipboard_tracks = ids.clone();
        let tokens = apply_theme(&ctx, &app.appearance.theme, None);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 500.0));

        // Frame 1: render empty playlist so layout rects are registered.
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                let mut act = PendingAction::default();
                show_playlist_view(&mut app, &mut act, tokens, ui);
            },
        )
        .textures_delta
        .clear();

        // Frame 2: secondary-click inside the empty playlist body area.
        let click_pos = egui::pos2(300.0, 240.0);
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                events: vec![
                    egui::Event::PointerMoved(click_pos),
                    egui::Event::PointerButton {
                        pos: click_pos,
                        button: egui::PointerButton::Secondary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos: click_pos,
                        button: egui::PointerButton::Secondary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ui| {
                let mut act = PendingAction::default();
                show_playlist_view(&mut app, &mut act, tokens, ui);
            },
        )
        .textures_delta
        .clear();

        // Frame 3: popup context menu should now be open!
        let mut popup_open = false;
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                let mut act = PendingAction::default();
                show_playlist_view(&mut app, &mut act, tokens, ui);
                popup_open = egui::Popup::is_any_open(ui.ctx());
            },
        )
        .textures_delta
        .clear();
        assert!(popup_open, "right-clicking an empty playlist should open context menu");
    }
}


