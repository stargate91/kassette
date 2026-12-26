use crate::album_cards::{track_matches_album_filter_with_buf, track_matches_track_artist};
use crate::facets_state::FacetState;
use crate::library_catalog::LibraryCatalog;
use crate::playback_order::{
    PlaylistSnapshot, mix_seed, reorder_manual_selection, reorder_selected_indices,
};
pub(crate) use crate::playlist_view::{
    PlaylistDisplayRow, PlaylistSortField, apply_range_selection, build_display_rows,
    compute_display_row_offsets, push_undo_snapshot_to, reorder_tab_with_active,
};
use crate::cell_cache::TrackedSelection;
use crate::column_spec::ColumnSpec;
use eframe::egui;
use rayon::prelude::*;
use rb_core::{Playlist, PlaylistId, Track, TrackId};
use rb_titlefmt::{QueryExpr, TitleFormat};
use std::cell::Cell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

/// Owns playlist tabs, visible/filtered/sorted track rows, selection, undo history, and grouping state.
pub(crate) struct PlaylistWorkspace {
    pub(crate) playlists: Vec<Playlist>,
    pub(crate) active_idx: usize,
    pub(crate) visible_track_ids: Vec<TrackId>,

    pub(crate) selected_rows: TrackedSelection,
    pub(crate) primary_row: Option<usize>,
    pub(crate) selection_anchor: Option<usize>,
    pub(crate) sel_duration_cache: Cell<(u64, u64, u64)>,
    pub(crate) stale_autoplaylists: HashSet<PlaylistId>,
    pub(crate) undo_stack: Vec<PlaylistSnapshot>,
    pub(crate) redo_stack: Vec<PlaylistSnapshot>,

    pub(crate) sort_col: Option<(usize, bool)>,
    pub(crate) scroll_to_row: Option<(usize, Option<egui::Align>)>,
    pub(crate) dragging_row: Option<usize>,
    pub(crate) dragging_tab: Option<usize>,
    pub(crate) dragging_col: Option<usize>,
    pub(crate) search_query: String,
    pub(crate) cached_search_query: Option<(String, Option<QueryExpr>)>,
    pub(crate) cached_autoplaylist_queries: HashMap<PlaylistId, (String, Option<QueryExpr>)>,
    pub(crate) pending_filter_at: Option<Instant>,
    pub(crate) album_filter: Option<(String, Option<String>)>,
    pub(crate) album_filter_by_track_artist: bool,
    pub(crate) library_node_filter: Option<(String, Arc<HashSet<TrackId>>)>,

    pub(crate) group_by_album: bool,
    pub(crate) collapsed_album_groups: BTreeSet<String>,
    pub(crate) display_rows: Vec<PlaylistDisplayRow>,
    pub(crate) display_row_offsets: Vec<f32>,
}

impl PlaylistWorkspace {
    pub(crate) fn new(
        playlists: Vec<Playlist>,
        group_by_album: bool,
        collapsed_album_groups: BTreeSet<String>,
    ) -> Self {
        Self {
            playlists,
            active_idx: 0,
            visible_track_ids: Vec::new(),
            selected_rows: TrackedSelection::default(),
            primary_row: None,
            selection_anchor: None,
            sel_duration_cache: Cell::new((0, 0, 0)),
            stale_autoplaylists: HashSet::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            sort_col: None,
            scroll_to_row: None,
            dragging_row: None,
            dragging_tab: None,
            dragging_col: None,
            search_query: String::new(),
            cached_search_query: None,
            cached_autoplaylist_queries: HashMap::new(),
            pending_filter_at: None,
            album_filter: None,
            album_filter_by_track_artist: false,
            library_node_filter: None,
            group_by_album,
            collapsed_album_groups,
            display_rows: Vec::new(),
            display_row_offsets: Vec::new(),
        }
    }

    pub(crate) fn active_playlist(&self) -> Option<&Playlist> {
        self.playlists.get(self.active_idx)
    }

