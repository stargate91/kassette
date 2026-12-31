use crate::SondeApp;
use crate::album_cards::GridEntityMode;
use crate::facets_state::eval_facet_values_into;
use crate::i18n::tf;
use crate::library_tree::{LibraryViewMode, resolve_tree_node};
use crate::library_views::LibraryBrowserPaneMode;
use crate::panes::library::update_grid_selection;
use rb_core::TrackId;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) const TREE_TYPEAHEAD_TIMEOUT: Duration = Duration::from_millis(1200);

#[derive(Clone, Copy)]
pub(crate) enum AlbumContextAction {
    Play,
    SendToCurrent,
    AddToCurrent,
    SendToNew,
}

fn apply_track_batch_context(
    app: &mut SondeApp,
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
            if !app.add_tracks_to_playlist_idx(app.playlist.active_idx, ids.clone(), replace) {
                app.create_playlist_with_tracks(label, ids);
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct LibraryActions {
    pub(crate) reject_library_os_drop: bool,
    pub(crate) library_view_mode: Option<LibraryViewMode>,
    pub(crate) album_filter: Option<Option<(String, Option<String>)>>,
    pub(crate) album_filter_by_track_artist: bool,
    pub(crate) library_node_filter: Option<Option<(String, Vec<TrackId>)>>,
    pub(crate) grid_album_click: Option<(usize, bool, bool)>,
    pub(crate) grid_artist_click: Option<(usize, bool, bool)>,
    pub(crate) tree_row_click: Option<(usize, bool, bool)>,
    pub(crate) select_library_node: Option<(Option<String>, Option<TrackId>)>,
    pub(crate) play_library_tracks: Option<(Vec<TrackId>, Option<TrackId>)>,
    pub(crate) album_context: Option<(AlbumContextAction, String, Option<String>)>,
    pub(crate) album_context_by_track_artist: bool,
    pub(crate) library_node_context: Option<(AlbumContextAction, String, Vec<TrackId>)>,
    pub(crate) facet_reset: bool,
    pub(crate) facet_pattern_change: Option<(usize, String)>,
    pub(crate) facet_select: Option<(usize, Option<String>)>,
    pub(crate) facet_play: Option<(usize, String)>,
}

impl LibraryActions {
    /// Applies library-browser and facet actions; returns `true` if a playlist filter rebuild
    /// already ran so `PlaylistActions` can skip a redundant pass.
    pub(crate) fn apply(self, app: &mut SondeApp) -> bool {
        if self.reject_library_os_drop {
            app.os_drop_consumed = true;
            app.log("Drop files/folders/URLs onto a Playlist (or add Library roots in Preferences -> Media Library).");
        }
        if let Some(mode) = self.library_view_mode
            && mode != app.browser.view_mode
        {
            app.browser.view_mode = mode;
            app.browser.clear_tree_typeahead();
            app.clear_library_browse_filters();
            app.views.album_tree.invalidate();
            app.rebuild_visible_rows();
        }
        let mut filter_rebuilt = false;
        if let Some((vis_idx, ctrl, shift)) = self.grid_album_click {
            apply_grid_album_click(app, vis_idx, ctrl, shift);
            filter_rebuilt = true;
        } else if let Some((vis_idx, ctrl, shift)) = self.grid_artist_click {
            apply_grid_artist_click(app, vis_idx, ctrl, shift);
            filter_rebuilt = true;
        } else if let Some((flat_idx, ctrl, shift)) = self.tree_row_click {
            apply_tree_row_click(app, flat_idx, ctrl, shift);
        } else if let Some(filter) = self.album_filter {
            if filter.is_some() {
                app.clear_library_browse_filters();
            } else {
                app.browser.clear_grid_selection();
            }
            app.playlist.album_filter = filter;
            app.playlist.album_filter_by_track_artist =
                self.album_filter_by_track_artist && app.playlist.album_filter.is_some();
            app.playlist.pending_filter_at = None;
            app.rebuild_visible_rows();
            filter_rebuilt = true;
        } else if let Some(node_filter) = self.library_node_filter {
            if node_filter.is_some() {
                app.clear_library_browse_filters();
            } else {
                app.browser.clear_grid_selection();
            }
            app.playlist.library_node_filter = node_filter.map(|(lbl, ids)| {
                (
                    lbl,
                    Arc::new(ids.into_iter().collect::<HashSet<_>>()),
                )
            });
            app.playlist.pending_filter_at = None;
            app.rebuild_visible_rows();
            filter_rebuilt = true;
        }
        if let Some((key, tid)) = self.select_library_node {
            app.browser.clear_tree_selection();
            app.browser.selected_key = key.clone();
            if let Some(k) = key {
                app.browser.selected_keys.insert(k.clone());
                app.browser.tree_anchor = Some(k.clone());
                app.browser.tree_cursor_key = Some(k);
            }
            app.browser.selected_track_id = tid;
            if let Some(id) = tid {
                app.browser.selected_tree_track_ids.push(id);
            }
            app.clear_playlist_selection();
            if !app.tag_draft.as_ref().is_some_and(|d| d.dirty) {
                app.tag_draft = None;
            }
        }
        if let Some((ids, start_tid)) = self.play_library_tracks {
            app.play_library_tracks(&ids, start_tid);
        }
        if let Some((kind, artist, album)) = self.album_context {
            let ids = if self.album_context_by_track_artist && album.is_none() {
                app.catalog.tracks_for_track_artist(&artist)
            } else {
                app.catalog.tracks_for_album_filter(&artist, album.as_deref())
            };
            let label = match &album {
                Some(alb) => format!("{artist} - {alb}"),
                None => artist,
            };
            apply_track_batch_context(app, kind, label, ids);
        }
        if let Some((kind, label, ids)) = self.library_node_context {
            apply_track_batch_context(app, kind, label, ids);
        }
        if self.facet_reset {
            app.facets.selected.fill(None);
            app.facets.matching_ids = None;
            app.trigger_facets_rebuild();
            app.rebuild_visible_rows();
        }
        if let Some((col_idx, pat)) = self.facet_pattern_change
            && col_idx < app.facets.patterns.len()
        {
            app.facets.patterns[col_idx] = pat;
            app.facets.selected[col_idx..].fill(None);
            app.facets.recompile();
            if app.trigger_facets_rebuild() {
                app.rebuild_visible_rows();
            }
        }
        if let Some((col_idx, val_opt)) = self.facet_select
            && col_idx < app.facets.selected.len()
        {
            if val_opt.is_some() {
                app.playlist.clear_browse_filters();
                app.browser.clear_grid_selection();
            }
            app.facets.selected[col_idx] = val_opt;
            app.facets.selected[(col_idx + 1)..].fill(None);
            if app.trigger_facets_rebuild() {
                app.rebuild_visible_rows();
            }
        }
        if let Some((col_idx, val)) = self.facet_play
            && col_idx < app.facets.selected.len()
        {
            app.playlist.clear_browse_filters();
            app.browser.clear_grid_selection();
            app.facets.selected[col_idx] = Some(val.clone());
            app.facets.selected[(col_idx + 1)..].fill(None);
            app.trigger_facets_rebuild();
            if let Some(Some(tf)) = app.facets.compiled.get(col_idx) {
                let pat = app
                    .facets
                    .patterns
                    .get(col_idx)
                    .map(String::as_str)
                    .unwrap_or("");
                let mut vals = Vec::with_capacity(4);
                let mut scratch = String::with_capacity(64);
                let ids: Vec<TrackId> = app
                    .catalog
                    .tracks
                    .iter()
                    .filter(|t| {
                        if !t.in_library || !app.facets.matches_track(t, col_idx) {
                            return false;
                        }
                        eval_facet_values_into(pat, tf, t, &mut vals, &mut scratch);
                        vals.iter().any(|v| v == &val)
                    })
                    .map(|t| t.id)
                    .collect();
                app.rebuild_visible_rows();
                app.play_library_tracks(&ids, None);
            }
        }
        filter_rebuilt
    }
}

fn clear_facets_if_active(app: &mut SondeApp) {
    if app.facets.has_active_filter() {
        app.facets.selected.fill(None);
        app.facets.matching_ids = None;
        app.trigger_facets_rebuild();
    }
}

fn apply_grid_album_click(app: &mut SondeApp, vis_idx: usize, ctrl: bool, shift: bool) {
    if app.browser.selected_albums.is_empty()
        && let Some((a, Some(alb))) = app.playlist.album_filter.as_ref()
    {
        let key = (a.to_ascii_lowercase(), alb.to_ascii_lowercase());
        app.browser.selected_albums.insert(key.clone());
        app.browser.album_anchor = Some(key);
    }
    app.browser.selected_artists.clear();
    app.browser.artist_anchor = None;

    let cards = Arc::clone(&app.views.album_cards.data);
    let indices = Arc::clone(&app.browser.album_grid_cache.indices);
    update_grid_selection(
        &mut app.browser.selected_albums,
        &mut app.browser.album_anchor,
        &indices,
        vis_idx,
        |ci| (cards[ci].artist_lower.clone(), cards[ci].album_lower.clone()),
        ctrl,
        shift,
    );

    clear_facets_if_active(app);
    sync_grid_album_filter(app, &cards);
}

fn sync_grid_album_filter(app: &mut SondeApp, cards: &[crate::album_cards::AlbumCard]) {
    match app.browser.selected_albums.len() {
        0 => {
            app.playlist.clear_browse_filters();
        }
        1 => {
            let only = app.browser.selected_albums.iter().next().cloned();
            if let Some((art_l, alb_l)) = only
                && let Some(card) = cards
                    .iter()
                    .find(|c| c.artist_lower == art_l && c.album_lower == alb_l)
            {
                app.playlist.album_filter = Some((card.artist.clone(), Some(card.album.clone())));
                app.playlist.album_filter_by_track_artist = false;
                app.playlist.library_node_filter = None;
            } else {
                app.playlist.clear_browse_filters();
                app.browser.clear_grid_selection();
            }
        }
        count => {
            let mut ids = HashSet::new();
            for card in cards.iter() {
                if app
                    .browser
                    .selected_albums
                    .contains(&(card.artist_lower.clone(), card.album_lower.clone()))
                {
                    ids.extend(card.track_ids.iter().copied());
                }
            }
            let count_s = count.to_string();
            let label = tf("library.albums_count", &[("count", &count_s)]);
            app.playlist.album_filter = None;
            app.playlist.album_filter_by_track_artist = false;
            app.playlist.library_node_filter = Some((label, Arc::new(ids)));
        }
    }
    app.playlist.pending_filter_at = None;
    app.rebuild_visible_rows();
}

fn apply_grid_artist_click(app: &mut SondeApp, vis_idx: usize, ctrl: bool, shift: bool) {
    if app.browser.selected_artists.is_empty()
        && app.playlist.album_filter_by_track_artist
        && let Some((a, None)) = app.playlist.album_filter.as_ref()
    {
        let key = a.to_ascii_lowercase();
        app.browser.selected_artists.insert(key.clone());
        app.browser.artist_anchor = Some(key);
    }
    app.browser.selected_albums.clear();
    app.browser.album_anchor = None;

    let cards = Arc::clone(&app.views.track_artist_cards);
    let indices = Arc::clone(&app.browser.artist_grid_cache.indices);
    update_grid_selection(
        &mut app.browser.selected_artists,
        &mut app.browser.artist_anchor,
        &indices,
        vis_idx,
        |ci| cards[ci].artist_lower.clone(),
        ctrl,
        shift,
    );

    clear_facets_if_active(app);
    sync_grid_artist_filter(app, &cards);
}

fn sync_grid_artist_filter(app: &mut SondeApp, cards: &[crate::album_cards::ArtistCard]) {
    match app.browser.selected_artists.len() {
        0 => {
            app.playlist.clear_browse_filters();
        }
        1 => {
            let only = app.browser.selected_artists.iter().next().cloned();
            if let Some(art_l) = only
                && let Some(card) = cards.iter().find(|c| c.artist_lower == art_l)
            {
                app.playlist.album_filter = Some((card.artist.clone(), None));
                app.playlist.album_filter_by_track_artist = true;
                app.playlist.library_node_filter = None;
            } else {
                app.playlist.clear_browse_filters();
                app.browser.clear_grid_selection();
            }
        }
        count => {
            let mut ids = HashSet::new();
            for card in cards.iter() {
                if app.browser.selected_artists.contains(&card.artist_lower) {
                    ids.extend(card.track_ids.iter().copied());
                }
            }
            let count_s = count.to_string();
            let label = tf("library.artists_count", &[("count", &count_s)]);
            app.playlist.album_filter = None;
            app.playlist.album_filter_by_track_artist = false;
            app.playlist.library_node_filter = Some((label, Arc::new(ids)));
        }
    }
    app.playlist.pending_filter_at = None;
    app.rebuild_visible_rows();
}

fn active_tree_nodes(app: &SondeApp) -> Arc<Vec<crate::library_tree::LibraryTreeNode>> {
    let q_trim = app.browser.applied_search_query.trim();
    if q_trim.is_empty() {
        Arc::clone(&app.views.album_tree.data)
    } else {
        Arc::clone(&app.browser.tree_cache.nodes)
    }
}

fn rebuild_tree_selection_tracks(
    app: &mut SondeApp,
    nodes_arc: &[crate::library_tree::LibraryTreeNode],
) {
    let mut seen = HashSet::new();
    let mut track_ids = Vec::new();
    let mut first_key: Option<String> = None;
    for flat_row in &app.browser.tree_cache.flat_rows {
        if let Some(node) = resolve_tree_node(nodes_arc, flat_row.indices.as_slice())
            && app.browser.selected_keys.contains(&node.key)
        {
            if first_key.is_none() {
                first_key = Some(node.key.clone());
            }
            if let Some(tid) = node.track_id {
                if seen.insert(tid) {
                    track_ids.push(tid);
                }
            } else {
                for &tid in node.track_ids.iter() {
                    if seen.insert(tid) {
                        track_ids.push(tid);
                    }
                }
            }
        }
    }
    app.browser.selected_key = first_key;
    app.browser.selected_track_id = track_ids.first().copied();
    app.browser.selected_tree_track_ids = track_ids;
}

fn apply_tree_row_click(app: &mut SondeApp, flat_idx: usize, ctrl: bool, shift: bool) {
    app.browser.clear_tree_typeahead();
    let nodes_arc = active_tree_nodes(app);
    let keys: Vec<String> = app
        .browser
        .tree_cache
        .flat_rows
        .iter()
        .filter_map(|r| resolve_tree_node(&nodes_arc, r.indices.as_slice()).map(|n| n.key.clone()))
        .collect();
    let Some(clicked_key) = keys.get(flat_idx).cloned() else {
        return;
    };

    if app.browser.selected_keys.is_empty()
        && let Some(prev) = app.browser.selected_key.clone()
    {
        app.browser.selected_keys.insert(prev.clone());
        if app.browser.tree_anchor.is_none() {
            app.browser.tree_anchor = Some(prev);
        }
    }

    if shift {
        let anchor_pos = app
            .browser
            .tree_anchor
            .as_ref()
            .and_then(|a| keys.iter().position(|k| k == a));
        if let Some(a_pos) = anchor_pos {
            if !ctrl {
                app.browser.selected_keys.clear();
            }
            let (lo, hi) = if a_pos <= flat_idx {
                (a_pos, flat_idx)
            } else {
                (flat_idx, a_pos)
            };
            for k in &keys[lo..=hi] {
                app.browser.selected_keys.insert(k.clone());
            }
        } else {
            if !ctrl {
                app.browser.selected_keys.clear();
            }
            app.browser.selected_keys.insert(clicked_key.clone());
            app.browser.tree_anchor = Some(clicked_key.clone());
        }
    } else if ctrl {
        if !app.browser.selected_keys.remove(&clicked_key) {
            app.browser.selected_keys.insert(clicked_key.clone());
        }
        app.browser.tree_anchor = Some(clicked_key.clone());
    } else {
        app.browser.selected_keys.clear();
        app.browser.selected_keys.insert(clicked_key.clone());
        app.browser.tree_anchor = Some(clicked_key.clone());
    }
    app.browser.tree_cursor_key = Some(clicked_key);

    rebuild_tree_selection_tracks(app, &nodes_arc);
    app.clear_playlist_selection();
    if !app.tag_draft.as_ref().is_some_and(|d| d.dirty) {
        app.tag_draft = None;
    }
}

pub(crate) fn select_all_in_library(app: &mut SondeApp) {
    match app.browser.pane_mode {
        LibraryBrowserPaneMode::Grid => match app.browser.grid_mode {
            GridEntityMode::Albums => {
                let cards = Arc::clone(&app.views.album_cards.data);
                let indices = Arc::clone(&app.browser.album_grid_cache.indices);
                if indices.is_empty() {
                    return;
                }
                app.browser.selected_artists.clear();
                app.browser.artist_anchor = None;
                app.browser.selected_albums.clear();
                for &ci in indices.iter() {
                    let c = &cards[ci];
                    app.browser
                        .selected_albums
                        .insert((c.artist_lower.clone(), c.album_lower.clone()));
                }
                app.browser.album_anchor = indices.first().map(|&ci| {
                    let c = &cards[ci];
                    (c.artist_lower.clone(), c.album_lower.clone())
                });
                clear_facets_if_active(app);
                sync_grid_album_filter(app, &cards);
            }
            GridEntityMode::Artists => {
                let cards = Arc::clone(&app.views.track_artist_cards);
                let indices = Arc::clone(&app.browser.artist_grid_cache.indices);
                if indices.is_empty() {
                    return;
                }
                app.browser.selected_albums.clear();
                app.browser.album_anchor = None;
                app.browser.selected_artists.clear();
                for &ci in indices.iter() {
                    app.browser
                        .selected_artists
                        .insert(cards[ci].artist_lower.clone());
                }
                app.browser.artist_anchor =
                    indices.first().map(|&ci| cards[ci].artist_lower.clone());
                clear_facets_if_active(app);
                sync_grid_artist_filter(app, &cards);
            }
        },
        LibraryBrowserPaneMode::Tree => {
            let nodes_arc = active_tree_nodes(app);
            if app.browser.tree_cache.flat_rows.is_empty() {
                return;
            }
            app.browser.selected_keys.clear();
            let mut first_key: Option<String> = None;
            for flat_row in &app.browser.tree_cache.flat_rows {
                if let Some(node) = resolve_tree_node(&nodes_arc, flat_row.indices.as_slice()) {
                    if first_key.is_none() {
                        first_key = Some(node.key.clone());
                    }
                    app.browser.selected_keys.insert(node.key.clone());
                }
            }
            app.browser.tree_anchor = first_key.clone();
            app.browser.tree_cursor_key = first_key;
            rebuild_tree_selection_tracks(app, &nodes_arc);
            if !app.tag_draft.as_ref().is_some_and(|d| d.dirty) {
                app.tag_draft = None;
            }
        }
        LibraryBrowserPaneMode::Facets => {}
    }
}

fn find_tree_cursor_ui_row(
    app: &SondeApp,
    nodes_arc: &[crate::library_tree::LibraryTreeNode],
) -> Option<usize> {
    if app.browser.selected_keys.is_empty()
        && app.browser.selected_key.is_none()
        && app.browser.tree_cursor_key.is_none()
    {
        return Some(0);
    }
    let target_key = app
        .browser
        .tree_cursor_key
        .as_deref()
        .or(app.browser.selected_key.as_deref())?;
    app.browser
        .tree_cache
        .flat_rows
        .iter()
        .position(|r| {
            resolve_tree_node(nodes_arc, r.indices.as_slice())
                .is_some_and(|n| n.key == target_key)
        })
        .map(|i| i + 1)
}

pub(crate) fn navigate_tree_vertical(app: &mut SondeApp, delta: isize, shift: bool) {
    app.browser.clear_tree_typeahead();
    let nodes_arc = active_tree_nodes(app);
    let total_rows = 1 + app.browser.tree_cache.flat_rows.len();
    let cur = find_tree_cursor_ui_row(app, &nodes_arc);
    let next_ui = match cur {
        Some(c) => (c as isize + delta).clamp(0, total_rows as isize - 1) as usize,
        None if delta > 0 => 0,
        None => total_rows - 1,
    };
    if next_ui == 0 {
        if !shift {
            app.browser.clear_tree_selection();
            app.clear_playlist_selection();
            app.browser.scroll_to_tree_row = Some(0);
        } else if !app.browser.tree_cache.flat_rows.is_empty() {
            apply_tree_row_click(app, 0, false, true);
            app.browser.scroll_to_tree_row = Some(1);
        }
    } else {
        let flat_idx = next_ui - 1;
        apply_tree_row_click(app, flat_idx, false, shift);
        app.browser.scroll_to_tree_row = Some(next_ui);
    }
}

pub(crate) fn navigate_tree_expand(app: &mut SondeApp, expand: bool) {
    app.browser.clear_tree_typeahead();
    let filtering = !app.browser.applied_search_query.trim().is_empty();
    let nodes_arc = active_tree_nodes(app);
    let cur = find_tree_cursor_ui_row(app, &nodes_arc);
    let Some(ui_row) = cur else {
        return;
    };
    if ui_row == 0 {
        if expand && !app.browser.tree_cache.flat_rows.is_empty() {
            apply_tree_row_click(app, 0, false, false);
            app.browser.scroll_to_tree_row = Some(1);
        }
        return;
    }
    let flat_idx = ui_row - 1;
    let Some(flat_row) = app.browser.tree_cache.flat_rows.get(flat_idx).cloned() else {
        return;
    };
    let Some(node) = resolve_tree_node(&nodes_arc, flat_row.indices.as_slice()) else {
        return;
    };
    let node_key = node.key.clone();
    let has_children = !node.children.is_empty();
    let is_open = app.browser.tree_cache.is_expanded(&node_key, filtering);

    if expand {
        if has_children {
            if !is_open {
                app.browser.tree_cache.set_expanded(node_key, true, filtering);
                let all_ids = Arc::clone(&app.catalog.cached_all_library_ids);
                app.browser.tree_cache.ensure_flat(&nodes_arc, &all_ids, filtering);
            } else if flat_idx + 1 < app.browser.tree_cache.flat_rows.len() {
                apply_tree_row_click(app, flat_idx + 1, false, false);
                app.browser.scroll_to_tree_row = Some(flat_idx + 2);
            }
        }
    } else if has_children && is_open {
        app.browser.tree_cache.set_expanded(node_key, false, filtering);
        let all_ids = Arc::clone(&app.catalog.cached_all_library_ids);
        app.browser.tree_cache.ensure_flat(&nodes_arc, &all_ids, filtering);
    } else if flat_row.depth > 0
        && let Some(parent_idx) = app.browser.tree_cache.flat_rows[..flat_idx]
            .iter()
            .rposition(|r| r.depth < flat_row.depth)
    {
        apply_tree_row_click(app, parent_idx, false, false);
        app.browser.scroll_to_tree_row = Some(1 + parent_idx);
    } else if flat_row.depth == 0 {
        app.browser.clear_tree_selection();
        app.clear_playlist_selection();
        app.browser.scroll_to_tree_row = Some(0);
    }
}

pub(crate) fn tree_typeahead_is_active(app: &SondeApp, now: Instant) -> bool {
    !app.browser.tree_typeahead.is_empty()
        && app
            .browser
            .tree_typeahead_at
            .is_some_and(|t| now.saturating_duration_since(t) <= TREE_TYPEAHEAD_TIMEOUT)
}

fn starts_with_case_insensitive(haystack: &str, needle_lower: &str) -> bool {
    if haystack.is_ascii() && needle_lower.is_ascii() {
        return haystack.len() >= needle_lower.len()
            && haystack.as_bytes()[..needle_lower.len()]
                .eq_ignore_ascii_case(needle_lower.as_bytes());
    }
    haystack.to_lowercase().starts_with(needle_lower)
}

fn find_matching_tree_row(
    nodes_arc: &[crate::library_tree::LibraryTreeNode],
    flat_rows: &[crate::library_tree::FlatLibraryRow],
    prefix_lower: &str,
    start_idx: usize,
) -> Option<usize> {
    let n = flat_rows.len();
    if n == 0 || prefix_lower.is_empty() {
        return None;
    }
    let start = start_idx % n;
    for offset in 0..n {
        let idx = (start + offset) % n;
        if let Some(node) = resolve_tree_node(nodes_arc, flat_rows[idx].indices.as_slice())
            && starts_with_case_insensitive(&node.label, prefix_lower)
        {
            return Some(idx);
        }
    }
    None
}

fn select_tree_row_by_typeahead(
    app: &mut SondeApp,
    nodes_arc: &[crate::library_tree::LibraryTreeNode],
    flat_idx: usize,
) {
    let Some(flat_row) = app.browser.tree_cache.flat_rows.get(flat_idx) else {
        return;
    };
    let Some(node) = resolve_tree_node(nodes_arc, flat_row.indices.as_slice()) else {
        return;
    };
    let key = node.key.clone();
    app.browser.selected_keys.clear();
    app.browser.selected_keys.insert(key.clone());
    app.browser.tree_anchor = Some(key.clone());
    app.browser.tree_cursor_key = Some(key);
    rebuild_tree_selection_tracks(app, nodes_arc);
    app.clear_playlist_selection();
    if !app.tag_draft.as_ref().is_some_and(|d| d.dirty) {
        app.tag_draft = None;
    }
    app.browser.scroll_to_tree_row = Some(1 + flat_idx);
}

pub(crate) fn tree_typeahead_input(app: &mut SondeApp, text: &str, now: Instant) {
    let nodes_arc = active_tree_nodes(app);
    let n = app.browser.tree_cache.flat_rows.len();
    if n == 0 {
        return;
    }

    for ch in text.chars() {
        if ch.is_control() || ch == '+' || ch == '-' {
            continue;
        }
        if !tree_typeahead_is_active(app, now) {
            app.browser.clear_tree_typeahead();
        }
        if ch == ' ' && app.browser.tree_typeahead.is_empty() {
            continue;
        }

        let ch_lower = ch.to_lowercase().to_string();
        let cur_flat = find_tree_cursor_ui_row(app, &nodes_arc).and_then(|r| r.checked_sub(1));
        let prev_empty = app.browser.tree_typeahead.is_empty();

        if prev_empty {
            let start_idx = cur_flat.map_or(0, |c| (c + 1) % n);
            if let Some(matched) = find_matching_tree_row(
                &nodes_arc,
                &app.browser.tree_cache.flat_rows,
                &ch_lower,
                start_idx,
            ) {
                app.browser.tree_typeahead = ch_lower;
                app.browser.tree_typeahead_at = Some(now);
                select_tree_row_by_typeahead(app, &nodes_arc, matched);
            }
            continue;
        }

        let mut candidate = app.browser.tree_typeahead.clone();
        candidate.push_str(&ch_lower);

        let cur_still_matches = cur_flat.is_some_and(|ci| {
            resolve_tree_node(&nodes_arc, app.browser.tree_cache.flat_rows[ci].indices.as_slice())
                .is_some_and(|node| starts_with_case_insensitive(&node.label, &candidate))
        });
        if cur_still_matches {
            app.browser.tree_typeahead = candidate;
            app.browser.tree_typeahead_at = Some(now);
            if let Some(ci) = cur_flat {
                app.browser.scroll_to_tree_row = Some(1 + ci);
            }
            continue;
        }

        let start_idx = cur_flat.map_or(0, |c| (c + 1) % n);
        if let Some(matched) = find_matching_tree_row(
            &nodes_arc,
            &app.browser.tree_cache.flat_rows,
            &candidate,
            start_idx,
        ) {
            app.browser.tree_typeahead = candidate;
            app.browser.tree_typeahead_at = Some(now);
            select_tree_row_by_typeahead(app, &nodes_arc, matched);
            continue;
        }

        // Repeated single character (e.g. 'a', 'a', 'a') cycles through matching items when no
        // multi-char prefix like "aa..." matches.
        let all_same_char = candidate.chars().all(|c| ch_lower.starts_with(c));
        if all_same_char
            && let Some(cycled) = find_matching_tree_row(
                &nodes_arc,
                &app.browser.tree_cache.flat_rows,
                &ch_lower,
                start_idx,
            )
        {
            app.browser.tree_typeahead = ch_lower;
            app.browser.tree_typeahead_at = Some(now);
            select_tree_row_by_typeahead(app, &nodes_arc, cycled);
        } else {
            app.browser.tree_typeahead_at = Some(now);
        }
    }
}

pub(crate) fn tree_typeahead_backspace(app: &mut SondeApp, now: Instant) {
    if !tree_typeahead_is_active(app, now) {
        app.browser.clear_tree_typeahead();
        return;
    }
    app.browser.tree_typeahead.pop();
    if app.browser.tree_typeahead.is_empty() {
        app.browser.tree_typeahead_at = None;
        return;
    }
    app.browser.tree_typeahead_at = Some(now);
    let nodes_arc = active_tree_nodes(app);
    let prefix = app.browser.tree_typeahead.clone();
    let cur_flat = find_tree_cursor_ui_row(app, &nodes_arc).and_then(|r| r.checked_sub(1));
    let start_idx = cur_flat.unwrap_or(0);
    if let Some(matched) = find_matching_tree_row(
        &nodes_arc,
        &app.browser.tree_cache.flat_rows,
        &prefix,
        start_idx,
    ) {
        select_tree_row_by_typeahead(app, &nodes_arc, matched);
    }
}
