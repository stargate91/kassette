mod filter_sort;
mod mutations;

use crate::cell_cache::TrackedSelection;
use crate::column_spec::ColumnSpec;
use crate::facets_state::FacetState;
use crate::library_catalog::LibraryCatalog;
use crate::playback_order::{
    PlaylistSnapshot, reorder_manual_selection, reorder_selected_indices,
};
pub(crate) use crate::playlist_view::{
    PlaylistDisplayRow, PlaylistSortField, apply_range_selection, build_display_rows,
    compute_display_row_offsets, push_undo_snapshot_to, reorder_tab_with_active,
};
use eframe::egui;
use filter_sort::{
    PlaylistQueryCache, TrackFilterCriteria, filter_library_tracks, filter_playlist_tracks,
    has_active_facet_filter, sort_visible_track_ids,
};
use mutations::{deduplicate_track_ids, retain_live_track_ids, sort_tracks_by_field};
use rb_core::{Playlist, Track, TrackId};
use rb_titlefmt::TitleFormat;
use std::cell::Cell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

/// Opaque snapshot of playlist selection keyed by `(TrackId, occurrence)` for sort preservation.
pub(crate) struct SelectionSnapshot {
    selected: Vec<(TrackId, usize)>,
    primary: Option<(TrackId, usize)>,
    anchor: Option<(TrackId, usize)>,
}

/// Owns playlist tabs, visible/filtered/sorted track rows, selection, undo history, and grouping state.
pub(crate) struct PlaylistWorkspace {
    pub(crate) playlists: Vec<Playlist>,
    pub(crate) active_idx: usize,
    pub(crate) visible_track_ids: Vec<TrackId>,
    pub(crate) clipboard_tracks: Vec<TrackId>,
    pub(crate) pending_os_clipboard_text: Option<String>,

    pub(crate) selected_rows: TrackedSelection,
    pub(crate) primary_row: Option<usize>,
    pub(crate) selection_anchor: Option<usize>,
    pub(crate) sel_duration_cache: Cell<(u64, u64, u64)>,
    query_cache: PlaylistQueryCache,
    pub(crate) undo_stack: Vec<PlaylistSnapshot>,
    pub(crate) redo_stack: Vec<PlaylistSnapshot>,

    pub(crate) sort_col: Option<(usize, bool)>,
    pub(crate) scroll_to_row: Option<(usize, Option<egui::Align>)>,
    pub(crate) dragging_row: Option<usize>,
    pub(crate) dragging_tab: Option<usize>,
    pub(crate) renaming_tab: Option<(usize, String, bool)>,
    pub(crate) dragging_col: Option<usize>,
    pub(crate) search_query: String,
    pub(crate) search_query_error: Option<String>,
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
            clipboard_tracks: Vec::new(),
            pending_os_clipboard_text: None,
            selected_rows: TrackedSelection::default(),
            primary_row: None,
            selection_anchor: None,
            sel_duration_cache: Cell::new((0, 0, 0)),
            query_cache: PlaylistQueryCache::default(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            sort_col: None,
            scroll_to_row: None,
            dragging_row: None,
            dragging_tab: None,
            renaming_tab: None,
            dragging_col: None,
            search_query: String::new(),
            search_query_error: None,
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
            && !has_active_facet_filter(facets)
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
        let Some(pl) = self.playlists.get_mut(pl_idx) else {
            return false;
        };
        if slots.len() != vis.len() || slots.iter().any(|&s| s >= pl.tracks.len()) {
            tracing::warn!(
                "Cannot materialize sorted playlist view: slot count {} != visible count {} (tracks={})",
                slots.len(),
                vis.len(),
                pl.tracks.len()
            );
            return false;
        }
        for (&slot_idx, &tid) in slots.iter().zip(vis.iter()) {
            pl.tracks[slot_idx] = tid;
        }
        self.sort_col = None;
        true
    }