    pub(crate) fn active_is_manual(&self) -> bool {
        self.active_playlist()
            .is_some_and(|pl| pl.auto_query.is_none())
    }

    pub(crate) fn has_browse_filter(&self) -> bool {
        self.album_filter.is_some() || self.library_node_filter.is_some()
    }

    pub(crate) fn clear_browse_filters(&mut self) {
        self.album_filter = None;
        self.album_filter_by_track_artist = false;
        self.library_node_filter = None;
    }

    pub(crate) fn manual_reorder_allowed(&self, facets: &FacetState) -> bool {
        !self.group_by_album
            && !self.has_browse_filter()
            && !facets.has_active_filter()
            && self.search_query.trim().is_empty()
            && self
                .active_playlist()
                .is_some_and(|pl| pl.auto_query.is_none() && pl.tracks.len() >= 2)
    }

    pub(crate) fn visible_slot_indices(&self, pl_idx: usize) -> Vec<usize> {
        let Some(pl) = self.playlists.get(pl_idx) else {
            return Vec::new();
        };
        if pl_idx != self.active_idx {
            return Vec::new();
        }
        let mut remaining: HashMap<TrackId, usize> =
            HashMap::with_capacity(self.visible_track_ids.len());
        for &tid in &self.visible_track_ids {
            *remaining.entry(tid).or_insert(0) += 1;
        }
        let mut slots = Vec::with_capacity(self.visible_track_ids.len());
        for (idx, &tid) in pl.tracks.iter().enumerate() {
            if let Some(cnt) = remaining.get_mut(&tid)
                && *cnt > 0
            {
                *cnt -= 1;
                slots.push(idx);
            }
        }
        slots
    }

    /// Commits the current column-sorted display order into `pl.tracks` and clears `sort_col`
    /// before a positional insert or manual reorder mutates the active manual playlist.
    pub(crate) fn materialize_sort_if_active(&mut self, pl_idx: usize) -> bool {
        if self.sort_col.is_none()
            || pl_idx != self.active_idx
            || !self
                .playlists
                .get(pl_idx)
                .is_some_and(|pl| pl.auto_query.is_none())
        {
            return false;
        }
        let slots = self.visible_slot_indices(pl_idx);
        let vis = &self.visible_track_ids;
        if let Some(pl) = self.playlists.get_mut(pl_idx)
            && slots.len() == vis.len()
        {
            for (&slot_idx, &tid) in slots.iter().zip(vis.iter()) {
                pl.tracks[slot_idx] = tid;
            }
        }
        self.sort_col = None;
        true
    }

    pub(crate) fn can_remove_from_active(&self, facets: &FacetState) -> bool {
        !self.has_browse_filter()
            && !facets.has_active_filter()
            && self.active_is_manual()
    }

