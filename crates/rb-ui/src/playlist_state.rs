use crate::KassetteApp;
use crate::album_cards::track_matches_album_filter_with_buf;
use crate::facets_state::FacetState;
use crate::library_catalog::LibraryCatalog;
use crate::playback_order::{
    PlaylistSnapshot, mix_seed, reorder_manual_selection, reorder_selected_indices,
};
pub(crate) use crate::playlist_view::{
    PlaylistDisplayRow, PlaylistSortField, apply_range_selection, build_display_rows,
    compute_display_row_offsets, push_undo_snapshot_to, reorder_tab_with_active,
};
use crate::state::{ColumnSpec, TrackedSelection};
use eframe::egui;
use rayon::prelude::*;
use rb_core::{Playlist, PlaylistId, Track, TrackId};
use rb_titlefmt::{QueryExpr, TitleFormat};
use std::cell::Cell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;
use tracing::error;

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
        self.library_node_filter = None;
    }

    pub(crate) fn manual_reorder_allowed(&self, facets: &FacetState) -> bool {
        !self.group_by_album
            && !self.has_browse_filter()
            && !facets.has_active_filter()
            && self.sort_col.is_none()
            && self.search_query.trim().is_empty()
            && self
                .active_playlist()
                .is_some_and(|pl| pl.auto_query.is_none() && pl.tracks.len() >= 2)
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
            if let Some((art, alb_opt)) = album_filter
                && !track_matches_album_filter_with_buf(t, art, alb_opt.as_deref(), buf)
            {
                return false;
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
        let Some(pl) = self.playlist.playlists.get_mut(pl_idx) else {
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
        match self.db.save_playlist(&pl) {
            Ok(pid) => pl.id = pid,
            Err(e) => {
                error!("Failed to persist new playlist '{}': {e}", pl.name);
                self.console_log
                    .push(format!("Failed to save playlist '{}': {e}", pl.name));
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
        self.playlist.ensure_autoplaylist_fresh(self.playlist.active_idx, &self.catalog);
        if self.catalog.facets_dirty && self.facets.has_active_filter() {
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
        let compiled = crate::state::compile_columns(&cols);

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
}