    pub(crate) fn can_remove_from_active(&self, facets: &FacetState) -> bool {
        !self.has_browse_filter()
            && !has_active_facet_filter(facets)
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

    /// Captures selected/primary/anchor rows by `(TrackId, occurrence)` so they can be
    /// re-mapped accurately after sorting (including when duplicate tracks exist).
    pub(crate) fn capture_selection_snapshot(&self) -> Option<SelectionSnapshot> {
        let len = self.visible_track_ids.len();
        let has_sel = self.selected_rows.iter().any(|&r| r < len);
        let has_primary = self.primary_row.is_some_and(|r| r < len);
        let has_anchor = self.selection_anchor.is_some_and(|r| r < len);
        if !has_sel && !has_primary && !has_anchor {
            return None;
        }
        let mut counts: HashMap<TrackId, usize> = HashMap::new();
        let mut selected = Vec::new();
        let mut primary = None;
        let mut anchor = None;
        for (row, &tid) in self.visible_track_ids.iter().enumerate() {
            let occ = counts.entry(tid).or_insert(0);
            let key = (tid, *occ);
            *occ += 1;
            if self.selected_rows.contains(&row) {
                selected.push(key);
            }
            if self.primary_row == Some(row) {
                primary = Some(key);
            }
            if self.selection_anchor == Some(row) {
                anchor = Some(key);
            }
        }
        Some(SelectionSnapshot {
            selected,
            primary,
            anchor,
        })
    }

    /// Restores selection/primary/anchor onto the current `visible_track_ids` order and scrolls
    /// the focused (or first selected) row into view centered.
    pub(crate) fn restore_selection_and_scroll(&mut self, snap: SelectionSnapshot) {
        let selected_set: HashSet<(TrackId, usize)> = snap.selected.into_iter().collect();
        let mut counts: HashMap<TrackId, usize> = HashMap::new();
        let mut new_sel = BTreeSet::new();
        let mut new_primary = None;
        let mut new_anchor = None;
        for (row, &tid) in self.visible_track_ids.iter().enumerate() {
            let occ = counts.entry(tid).or_insert(0);
            let key = (tid, *occ);
            *occ += 1;
            if selected_set.contains(&key) {
                new_sel.insert(row);
            }
            if snap.primary == Some(key) {
                new_primary = Some(row);
            }
            if snap.anchor == Some(key) {
                new_anchor = Some(row);
            }
        }
        self.selected_rows.replace(new_sel);
        self.primary_row = new_primary;
        self.selection_anchor = new_anchor;
        if let Some(target) = self
            .primary_row
            .or_else(|| self.selected_rows.iter().next().copied())
        {
            self.scroll_to_row = Some((target, Some(egui::Align::Center)));
        }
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
        self.query_cache.mark_all_stale(&self.playlists);
    }

    pub(crate) fn has_stale_active_autoplaylist(&self) -> bool {
        self.active_playlist()
            .is_some_and(|pl| pl.auto_query.is_some() && self.query_cache.is_stale(pl.id))
    }

    pub(crate) fn refresh_autoplaylists(&mut self, catalog: &LibraryCatalog) {
        self.query_cache
            .refresh_all(&mut self.playlists, self.active_idx, catalog);
    }

    pub(crate) fn ensure_autoplaylist_fresh(&mut self, pl_idx: usize, catalog: &LibraryCatalog) {
        self.query_cache
            .ensure_fresh(&mut self.playlists, pl_idx, catalog);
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
        let browsing_library = self.has_browse_filter() || has_active_facet_filter(facets);
        let node_filter_set = self
            .library_node_filter
            .as_ref()
            .map(|(_, ids)| ids.as_ref());
        let query = match self.query_cache.parse_search_query(&self.search_query) {
            Ok(q) => {
                self.search_query_error = None;
                q
            }
            Err(err) => {
                self.search_query_error = Some(err);
                self.visible_track_ids.clear();
                self.display_rows.clear();
                self.display_row_offsets.clear();
                catalog.bump_metadata_rev();
                return;
            }
        };
        let criteria = TrackFilterCriteria {
            node_filter_set,
            facet_allow: facets.matching_ids.as_ref(),
            album_filter: self.album_filter.as_ref(),
            by_track_artist: self.album_filter_by_track_artist,
            query,
        };

        if browsing_library {
            self.visible_track_ids = filter_library_tracks(catalog, &criteria);
        } else {
            let Some(pl) = self.playlists.get(self.active_idx) else {
                self.visible_track_ids.clear();
                catalog.bump_metadata_rev();
                return;
            };
            self.visible_track_ids = filter_playlist_tracks(&pl.tracks, catalog, &criteria);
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
        if let Some(sorted) = sort_visible_track_ids(
            &self.visible_track_ids,
            col_nr,
            asc,
            catalog,
            columns,
            compiled_cols,
        ) {
            self.visible_track_ids = sorted;
            self.rebuild_display_rows(catalog, row_height);
        }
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
        sort_tracks_by_field(&mut new_tracks, field, idx as u64 + 1, random_seed, catalog);
        if idx == self.active_idx {
            self.sort_col = None;
        }
        if let Some(pl) = self.playlists.get_mut(idx) {
            pl.tracks = new_tracks;
            true
        } else {
            false
        }
    }

    /// Sorts only the selected rows in place within the active manual playlist.
    pub(crate) fn sort_selected_in_active_playlist(
        &mut self,
        field: PlaylistSortField,
        facets: &FacetState,
        random_seed: &mut u64,
        catalog: &LibraryCatalog,
    ) -> Option<usize> {
        if !self.can_remove_from_active(facets) {
            return None;
        }
        let valid_rows: BTreeSet<usize> = self
            .selected_rows
            .iter()
            .copied()
            .filter(|&r| r < self.visible_track_ids.len())
            .collect();
        if valid_rows.len() < 2 {
            return None;
        }
        let slots = self.visible_slot_indices(self.active_idx);
        if slots.len() != self.visible_track_ids.len() {
            return None;
        }
        let mut selected_slots: Vec<usize> = valid_rows
            .iter()
            .filter_map(|&r| slots.get(r).copied())
            .collect();
        selected_slots.sort_unstable();
        if selected_slots.len() < 2 {
            return None;
        }
        self.push_undo_snapshot_for(self.active_idx);
        self.materialize_sort_if_active(self.active_idx);
        let pl = self.playlists.get_mut(self.active_idx)?;
        let mut subset: Vec<TrackId> = selected_slots
            .iter()
            .filter_map(|&slot| pl.tracks.get(slot).copied())
            .collect();
        if subset.len() < 2 {
            return None;
        }
        sort_tracks_by_field(
            &mut subset,
            field,
            self.active_idx as u64 + 1,
            random_seed,
            catalog,
        );
        for (&slot, tid) in selected_slots.iter().zip(subset) {
            pl.tracks[slot] = tid;
        }
        Some(self.active_idx)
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
        let rows: Vec<usize> = self.selected_rows.iter().copied().collect();
        self.remove_rows(&rows, facets)
    }

    pub(crate) fn remove_rows(&mut self, rows: &[usize], facets: &FacetState) -> Option<usize> {
        if rows.is_empty() || !self.can_remove_from_active(facets) {
            return None;
        }
        let valid_rows: BTreeSet<usize> = rows
            .iter()
            .copied()
            .filter(|&r| r < self.visible_track_ids.len())
            .collect();
        if valid_rows.is_empty() {
            return None;
        }
        self.push_undo_snapshot_for(self.active_idx);
        if self.search_query.trim().is_empty() {
            // Materialize sort first so visual row indices align 1:1 with `pl.tracks` slots,
            // preserving any duplicate copies at unselected positions.
            self.materialize_sort_if_active(self.active_idx);
            let pl = self.playlists.get_mut(self.active_idx)?;
            let mut idx = 0_usize;
            pl.tracks.retain(|_| {
                let keep = !valid_rows.contains(&idx);
                idx += 1;
                keep
            });
        } else {
            let remove_ids: BTreeSet<TrackId> = valid_rows
                .iter()
                .filter_map(|&r| self.visible_track_ids.get(r).copied())
                .collect();
            let pl = self.playlists.get_mut(self.active_idx)?;
            pl.tracks.retain(|id| !remove_ids.contains(id));
        }
        self.clear_selection();
        Some(self.active_idx)
    }

    /// Removes everything from the active manual playlist except the currently selected rows.
    pub(crate) fn crop_selected(&mut self, facets: &FacetState) -> Option<usize> {
        if !self.can_remove_from_active(facets) {
            return None;
        }
        let valid_rows: BTreeSet<usize> = self
            .selected_rows
            .iter()
            .copied()
            .filter(|&r| r < self.visible_track_ids.len())
            .collect();
        if valid_rows.is_empty() {
            return None;
        }
        let pl_len = self.playlists.get(self.active_idx)?.tracks.len();
        let slots = self.visible_slot_indices(self.active_idx);
        if slots.len() != self.visible_track_ids.len() {
            return None;
        }
        let keep_slots: HashSet<usize> = valid_rows
            .iter()
            .filter_map(|&r| slots.get(r).copied())
            .collect();
        if keep_slots.is_empty() || keep_slots.len() >= pl_len {
            return None;
        }
        self.push_undo_snapshot_for(self.active_idx);
        self.materialize_sort_if_active(self.active_idx);
        let pl = self.playlists.get_mut(self.active_idx)?;
        let mut idx = 0_usize;
        pl.tracks.retain(|_| {
            let keep = keep_slots.contains(&idx);
            idx += 1;
            keep
        });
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
        let (deduped, removed) = deduplicate_track_ids(pl_tracks, catalog)?;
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
        let (filtered, removed) = retain_live_track_ids(pl_tracks, catalog)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facets_state::default_facet_patterns;
    use rb_core::{AudioProperties, PlaylistId, ReplayGainInfo, TagMap};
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
        assert!(ws.query_cache.is_stale(PlaylistId(2)));
        assert!(ws.playlists[1].tracks.is_empty());

        ws.active_idx = 1;
        ws.ensure_autoplaylist_fresh(1, &catalog);
        assert!(!ws.query_cache.is_stale(PlaylistId(2)));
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

    #[test]
    fn crop_selected_and_selection_sort_support_undo_and_filters() {
        let mut t1 = make_track(1, "Zebra", "Alb B", "Track B");
        t1.path = PathBuf::from("C:/music/c_track.flac");
        t1.tags.set_single("TRACKNUMBER", "10");

        let mut t2 = make_track(2, "Alpha", "Alb A", "Track A");
        t2.path = PathBuf::from("C:/music/a_track.flac");
        t2.tags.set_single("TRACKNUMBER", "2");

        let mut t3 = make_track(3, "Mid", "Alb C", "Track C");
        t3.path = PathBuf::from("C:/music/b_track.flac");
        t3.tags.set_single("TRACKNUMBER", "1");

        let mut t4 = make_track(4, "KeepOutside", "Alb D", "Other");
        t4.path = PathBuf::from("C:/music/d_track.flac");

        let catalog = LibraryCatalog::new(vec![t1, t2, t3, t4], Vec::new());
        let facets = FacetState::new(Vec::new());
        let pl = Playlist {
            id: PlaylistId(1),
            name: "Manual".into(),
            tracks: vec![TrackId(4), TrackId(1), TrackId(2), TrackId(3)],
            active_index: None,
            auto_query: None,
        };
        let mut ws = PlaylistWorkspace::new(vec![pl], false, BTreeSet::new());
        let mut seed = 42_u64;
        ws.visible_track_ids = vec![TrackId(4), TrackId(1), TrackId(2), TrackId(3)];

        // Select rows 1, 2, 3 (leaving row 0 = TrackId(4) untouched in slot 0).
        ws.selected_rows.replace([1, 2, 3].into_iter().collect());
        assert_eq!(
            ws.sort_selected_in_active_playlist(
                PlaylistSortField::TrackNumber,
                &facets,
                &mut seed,
                &catalog
            ),
            Some(0)
        );
        assert_eq!(
            ws.playlists[0].tracks,
            vec![TrackId(4), TrackId(3), TrackId(2), TrackId(1)]
        );

        // Reverse only selected slots 1..=3.
        assert_eq!(
            ws.sort_selected_in_active_playlist(
                PlaylistSortField::Reverse,
                &facets,
                &mut seed,
                &catalog
            ),
            Some(0)
        );
        assert_eq!(
            ws.playlists[0].tracks,
            vec![TrackId(4), TrackId(1), TrackId(2), TrackId(3)]
        );

        // Sort selected by file path.
        assert_eq!(
            ws.sort_selected_in_active_playlist(
                PlaylistSortField::FilePath,
                &facets,
                &mut seed,
                &catalog
            ),
            Some(0)
        );
        assert_eq!(
            ws.playlists[0].tracks,
            vec![TrackId(4), TrackId(2), TrackId(3), TrackId(1)]
        );

        // Crop while filtered: keep only row 0 and 2 of filtered visible tracks.
        ws.visible_track_ids = vec![TrackId(2), TrackId(3), TrackId(1)];
        ws.selected_rows.replace([0, 2].into_iter().collect());
        assert_eq!(ws.crop_selected(&facets), Some(0));
        assert_eq!(ws.playlists[0].tracks, vec![TrackId(2), TrackId(1)]);

        // Undo restores pre-crop state.
        assert_eq!(ws.undo(), Some(0));
        assert_eq!(
            ws.playlists[0].tracks,
            vec![TrackId(4), TrackId(2), TrackId(3), TrackId(1)]
        );
    }

    #[test]
    fn selection_snapshot_tracks_duplicates_and_scrolls_to_primary() {
        let mut ws = PlaylistWorkspace::new(Vec::new(), false, BTreeSet::new());
        assert!(ws.capture_selection_snapshot().is_none());

        ws.visible_track_ids = vec![TrackId(1), TrackId(2), TrackId(1), TrackId(3), TrackId(1)];
        ws.selected_rows.replace([2, 3].into_iter().collect());
        ws.primary_row = Some(2);
        ws.selection_anchor = Some(3);

        let snap = ws.capture_selection_snapshot().expect("snapshot expected");
        // Reorder so occurrences of TrackId(1) move to indices 0, 2, 4 and TrackId(3) to 1.
        ws.visible_track_ids = vec![TrackId(1), TrackId(3), TrackId(1), TrackId(2), TrackId(1)];
        ws.restore_selection_and_scroll(snap);

        assert_eq!(
            ws.selected_rows.iter().copied().collect::<Vec<_>>(),
            vec![1, 2]
        );
        assert_eq!(ws.primary_row, Some(2));
        assert_eq!(ws.selection_anchor, Some(1));
        assert_eq!(ws.scroll_to_row, Some((2, Some(egui::Align::Center))));
    }
}