    pub(crate) fn clear_selection(&mut self) {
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

    pub(crate) fn toggle_album_group(
        &mut self,
        key: &str,
        catalog: &LibraryCatalog,
        row_height: f32,
    ) {
        if !self.collapsed_album_groups.remove(key) {
            self.collapsed_album_groups.insert(key.to_string());
        }
        self.rebuild_display_rows(catalog, row_height);
    }

    pub(crate) fn rebuild_display_rows(&mut self, catalog: &LibraryCatalog, row_height: f32) {
        self.display_rows.clear();
        self.display_row_offsets.clear();
        if !self.group_by_album {
            return;
        }
        let tracks = &catalog.tracks;
        let track_index = &catalog.track_index;
        self.display_rows = build_display_rows(
            &self.visible_track_ids,
            &self.collapsed_album_groups,
            |tid| {
                track_index
                    .get(&tid)
                    .and_then(|&i| tracks.get(i))
                    .map(std::sync::Arc::as_ref)
            },
        );
        self.display_row_offsets = compute_display_row_offsets(&self.display_rows, row_height);
    }

    pub(crate) fn mark_all_autoplaylists_stale(&mut self) {
        for pl in &self.playlists {
            if pl.auto_query.is_some() {
                self.stale_autoplaylists.insert(pl.id);
            }
        }
    }

    pub(crate) fn has_stale_active_autoplaylist(&self) -> bool {
        self.active_playlist()
            .is_some_and(|pl| pl.auto_query.is_some() && self.stale_autoplaylists.contains(&pl.id))
    }

    pub(crate) fn refresh_autoplaylists(&mut self, catalog: &LibraryCatalog) {
        self.stale_autoplaylists.clear();
        let active = self.active_idx;
        let mut scratch = String::with_capacity(64);
        for (idx, pl) in self.playlists.iter_mut().enumerate() {
            let Some(ref q) = pl.auto_query else {
                continue;
            };
            if idx == active {
                let expr_opt = cached_autoplaylist_expr(
                    &mut self.cached_autoplaylist_queries,
                    pl.id,
                    &pl.name,
                    q,
                );
                if let Some(expr) = expr_opt {
                    pl.tracks = catalog
                        .tracks
                        .iter()
                        .filter(|t| t.in_library && expr.matches_with_scratch(t, &mut scratch))
                        .map(|t| t.id)
                        .collect();
                }
            } else {
                self.stale_autoplaylists.insert(pl.id);
            }
        }
    }

    pub(crate) fn ensure_autoplaylist_fresh(&mut self, pl_idx: usize, catalog: &LibraryCatalog) {
        let Some(pl) = self.playlists.get_mut(pl_idx) else {
            return;
        };
        if !self.stale_autoplaylists.remove(&pl.id) {
            return;
        }
        if let Some(ref q) = pl.auto_query {
            let expr_opt = cached_autoplaylist_expr(
                &mut self.cached_autoplaylist_queries,
                pl.id,
                &pl.name,
                q,
            );
            if let Some(expr) = expr_opt {
                let mut scratch = String::with_capacity(64);
                pl.tracks = catalog
                    .tracks
                    .iter()
                    .filter(|t| t.in_library && expr.matches_with_scratch(t, &mut scratch))
                    .map(|t| t.id)
                    .collect();
            }
        }
    }

    pub(crate) fn rebuild_visible_rows(
        &mut self,
        catalog: &LibraryCatalog,
        facets: &FacetState,
        columns: &[ColumnSpec],
        compiled_cols: &[Option<TitleFormat>],
        row_height: f32,
    ) {
        self.ensure_autoplaylist_fresh(self.active_idx, catalog);
        let browsing_library = self.has_browse_filter() || facets.has_active_filter();
        let node_filter_set = self
            .library_node_filter
            .as_ref()
            .map(|(_, ids)| ids.as_ref());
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
        let facet_allow = facets.matching_ids.as_ref();
        let album_filter = self.album_filter.as_ref();
        let by_track_artist = self.album_filter_by_track_artist;

        let matches_track = |t: &Track, buf: &mut String| -> bool {
            if let Some(allow) = node_filter_set
                && !allow.contains(&t.id)
            {
                return false;
            }
            if let Some(allow) = facet_allow
                && !allow.contains(&t.id)
            {
                return false;
            }
            if let Some((art, alb_opt)) = album_filter {
                let matched = if by_track_artist && alb_opt.is_none() {
                    track_matches_track_artist(t, art)
                } else {
                    track_matches_album_filter_with_buf(t, art, alb_opt.as_deref(), buf)
                };
                if !matched {
                    return false;
                }
            }
            if let Some(q) = query {
                return q.matches_with_scratch(t, buf);
            }
            true
        };

        if browsing_library {
            if catalog.tracks.len() >= 4000 && (query.is_some() || album_filter.is_some()) {
                self.visible_track_ids = catalog
                    .tracks
                    .par_iter()
                    .filter_map(|t| {
                        let mut buf = String::with_capacity(64);
                        (t.in_library && matches_track(t, &mut buf)).then_some(t.id)
                    })
                    .collect();
            } else {
                let mut buf = String::with_capacity(64);
                self.visible_track_ids = catalog
                    .tracks
                    .iter()
                    .filter(|t| t.in_library && matches_track(t, &mut buf))
                    .map(|t| t.id)
                    .collect();
            }
        } else {
            let Some(pl) = self.playlists.get(self.active_idx) else {
                self.visible_track_ids.clear();
                catalog.bump_metadata_rev();
                return;
            };
            let mut buf = String::with_capacity(64);
            self.visible_track_ids = pl
                .tracks
                .iter()
                .copied()
                .filter(|tid| catalog.get(*tid).is_some_and(|t| matches_track(t, &mut buf)))
                .collect();
        }

        if let Some((col_nr, asc)) = self.sort_col {
            self.apply_sort(col_nr, asc, catalog, columns, compiled_cols, row_height);
        } else {
            self.rebuild_display_rows(catalog, row_height);
        }
        catalog.bump_metadata_rev();
    }

    pub(crate) fn apply_sort(
        &mut self,
        col_nr: usize,
        asc: bool,
        catalog: &LibraryCatalog,
        columns: &[ColumnSpec],
        compiled_cols: &[Option<TitleFormat>],
        row_height: f32,
    ) {
        if col_nr == 0 {
            return;
        }
        let is_rating_stars = columns
            .get(col_nr)
            .is_some_and(|c| c.pattern.trim().eq_ignore_ascii_case("%rating_stars%"));
        if is_rating_stars {
            let mut keyed: Vec<(TrackId, u8)> = self
                .visible_track_ids
                .iter()
                .filter_map(|&tid| catalog.get(tid).map(|t| (tid, t.rating.unwrap_or(0))))
                .collect();
            keyed.sort_by(|a, b| {
                let ord = a.1.cmp(&b.1);
                if asc { ord } else { ord.reverse() }
            });
            self.visible_track_ids = keyed.into_iter().map(|(id, _)| id).collect();
            self.rebuild_display_rows(catalog, row_height);
            return;
        }
        let Some(Some(tf)) = compiled_cols.get(col_nr) else {
            return;
        };
        let keyed: Vec<(TrackId, String)> = if self.visible_track_ids.len() >= 1500 {
            let tracks = &catalog.tracks;
            let track_index = &catalog.track_index;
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
                let mut cell_cache = catalog.cell_cache.borrow_mut();
                let mut buf = String::with_capacity(48);
                self.visible_track_ids
                    .iter()
                    .filter_map(|&tid| {
                        let t = catalog.get(tid)?;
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
        self.rebuild_display_rows(catalog, row_height);
    }

    pub(crate) fn reorder_tab(&mut self, from: usize, to: usize) {
        reorder_tab_with_active(&mut self.playlists, &mut self.active_idx, from, to);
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

    pub(crate) fn sort_manual_playlist(
        &mut self,
        idx: usize,
        field: PlaylistSortField,
        random_seed: &mut u64,
        catalog: &LibraryCatalog,
    ) -> bool {
        let Some(pl) = self.playlists.get(idx) else {
            return false;
        };
        if pl.auto_query.is_some() || pl.tracks.len() < 2 {
            return false;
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
                *random_seed = mix_seed(*random_seed ^ (idx as u64 + 1));
                crate::playback_order::fisher_yates(&mut new_tracks, *random_seed);
            }
            PlaylistSortField::Artist | PlaylistSortField::Album | PlaylistSortField::Title => {
                let mut keyed: Vec<(TrackId, String, String, u32)> = new_tracks
                    .iter()
                    .map(|&tid| {
                        let (k1, k2, trk) = catalog
                            .get(tid)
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
                keyed.sort_by(|a, b| {
                    a.1.cmp(&b.1)
                        .then_with(|| a.2.cmp(&b.2))
                        .then_with(|| a.3.cmp(&b.3))
                });
                new_tracks = keyed.into_iter().map(|(id, _, _, _)| id).collect();
            }
        }
        if let Some(pl) = self.playlists.get_mut(idx) {
            pl.tracks = new_tracks;
            true
        } else {
            false
        }
    }

    pub(crate) fn undo(&mut self) -> Option<usize> {
        let snap = self.undo_stack.pop()?;
        let pl = self.playlists.get_mut(snap.playlist_idx)?;
        self.redo_stack.push(PlaylistSnapshot {
            playlist_idx: snap.playlist_idx,
            tracks: std::mem::replace(&mut pl.tracks, snap.tracks),
        });
        self.active_idx = snap.playlist_idx;
        self.clear_selection();
        Some(snap.playlist_idx)
    }

    pub(crate) fn redo(&mut self) -> Option<usize> {
        let snap = self.redo_stack.pop()?;
        let pl = self.playlists.get_mut(snap.playlist_idx)?;
        self.undo_stack.push(PlaylistSnapshot {
            playlist_idx: snap.playlist_idx,
            tracks: std::mem::replace(&mut pl.tracks, snap.tracks),
        });
        self.active_idx = snap.playlist_idx;
        self.clear_selection();
        Some(snap.playlist_idx)
    }

    pub(crate) fn remove_selected(&mut self, facets: &FacetState) -> Option<usize> {
        if self.selected_rows.is_empty() || !self.can_remove_from_active(facets) {
            return None;
        }
        let remove_ids: BTreeSet<TrackId> = self
            .selected_rows
            .iter()
            .filter_map(|&r| self.visible_track_ids.get(r).copied())
            .collect();
        self.push_undo_snapshot_for(self.active_idx);
        let pl = self.playlists.get_mut(self.active_idx)?;
        pl.tracks.retain(|id| !remove_ids.contains(id));
        self.clear_selection();
        Some(self.active_idx)
    }

    pub(crate) fn clear_active(&mut self, facets: &FacetState) -> Option<usize> {
        if !self.can_remove_from_active(facets) {
            return None;
        }
        let has_tracks = self
            .playlists
            .get(self.active_idx)
            .is_some_and(|pl| !pl.tracks.is_empty());
        if !has_tracks {
            return None;
        }
        self.push_undo_snapshot_for(self.active_idx);
        let pl = self.playlists.get_mut(self.active_idx)?;
        pl.tracks.clear();
        self.clear_selection();
        Some(self.active_idx)
    }

    pub(crate) fn remove_duplicates(
        &mut self,
        facets: &FacetState,
        catalog: &LibraryCatalog,
    ) -> Option<(usize, usize)> {
        if !self.can_remove_from_active(facets) {
            return None;
        }
        let pl_tracks = &self.playlists.get(self.active_idx)?.tracks;
        if pl_tracks.len() < 2 {
            return None;
        }
        let mut seen_paths: HashSet<(std::path::PathBuf, Option<u32>)> =
            HashSet::with_capacity(pl_tracks.len());
        let mut seen_ids: HashSet<TrackId> = HashSet::new();
        let mut deduped = Vec::with_capacity(pl_tracks.len());
        for &tid in pl_tracks {
            let unique = if let Some(t) = catalog.get(tid) {
                seen_paths.insert((t.path.clone(), t.subsong_index))
            } else {
                seen_ids.insert(tid)
            };
            if unique {
                deduped.push(tid);
            }
        }
        let removed = pl_tracks.len().saturating_sub(deduped.len());
        if removed == 0 {
            return None;
        }
        self.push_undo_snapshot_for(self.active_idx);
        let pl = self.playlists.get_mut(self.active_idx)?;
        pl.tracks = deduped;
        self.clear_selection();
        Some((self.active_idx, removed))
    }

    pub(crate) fn remove_dead_items(
        &mut self,
        facets: &FacetState,
        catalog: &LibraryCatalog,
    ) -> Option<(usize, usize)> {
        if !self.can_remove_from_active(facets) {
            return None;
        }
        let pl_tracks = &self.playlists.get(self.active_idx)?.tracks;
        if pl_tracks.is_empty() {
            return None;
        }
        let filtered: Vec<TrackId> = pl_tracks
            .iter()
            .copied()
            .filter(|&tid| {
                catalog
                    .get(tid)
                    .is_some_and(|t| t.is_stream() || t.path.exists())
            })
            .collect();
        let removed = pl_tracks.len().saturating_sub(filtered.len());
        if removed == 0 {
            return None;
        }
        self.push_undo_snapshot_for(self.active_idx);
        let pl = self.playlists.get_mut(self.active_idx)?;
        pl.tracks = filtered;
        self.clear_selection();
        Some((self.active_idx, removed))
    }

    pub(crate) fn move_selected_rows(
        &mut self,
        delta: isize,
        facets: &FacetState,
    ) -> Option<usize> {
        if !self.manual_reorder_allowed(facets) {
            return None;
        }
        let mut sel = (*self.selected_rows).clone();
        if sel.is_empty()
            && let Some(r) = self.primary_row
        {
            sel.insert(r);
        }
        self.push_undo_snapshot_for(self.active_idx);
        self.materialize_sort_if_active(self.active_idx);
        let Some(pl) = self.playlists.get_mut(self.active_idx) else {
            self.undo_stack.pop();
            return None;
        };
        let Some(new_sel) = reorder_selected_indices(&mut pl.tracks, &sel, delta) else {
            self.undo_stack.pop();
            return None;
        };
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
        Some(self.active_idx)
    }

    pub(crate) fn drag_drop_reorder(
        &mut self,
        from: usize,
        to: usize,
        facets: &FacetState,
    ) -> Option<usize> {
        if !self.manual_reorder_allowed(facets) {
            return None;
        }
        self.push_undo_snapshot_for(self.active_idx);
        self.materialize_sort_if_active(self.active_idx);
        let Some(pl) = self.playlists.get_mut(self.active_idx) else {
            self.undo_stack.pop();
            return None;
        };
        let Some(new_sel) = reorder_manual_selection(&mut pl.tracks, &self.selected_rows, from, to)
        else {
            self.undo_stack.pop();
            return None;
        };
        self.primary_row = new_sel.iter().next().copied();
        self.selection_anchor = None;
        self.selected_rows.replace(new_sel);
        Some(self.active_idx)
    }

    pub(crate) fn selected_total_duration_ms(&self, catalog: &LibraryCatalog) -> u64 {
        let sel_rev = self.selected_rows.rev();
        let meta_rev = catalog.metadata_rev();
        let (cached_sel, cached_meta, cached_ms) = self.sel_duration_cache.get();
        if cached_sel == sel_rev && cached_meta == meta_rev && meta_rev != 0 {
            return cached_ms;
        }
        let sum: u64 = self
            .selected_rows
            .iter()
            .filter_map(|&r| self.visible_track_ids.get(r).copied())
            .filter_map(|tid| catalog.get(tid))
            .map(Track::effective_duration_ms)
            .sum();
        self.sel_duration_cache.set((sel_rev, meta_rev, sum));
        sum
    }

    pub(crate) fn selected_playlist_track_ids(&self, catalog: &LibraryCatalog) -> Vec<TrackId> {
        self.selected_rows
            .iter()
            .filter_map(|&r| self.visible_track_ids.get(r).copied())
            .filter(|tid| catalog.contains(*tid))
            .collect()
    }

    pub(crate) fn selected_playlist_tracks(&self, catalog: &LibraryCatalog) -> Vec<Track> {
        self.selected_rows
            .iter()
            .filter_map(|&r| self.visible_track_ids.get(r).copied())
            .filter_map(|tid| catalog.get(tid).cloned())
            .collect()
    }

    /// Returns the lowest unused `"Playlist N"` (`N >= 1`) across existing playlists.
    pub(crate) fn next_default_playlist_name(&self) -> String {
        for n in 1.. {
            let candidate = format!("Playlist {n}");
            if !self
                .playlists
                .iter()
                .any(|pl| pl.name.trim().eq_ignore_ascii_case(&candidate))
            {
                return candidate;
            }
        }
        unreachable!()
    }
}

fn cached_autoplaylist_expr<'a>(
    cache: &'a mut HashMap<PlaylistId, (String, Option<QueryExpr>)>,
    pl_id: PlaylistId,
    pl_name: &str,
    query: &str,
) -> Option<&'a QueryExpr> {
    let needs_parse = !matches!(cache.get(&pl_id), Some((raw, _)) if raw == query);
    if needs_parse {
        let parsed = match QueryExpr::parse(query) {
            Ok(opt) => opt,
            Err(e) => {
                tracing::warn!("Invalid autoplaylist query '{}' for '{}': {e}", query, pl_name);
                None
            }
        };
        cache.insert(pl_id, (query.to_string(), parsed));
    }
    cache.get(&pl_id).and_then(|(_, expr)| expr.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facets_state::default_facet_patterns;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap};
    use std::path::PathBuf;

    fn make_track(id: i64, artist: &str, album: &str, title: &str) -> Track {
        let mut tags = TagMap::new();
        tags.set_single("ARTIST", artist);
        tags.set_single("ALBUM", album);
        tags.set_single("TITLE", title);
        Track {
            id: TrackId(id),
            path: PathBuf::from(format!("/music/{id}.flac")),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 100,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties::default(),
            replay_gain: ReplayGainInfo::default(),
            tags,
            rating: None,
            play_count: 0,
            in_library: true,
        }
    }

    #[test]
    fn workspace_filters_sorts_and_undoes_without_db_or_ui() {
        let tracks = vec![
            make_track(1, "Burial", "Untrue", "Archangel"),
            make_track(2, "Autechre", "Amber", "Foil"),
            make_track(3, "Autechre", "Amber", "Montreal"),
        ];
        let catalog = LibraryCatalog::new(tracks, vec![PathBuf::from("/music")]);
        let facets = FacetState::new(default_facet_patterns());
        let cols = ColumnSpec::defaults();
        let compiled = crate::column_spec::compile_columns(&cols);

        let pl = Playlist {
            id: PlaylistId(1),
            name: "Main".into(),
            tracks: vec![TrackId(1), TrackId(2), TrackId(3)],
            active_index: None,
            auto_query: None,
        };
        let mut ws = PlaylistWorkspace::new(vec![pl], false, BTreeSet::new());
        ws.rebuild_visible_rows(&catalog, &facets, &cols, &compiled, 22.0);
        assert_eq!(ws.visible_track_ids, vec![TrackId(1), TrackId(2), TrackId(3)]);

        // Filter by search query
        ws.search_query = "Autechre".into();
        ws.rebuild_visible_rows(&catalog, &facets, &cols, &compiled, 22.0);
        assert_eq!(ws.visible_track_ids, vec![TrackId(2), TrackId(3)]);

        // Clear filter and test remove + undo/redo
        ws.search_query.clear();
        ws.rebuild_visible_rows(&catalog, &facets, &cols, &compiled, 22.0);
        ws.select_single_row(1);
        assert_eq!(ws.remove_selected(&facets), Some(0));
        assert_eq!(ws.playlists[0].tracks, vec![TrackId(1), TrackId(3)]);
        assert_eq!(ws.undo(), Some(0));
        assert_eq!(ws.playlists[0].tracks, vec![TrackId(1), TrackId(2), TrackId(3)]);
        assert_eq!(ws.redo(), Some(0));
        assert_eq!(ws.playlists[0].tracks, vec![TrackId(1), TrackId(3)]);
    }

    #[test]
    fn workspace_refreshes_active_autoplaylist_and_marks_inactive_stale() {
        let tracks = vec![
            make_track(1, "Burial", "Untrue", "Archangel"),
            make_track(2, "Autechre", "Amber", "Foil"),
        ];
        let catalog = LibraryCatalog::new(tracks, vec![PathBuf::from("/music")]);
        let manual = Playlist {
            id: PlaylistId(1),
            name: "Manual".into(),
            tracks: vec![TrackId(1)],
            active_index: None,
            auto_query: None,
        };
        let auto = Playlist {
            id: PlaylistId(2),
            name: "Auto".into(),
            tracks: Vec::new(),
            active_index: None,
            auto_query: Some("%artist% IS Autechre".into()),
        };
        let mut ws = PlaylistWorkspace::new(vec![manual, auto], false, BTreeSet::new());
        ws.refresh_autoplaylists(&catalog);
        assert!(ws.stale_autoplaylists.contains(&PlaylistId(2)));
        assert!(ws.playlists[1].tracks.is_empty());

        ws.active_idx = 1;
        ws.ensure_autoplaylist_fresh(1, &catalog);
        assert!(!ws.stale_autoplaylists.contains(&PlaylistId(2)));
        assert_eq!(ws.playlists[1].tracks, vec![TrackId(2)]);
    }

    #[test]
    fn next_default_playlist_name_reuses_freed_lowest_number() {
        let mk = |id, name: &str| Playlist {
            id: PlaylistId(id),
            name: name.into(),
            tracks: Vec::new(),
            active_index: None,
            auto_query: None,
        };
        let mut ws = PlaylistWorkspace::new(vec![mk(2, "Playlist 2")], false, BTreeSet::new());
        assert_eq!(ws.next_default_playlist_name(), "Playlist 1");

        ws.playlists.push(mk(1, "Playlist 1"));
        assert_eq!(ws.next_default_playlist_name(), "Playlist 3");

        ws.playlists.push(mk(3, "Favorites"));
        assert_eq!(ws.next_default_playlist_name(), "Playlist 3");
    }

    #[test]
    fn clear_active_remove_duplicates_and_remove_dead_items_support_undo() {
        let dir = std::env::temp_dir().join(format!(
            "rb_pl_clean_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let live_path = dir.join("live.flac");
        std::fs::write(&live_path, b"fLaC").unwrap();

        let mut t1 = make_track(1, "Artist", "Alb", "Live");
        t1.path = live_path.clone();
        let mut t2_dup = make_track(2, "Artist", "Alb", "Live Copy");
        t2_dup.path = live_path.clone();
        let mut t3_dead = make_track(3, "Artist", "Alb", "Missing");
        t3_dead.path = dir.join("missing.flac");

        let catalog = LibraryCatalog::new(vec![t1, t2_dup, t3_dead], vec![dir.clone()]);
        let facets = FacetState::new(Vec::new());
        let pl = Playlist {
            id: PlaylistId(1),
            name: "Manual".into(),
            tracks: vec![TrackId(1), TrackId(2), TrackId(1), TrackId(3)],
            active_index: None,
            auto_query: None,
        };
        let mut ws = PlaylistWorkspace::new(vec![pl], false, BTreeSet::new());

        assert_eq!(ws.remove_duplicates(&facets, &catalog), Some((0, 2)));
        assert_eq!(ws.playlists[0].tracks, vec![TrackId(1), TrackId(3)]);

        assert_eq!(ws.remove_dead_items(&facets, &catalog), Some((0, 1)));
        assert_eq!(ws.playlists[0].tracks, vec![TrackId(1)]);

        assert_eq!(ws.clear_active(&facets), Some(0));
        assert!(ws.playlists[0].tracks.is_empty());

        assert_eq!(ws.undo(), Some(0));
        assert_eq!(ws.playlists[0].tracks, vec![TrackId(1)]);
        assert_eq!(ws.undo(), Some(0));
        assert_eq!(ws.playlists[0].tracks, vec![TrackId(1), TrackId(3)]);
        assert_eq!(ws.undo(), Some(0));
        assert_eq!(
            ws.playlists[0].tracks,
            vec![TrackId(1), TrackId(2), TrackId(1), TrackId(3)]
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
