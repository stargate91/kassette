use crate::RustbarApp;
use crate::album_cards::track_matches_album_filter;
use crate::playback_order::{PlaylistSnapshot, mix_seed, reorder_selected_indices};
pub(crate) use crate::playlist_view::{
    PlaylistDisplayRow, PlaylistSortField, apply_range_selection, build_display_rows,
    compute_display_row_offsets, push_undo_snapshot_to, reorder_tab_with_active,
};
use rayon::prelude::*;
use rb_core::{Playlist, PlaylistId, Track, TrackId};
use rb_titlefmt::QueryExpr;
use std::collections::{BTreeSet, HashSet};
use tracing::error;

impl RustbarApp {
    pub(crate) fn toggle_album_group(&mut self, key: &str) {
        if !self.collapsed_album_groups.remove(key) {
            self.collapsed_album_groups.insert(key.to_string());
        }
        self.rebuild_display_rows();
    }

    pub(crate) fn rebuild_display_rows(&mut self) {
        self.display_rows.clear();
        self.display_row_offsets.clear();
        if !self.group_by_album {
            return;
        }
        let tracks = &self.catalog.tracks;
        let track_index = &self.catalog.track_index;
        self.display_rows = build_display_rows(
            &self.visible_track_ids,
            &self.collapsed_album_groups,
            |tid| track_index.get(&tid).and_then(|&i| tracks.get(i)).map(std::sync::Arc::as_ref),
        );
        self.display_row_offsets =
            compute_display_row_offsets(&self.display_rows, self.theme.row_height);
    }

    pub(crate) fn save_playlist_persist(&mut self, pl_idx: usize) {
        let Some(pl) = self.playlists.get_mut(pl_idx) else {
            return;
        };
        if pl.id.0 > 0
            && let Some(ref tx) = self.db_writer_tx
        {
            if let Err(e) = tx.send(crate::jobs::DbWriteMsg::SavePlaylist(pl.clone())) {
                error!("Playlist writer channel closed: {e}");
                self.console_log
                    .push(format!("Warning: failed to queue playlist save: {e}"));
            } else {
                return;
            }
        }
        match self.db.save_playlist(pl) {
            Ok(pid) => pl.id = pid,
            Err(e) => {
                error!("Failed to save playlist '{}': {e}", pl.name);
                self.console_log
                    .push(format!("Failed to save playlist '{}': {e}", pl.name));
            }
        }
    }

    pub(crate) fn has_library_browse_filter(&self) -> bool {
        self.album_filter.is_some()
            || self.library_node_filter.is_some()
            || self.facets.has_active_filter()
    }

    pub(crate) fn clear_library_browse_filters(&mut self) {
        self.album_filter = None;
        self.library_node_filter = None;
        if self.facets.has_active_filter() {
            self.facets.selected.fill(None);
            self.rebuild_facets();
        }
    }

    pub(crate) fn manual_reorder_allowed(&self) -> bool {
        !self.group_by_album
            && !self.has_library_browse_filter()
            && self.sort_col.is_none()
            && self.search_query.trim().is_empty()
            && self
                .playlists
                .get(self.active_playlist_idx)
                .is_some_and(|pl| pl.auto_query.is_none() && pl.tracks.len() >= 2)
    }

    pub(crate) fn can_remove_from_active_playlist(&self) -> bool {
        !self.has_library_browse_filter()
            && self
                .playlists
                .get(self.active_playlist_idx)
                .is_some_and(|pl| pl.auto_query.is_none())
    }

    pub(crate) fn create_manual_playlist(&mut self) {
        let idx = self.playlists.len() + 1;
        self.create_playlist_with_tracks(format!("Playlist {idx}"), Vec::new());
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
        match self.db.save_playlist(&pl) {
            Ok(pid) => pl.id = pid,
            Err(e) => {
                error!("Failed to persist new playlist '{}': {e}", pl.name);
                self.console_log
                    .push(format!("Failed to save playlist '{}': {e}", pl.name));
            }
        }
        self.playlists.push(pl);
        self.active_playlist_idx = self.playlists.len() - 1;
        self.clear_playlist_selection();
        self.rebuild_visible_rows();
    }

    pub(crate) fn clear_playlist_selection(&mut self) {
        self.selected_rows.clear();
        self.primary_row = None;
        self.selection_anchor = None;
    }

