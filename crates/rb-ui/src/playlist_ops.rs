use crate::KassetteApp;
use crate::playlist_view::PlaylistSortField;
use rb_core::{Playlist, PlaylistId, Track, TrackId};
use tracing::{error, warn};

impl KassetteApp {
    pub(crate) fn toggle_album_group(&mut self, key: &str) {
        self.playlist
            .toggle_album_group(key, &self.catalog, self.theme.row_height);
    }

    pub(crate) fn rebuild_display_rows(&mut self) {
        self.playlist
            .rebuild_display_rows(&self.catalog, self.theme.row_height);
    }

    pub(crate) fn save_playlist_persist(&mut self, pl_idx: usize) {
        let Some(pl_snapshot) = self.playlist.playlists.get(pl_idx).cloned() else {
            return;
        };
        if pl_snapshot.id.0 > 0
            && let Some(ref writer) = self.db_writer
        {
            if writer.send(crate::jobs::DbWriteMsg::SavePlaylist(pl_snapshot.clone())) {
                return;
            }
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
            }
            Err(e) => {
                error!("Failed to save playlist '{}': {e}", pl_snapshot.name);
                self.console_log
                    .push(format!("Failed to save playlist '{}': {e}", pl_snapshot.name));
            }
        }
    }

    pub(crate) fn has_library_browse_filter(&self) -> bool {
        self.playlist.has_browse_filter() || self.facets.has_active_filter()
    }

    pub(crate) fn clear_library_browse_filters(&mut self) {
        self.playlist.clear_browse_filters();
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

    pub(crate) fn add_tracks_to_playlist_idx(
        &mut self,
        target_pl_idx: usize,
        ids: Vec<TrackId>,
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
            self.playlist.playlists[target_pl_idx].tracks = ids;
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
            self.theme.row_height,
        );
        self.sync_playing_row_idx();
        self.rebuild_shuffle_deck();
    }

    pub(crate) fn apply_sort(&mut self, col_nr: usize, asc: bool) {
        self.playlist.apply_sort(
            col_nr,
            asc,
            &self.catalog,
            &self.columns,
            &self.compiled_cols,
            self.theme.row_height,
        );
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

    pub(crate) fn reorder_playlist_tab(&mut self, from: usize, to: usize) {
        self.playlist.reorder_tab(from, to);
    }

    pub(crate) fn sort_manual_playlist(&mut self, idx: usize, field: PlaylistSortField) {
        if self.playlist.sort_manual_playlist(
            idx,
            field,
            &mut self.playback.random_seed,
            &self.catalog,
        ) {
            self.save_playlist_persist(idx);
            if idx == self.playlist.active_idx {
                self.rebuild_visible_rows();
                self.queue_next_track();
            }
        }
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

    pub(crate) fn selected_track_ids(&self) -> Vec<TrackId> {
        let mut out = self.playlist.selected_playlist_track_ids(&self.catalog);
        if out.is_empty()
            && let Some(tid) = self.browser.selected_track_id
            && self.catalog.contains(tid)
        {
            out.push(tid);
        }
        if out.is_empty()
            && let Some(tid) = self.playback.playing_track_id
            && self.catalog.contains(tid)
        {
            out.push(tid);
        }
        out
    }

    pub(crate) fn selected_tracks(&self) -> Vec<Track> {
        let mut out = self.playlist.selected_playlist_tracks(&self.catalog);
        if out.is_empty()
            && let Some(tid) = self.browser.selected_track_id
            && let Some(t) = self.get_track(tid)
        {
            out.push(t.clone());
        }
        if out.is_empty()
            && let Some(tid) = self.playback.playing_track_id
            && let Some(t) = self.get_track(tid)
        {
            out.push(t.clone());
        }
        out
    }
}

