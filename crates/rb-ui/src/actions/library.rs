use crate::KassetteApp;
use crate::facets_state::eval_facet_values_into;
use crate::library_tree::LibraryViewMode;
use rb_core::TrackId;

#[derive(Clone, Copy)]
pub(crate) enum AlbumContextAction {
    Play,
    SendToCurrent,
    AddToCurrent,
    SendToNew,
}

fn apply_track_batch_context(
    app: &mut KassetteApp,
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
    pub(crate) fn apply(self, app: &mut KassetteApp) -> bool {
        if self.reject_library_os_drop {
            app.os_drop_consumed = true;
            app.log("Drop folders/files onto a Playlist (or add Library roots in Preferences -> Media Library).");
        }
        if let Some(mode) = self.library_view_mode
            && mode != app.browser.view_mode
        {
            app.browser.view_mode = mode;
            app.playlist.clear_browse_filters();
            app.views.album_tree.invalidate();
            app.rebuild_visible_rows();
        }
        let mut filter_rebuilt = false;
        if let Some(filter) = self.album_filter {
            if filter.is_some() {
                app.clear_library_browse_filters();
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
            }
            app.playlist.library_node_filter = node_filter.map(|(lbl, ids)| {
                (
                    lbl,
                    std::sync::Arc::new(ids.into_iter().collect::<std::collections::HashSet<_>>()),
                )
            });
            app.playlist.pending_filter_at = None;
            app.rebuild_visible_rows();
            filter_rebuilt = true;
        }
        if let Some((key, tid)) = self.select_library_node {
            app.browser.selected_key = key;
            app.browser.selected_track_id = tid;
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