    pub(crate) fn select_single_row(&mut self, row: usize) {
        self.primary_row = Some(row);
        self.selection_anchor = Some(row);
        self.selected_rows.clear();
        self.selected_rows.insert(row);
    }

    pub(crate) fn extend_selection_to_row(&mut self, target: usize, clear_existing: bool) {
        apply_range_selection(
            &mut self.selected_rows,
            &mut self.primary_row,
            &mut self.selection_anchor,
            target,
            clear_existing,
        );
    }

    pub(crate) fn add_tracks_to_playlist_idx(
        &mut self,
        target_pl_idx: usize,
        ids: Vec<TrackId>,
        replace: bool,
    ) -> bool {
        if ids.is_empty()
            || !self
                .playlists
                .get(target_pl_idx)
                .is_some_and(|pl| pl.auto_query.is_none())
        {
            return false;
        }
        self.push_undo_snapshot_for(target_pl_idx);
        let count = ids.len();
        let pl_name = self.playlists[target_pl_idx].name.clone();
        if replace {
            self.playlists[target_pl_idx].tracks = ids;
        } else {
            self.playlists[target_pl_idx].tracks.extend(ids);
        }
        self.save_playlist_persist(target_pl_idx);
        if target_pl_idx == self.active_playlist_idx {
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
        self.stale_autoplaylists.clear();
        let active = self.active_playlist_idx;
        for (idx, pl) in self.playlists.iter_mut().enumerate() {
            let Some(ref q) = pl.auto_query else {
                continue;
            };
            if idx == active {
                match QueryExpr::parse(q) {
                    Ok(Some(expr)) => {
                        pl.tracks = self
                            .catalog
                            .tracks
                            .iter()
                            .filter(|t| t.in_library && expr.matches(t))
                            .map(|t| t.id)
                            .collect();
                    }
                    Ok(None) => {}
                    Err(e) => {
                        tracing::warn!("Invalid autoplaylist query '{}' for '{}': {e}", q, pl.name);
                    }
                }
            } else {
                self.stale_autoplaylists.insert(pl.id);
            }
        }
    }

    pub(crate) fn ensure_autoplaylist_fresh(&mut self, pl_idx: usize) {
        let Some(pl) = self.playlists.get_mut(pl_idx) else {
            return;
        };
        if !self.stale_autoplaylists.remove(&pl.id) {
            return;
        }
        if let Some(ref q) = pl.auto_query {
            match QueryExpr::parse(q) {
                Ok(Some(expr)) => {
                    pl.tracks = self
                        .catalog
                        .tracks
                        .iter()
                        .filter(|t| t.in_library && expr.matches(t))
                        .map(|t| t.id)
                        .collect();
                }
                Ok(None) => {}
                Err(e) => {
                    tracing::warn!("Invalid autoplaylist query '{}' for '{}': {e}", q, pl.name);
                }
            }
        }
    }

    pub(crate) fn rebuild_visible_rows(&mut self) {
        self.ensure_autoplaylist_fresh(self.active_playlist_idx);
        if self.catalog.facets_dirty && self.facets.has_active_filter() {
            self.ensure_facets();
        }
        let browsing_library = self.has_library_browse_filter();
        let node_filter_set: Option<HashSet<TrackId>> = self
            .library_node_filter
            .as_ref()
            .map(|(_, ids)| ids.iter().copied().collect());
        let query = if let Some((ref cached_raw, ref cached_expr)) = self.cached_search_query
            && cached_raw == &self.search_query
        {
            cached_expr.as_ref()
        } else {
            let parsed = match QueryExpr::parse(&self.search_query) {
                Ok(q) => q,
                Err(e) => {
                    tracing::debug!("Invalid playlist filter query '{}': {e}", self.search_query);
                    None
                }
            };
            self.cached_search_query = Some((self.search_query.clone(), parsed));
            self.cached_search_query
                .as_ref()
                .and_then(|(_, expr)| expr.as_ref())
        };
        let facet_allow = self.facets.matching_ids.as_ref();

        let matches_filters = |t: &Track| -> bool {
            if let Some(ref allow) = node_filter_set
                && !allow.contains(&t.id)
            {
                return false;
            }
            if let Some(allow) = facet_allow
                && !allow.contains(&t.id)
            {
                return false;
            }
            if let Some((ref art, ref alb_opt)) = self.album_filter
                && !track_matches_album_filter(t, art, alb_opt.as_deref())
            {
                return false;
            }
            if let Some(q) = query {
                return q.matches(t);
            }
            true
        };

        if browsing_library {
            self.visible_track_ids = self
                .catalog
                .tracks
                .iter()
                .filter(|t| t.in_library && matches_filters(t))
                .map(|t| t.id)
                .collect();
        } else {
            let Some(pl) = self.playlists.get(self.active_playlist_idx) else {
                self.visible_track_ids.clear();
                self.catalog.bump_metadata_rev();
                return;
            };
            self.visible_track_ids = pl
                .tracks
                .iter()
                .copied()
                .filter(|tid| self.get_track(*tid).is_some_and(matches_filters))
                .collect();
        }

        if let Some((col_nr, asc)) = self.sort_col {
            self.apply_sort(col_nr, asc);
        }
        self.catalog.bump_metadata_rev();
        self.rebuild_display_rows();
        self.sync_playing_row_idx();
        self.rebuild_shuffle_deck();
    }

    pub(crate) fn apply_sort(&mut self, col_nr: usize, asc: bool) {
        if col_nr == 0 {
            return;
        }
        let is_rating_stars = self
            .columns
            .get(col_nr)
            .is_some_and(|c| c.pattern.trim().eq_ignore_ascii_case("%rating_stars%"));
        if is_rating_stars {
            let mut keyed: Vec<(TrackId, u8)> = self
                .visible_track_ids
                .iter()
                .filter_map(|&tid| self.get_track(tid).map(|t| (tid, t.rating.unwrap_or(0))))
                .collect();
            keyed.sort_by(|a, b| {
                let ord = a.1.cmp(&b.1);
                if asc { ord } else { ord.reverse() }
            });
            self.visible_track_ids = keyed.into_iter().map(|(id, _)| id).collect();
            self.rebuild_display_rows();
            self.sync_playing_row_idx();
            return;
        }
        let Some(Some(tf)) = self.compiled_cols.get(col_nr) else {
            return;
        };
        let keyed: Vec<(TrackId, String)> = if self.visible_track_ids.len() >= 1500 {
            let tracks = &self.catalog.tracks;
            let track_index = &self.catalog.track_index;
            let mut pairs: Vec<(TrackId, String)> = self
                .visible_track_ids
                .par_iter()
                .filter_map(|&tid| {
                    let &ti = track_index.get(&tid)?;
                    let t = tracks.get(ti)?;
                    let mut buf = String::with_capacity(48);
                    tf.evaluate_into(t, &mut buf);
                    let key = if buf.is_ascii() {
                        buf.make_ascii_lowercase();
                        buf
                    } else {
                        buf.to_lowercase()
                    };
                    Some((tid, key))
                })
                .collect();
            pairs.par_sort_unstable_by(|a, b| {
                let ord = a.1.cmp(&b.1);
                if asc { ord } else { ord.reverse() }
            });
            pairs
        } else {
            let mut pairs: Vec<(TrackId, String)> = {
                let mut cell_cache = self.catalog.cell_cache.borrow_mut();
                let mut buf = String::with_capacity(48);
                self.visible_track_ids
                    .iter()
                    .filter_map(|&tid| {
                        let t = self.get_track(tid)?;
                        if let Some(cached) = cell_cache.get(&tid)
                            && let Some(col_spans) = cached.get(col_nr)
                        {
                            buf.clear();
                            for s in col_spans {
                                buf.push_str(&s.text);
                            }
                        } else {
                            tf.evaluate_into(t, &mut buf);
                        }
                        let key = if buf.is_ascii() {
                            buf.to_ascii_lowercase()
                        } else {
                            buf.to_lowercase()
                        };
                        Some((tid, key))
                    })
                    .collect()
            };
            pairs.sort_unstable_by(|a, b| {
                let ord = a.1.cmp(&b.1);
                if asc { ord } else { ord.reverse() }
            });
            pairs
        };
        self.visible_track_ids = keyed.into_iter().map(|(id, _)| id).collect();
        self.rebuild_display_rows();
        self.sync_playing_row_idx();
    }

    pub(crate) fn duplicate_playlist(&mut self, idx: usize) {
        self.ensure_autoplaylist_fresh(idx);
        let Some(src) = self.playlists.get(idx) else {
            return;
        };
        let tracks = if idx == self.active_playlist_idx && !self.visible_track_ids.is_empty() {
            self.visible_track_ids.clone()
        } else {
            src.tracks.clone()
        };
        let name = format!("{} (Copy)", src.name);
        self.create_playlist_with_tracks(name, tracks);
    }

    pub(crate) fn reorder_playlist_tab(&mut self, from: usize, to: usize) {
        reorder_tab_with_active(&mut self.playlists, &mut self.active_playlist_idx, from, to);
    }

    pub(crate) fn sort_manual_playlist(&mut self, idx: usize, field: PlaylistSortField) {
        let Some(pl) = self.playlists.get(idx) else {
            return;
        };
        if pl.auto_query.is_some() || pl.tracks.len() < 2 {
            return;
        }
        let mut new_tracks = pl.tracks.clone();
        push_undo_snapshot_to(
            &mut self.undo_stack,
            &mut self.redo_stack,
            idx,
            new_tracks.clone(),
        );
        match field {
            PlaylistSortField::Randomize => {
                self.playback.random_seed = mix_seed(self.playback.random_seed ^ (idx as u64 + 1));
                crate::playback_order::fisher_yates(&mut new_tracks, self.playback.random_seed);
            }
            PlaylistSortField::Artist | PlaylistSortField::Album | PlaylistSortField::Title => {
                let mut keyed: Vec<(TrackId, String, String, u32)> = new_tracks
                    .iter()
                    .map(|&tid| {
                        let (k1, k2, trk) = self
                            .get_track(tid)
                            .map(|t| {
                                let art = rb_titlefmt::resolve_field("album artist", t)
                                    .text
                                    .to_ascii_lowercase();
                                let alb = rb_titlefmt::resolve_field("album", t)
                                    .text
                                    .to_ascii_lowercase();
                                let tit = rb_titlefmt::resolve_field("title", t)
                                    .text
                                    .to_ascii_lowercase();
                                let trk_no = t
                                    .tags
                                    .get_first("TRACKNUMBER")
                                    .and_then(|s| s.split('/').next())
                                    .and_then(|s| s.trim().parse::<u32>().ok())
                                    .unwrap_or(0);
                                match field {
                                    PlaylistSortField::Artist => (art, alb, trk_no),
                                    PlaylistSortField::Album => (alb, art, trk_no),
                                    PlaylistSortField::Title => (tit, art, trk_no),
                                    PlaylistSortField::Randomize => unreachable!(),
                                }
                            })
                            .unwrap_or_default();
                        (tid, k1, k2, trk)
                    })
                    .collect();
                keyed.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.2.cmp(&b.2)).then_with(|| a.3.cmp(&b.3)));
                new_tracks = keyed.into_iter().map(|(id, _, _, _)| id).collect();
            }
        }
        if let Some(pl) = self.playlists.get_mut(idx) {
            pl.tracks = new_tracks;
        }
        self.save_playlist_persist(idx);
        if idx == self.active_playlist_idx {
            self.rebuild_visible_rows();
            self.queue_next_track();
        }
    }

    pub(crate) fn push_undo_snapshot(&mut self) {
        self.push_undo_snapshot_for(self.active_playlist_idx);
    }

    pub(crate) fn push_undo_snapshot_for(&mut self, pl_idx: usize) {
        let Some(pl) = self.playlists.get(pl_idx) else {
            return;
        };
        if pl.auto_query.is_some() {
            return;
        }
        push_undo_snapshot_to(
            &mut self.undo_stack,
            &mut self.redo_stack,
            pl_idx,
            pl.tracks.clone(),
        );
    }

    pub(crate) fn undo_playlist_edit(&mut self) {
        let Some(snap) = self.undo_stack.pop() else {
            return;
        };
        let Some(pl) = self.playlists.get_mut(snap.playlist_idx) else {
            return;
        };
        self.redo_stack.push(PlaylistSnapshot {
            playlist_idx: snap.playlist_idx,
            tracks: std::mem::replace(&mut pl.tracks, snap.tracks),
        });
        self.active_playlist_idx = snap.playlist_idx;
        self.save_playlist_persist(snap.playlist_idx);
        self.clear_playlist_selection();
        self.rebuild_visible_rows();
        self.queue_next_track();
        self.log("Undid playlist edit.");
    }

    pub(crate) fn redo_playlist_edit(&mut self) {
        let Some(snap) = self.redo_stack.pop() else {
            return;
        };
        let Some(pl) = self.playlists.get_mut(snap.playlist_idx) else {
            return;
        };
        self.undo_stack.push(PlaylistSnapshot {
            playlist_idx: snap.playlist_idx,
            tracks: std::mem::replace(&mut pl.tracks, snap.tracks),
        });
        self.active_playlist_idx = snap.playlist_idx;
        self.save_playlist_persist(snap.playlist_idx);
        self.clear_playlist_selection();
        self.rebuild_visible_rows();
        self.queue_next_track();
        self.log("Redid playlist edit.");
    }

    pub(crate) fn remove_selected_from_playlist(&mut self) {
        if self.selected_rows.is_empty() || !self.can_remove_from_active_playlist() {
            return;
        }
        let remove_ids: BTreeSet<TrackId> = self
            .selected_rows
            .iter()
            .filter_map(|&r| self.visible_track_ids.get(r).copied())
            .collect();
        self.push_undo_snapshot();
        if let Some(pl) = self.playlists.get_mut(self.active_playlist_idx) {
            pl.tracks.retain(|id| !remove_ids.contains(id));
            self.save_playlist_persist(self.active_playlist_idx);
            self.clear_playlist_selection();
            self.rebuild_visible_rows();
            self.queue_next_track();
        }
    }

    pub(crate) fn move_selected_rows(&mut self, delta: isize) {
        if !self.manual_reorder_allowed() {
            return;
        }
        let mut sel = (*self.selected_rows).clone();
        if sel.is_empty()
            && let Some(r) = self.primary_row
        {
            sel.insert(r);
        }
        self.push_undo_snapshot();
        let Some(pl) = self.playlists.get_mut(self.active_playlist_idx) else {
            self.undo_stack.pop();
            return;
        };
        let Some(new_sel) = reorder_selected_indices(&mut pl.tracks, &sel, delta) else {
            self.undo_stack.pop();
            return;
        };
        self.save_playlist_persist(self.active_playlist_idx);
        let new_primary = if delta < 0 {
            new_sel.iter().next().copied()
        } else {
            new_sel.iter().next_back().copied()
        };
        self.primary_row = new_primary;
        self.selection_anchor = None;
        self.selected_rows.replace(new_sel);
        if let Some(p) = new_primary {
            self.scroll_to_row = Some((p, None));
        }
        self.rebuild_visible_rows();
        self.queue_next_track();
    }

    pub(crate) fn selected_total_duration_ms(&self) -> u64 {
        let sel_rev = self.selected_rows.rev();
        let meta_rev = self.catalog.metadata_rev();
        let (cached_sel, cached_meta, cached_ms) = self.sel_duration_cache.get();
        if cached_sel == sel_rev && cached_meta == meta_rev && meta_rev != 0 {
            return cached_ms;
        }
        let sum: u64 = self
            .selected_rows
            .iter()
            .filter_map(|&r| self.visible_track_ids.get(r).copied())
            .filter_map(|tid| self.get_track(tid))
            .map(Track::effective_duration_ms)
            .sum();
        self.sel_duration_cache.set((sel_rev, meta_rev, sum));
        sum
    }

    pub(crate) fn selected_track_ids(&self) -> Vec<TrackId> {
        let mut out: Vec<TrackId> = self
            .selected_rows
            .iter()
            .filter_map(|&r| self.visible_track_ids.get(r).copied())
            .filter(|tid| self.catalog.contains(*tid))
            .collect();
        if out.is_empty()
            && let Some(tid) = self.selected_library_track_id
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
        let mut out: Vec<Track> = self
            .selected_rows
            .iter()
            .filter_map(|&r| self.visible_track_ids.get(r).copied())
            .filter_map(|tid| self.get_track(tid).cloned())
            .collect();
        if out.is_empty()
            && let Some(tid) = self.selected_library_track_id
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

