use crate::album_cards::{
    AlbumCard, AlbumSortMode, ArtistCard, ArtistSortMode, GridEntityMode, build_album_cards,
    build_artist_cards, build_track_artist_cards,
};
use crate::jobs::{
    BgJobMsg, spawn_rebuild_album_cards, spawn_rebuild_album_tree, spawn_rebuild_insights,
};
use crate::library_catalog::LibraryCatalog;
use crate::library_tree::{
    LibraryTreeCache, LibraryTreeNode, LibraryViewMode, build_library_tree,
};
use crate::panes::library::{AlbumGridCache, ArtistGridCache};
use crossbeam_channel::Sender;
use rb_core::TrackId;
use rb_library::LibraryDb;
use rb_services::insights::{
    InsightRange, ListeningInsights, compute_listening_insights_from_db,
};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LibraryBrowserPaneMode {
    #[default]
    Tree,
    Grid,
    Facets,
}

impl LibraryBrowserPaneMode {
    pub const ALL: [Self; 3] = [Self::Tree, Self::Grid, Self::Facets];

    pub fn label(self) -> &'static str {
        match self {
            Self::Tree => crate::i18n::t("library.browser_tree"),
            Self::Grid => crate::i18n::t("library.browser_grid"),
            Self::Facets => crate::i18n::t("library.browser_facets"),
        }
    }
}

/// Owns library browser search/filter state, selection, view mode, and derived tree/grid caches.
#[derive(Default)]
pub(crate) struct LibraryBrowserState {
    pub(crate) pane_mode: LibraryBrowserPaneMode,
    pub(crate) focus_search_requested: bool,
    pub(crate) search_query: String,
    pub(crate) applied_search_query: String,
    pub(crate) pending_filter_at: Option<Instant>,
    pub(crate) selected_key: Option<String>,
    pub(crate) selected_track_id: Option<TrackId>,
    pub(crate) album_grid_cache: AlbumGridCache,
    pub(crate) artist_grid_cache: ArtistGridCache,
    pub(crate) tree_cache: LibraryTreeCache,
    pub(crate) grid_mode: GridEntityMode,
    pub(crate) album_grid_sort: AlbumSortMode,
    pub(crate) artist_grid_sort: ArtistSortMode,
    pub(crate) view_mode: LibraryViewMode,
}

impl LibraryBrowserState {
    pub(crate) fn new(
        pane_mode: LibraryBrowserPaneMode,
        grid_mode: GridEntityMode,
        album_grid_sort: AlbumSortMode,
        artist_grid_sort: ArtistSortMode,
        view_mode: LibraryViewMode,
    ) -> Self {
        Self {
            pane_mode,
            grid_mode,
            album_grid_sort,
            artist_grid_sort,
            view_mode,
            ..Self::default()
        }
    }
}

/// Generation-tracked asynchronous derived view cache.
pub(crate) struct AsyncViewSlot<T> {
    pub(crate) data: Arc<T>,
    pub(crate) dirty: bool,
    pub(crate) building: bool,
    pub(crate) gen_id: u64,
}

impl<T: Default> Default for AsyncViewSlot<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

impl<T> AsyncViewSlot<T> {
    pub(crate) fn new(initial: T) -> Self {
        Self {
            data: Arc::new(initial),
            dirty: true,
            building: false,
            gen_id: 1,
        }
    }

    pub(crate) fn invalidate(&mut self) {
        self.gen_id = self.gen_id.wrapping_add(1);
        self.dirty = true;
        self.building = false;
    }

    pub(crate) fn should_rebuild(&self) -> bool {
        self.dirty && !self.building
    }

    pub(crate) fn begin_async(&mut self) -> u64 {
        self.building = true;
        self.gen_id
    }

    pub(crate) fn finish_sync(&mut self, value: T) {
        self.data = Arc::new(value);
        self.dirty = false;
        self.building = false;
    }

    pub(crate) fn on_ready(&mut self, gen_id: u64, value: Arc<T>) -> bool {
        if gen_id == self.gen_id {
            self.data = value;
            self.dirty = false;
            self.building = false;
            true
        } else {
            false
        }
    }
}

/// Owns the asynchronous derived library views (tree, cover/artist cards, listening insights, and facet dirty flag).
#[derive(Default)]
pub(crate) struct LibraryViewCaches {
    pub(crate) album_tree: AsyncViewSlot<Vec<LibraryTreeNode>>,
    pub(crate) album_cards: AsyncViewSlot<Vec<AlbumCard>>,
    pub(crate) artist_cards: Arc<Vec<ArtistCard>>,
    pub(crate) track_artist_cards: Arc<Vec<ArtistCard>>,
    pub(crate) insights: AsyncViewSlot<ListeningInsights>,
    pub(crate) insights_range: InsightRange,
    pub(crate) facets_dirty: bool,
}

impl LibraryViewCaches {
    pub(crate) fn new() -> Self {
        Self {
            facets_dirty: true,
            ..Self::default()
        }
    }

    pub(crate) fn invalidate_album_views(&mut self) {
        self.album_tree.invalidate();
        self.album_cards.invalidate();
        self.insights.invalidate();
    }

    pub(crate) fn invalidate_play_stats(&mut self) {
        self.album_cards.invalidate();
        self.insights.invalidate();
    }

    pub(crate) fn set_insights_range(&mut self, range: InsightRange) {
        if self.insights_range != range {
            self.insights_range = range;
            self.insights.invalidate();
        }
    }

    pub(crate) fn on_album_tree_ready(&mut self, gen_id: u64, nodes: Arc<Vec<LibraryTreeNode>>) {
        self.album_tree.on_ready(gen_id, nodes);
    }

    pub(crate) fn on_album_cards_ready(
        &mut self,
        gen_id: u64,
        cards: Arc<Vec<AlbumCard>>,
        track_artists: Arc<Vec<ArtistCard>>,
    ) {
        if self.album_cards.on_ready(gen_id, Arc::clone(&cards)) {
            self.artist_cards = Arc::new(build_artist_cards(&cards));
            self.track_artist_cards = track_artists;
        }
    }

    pub(crate) fn on_insights_ready(&mut self, gen_id: u64, insights: Arc<ListeningInsights>) {
        self.insights.on_ready(gen_id, insights);
    }

    pub(crate) fn on_insights_failed(&mut self, gen_id: u64) {
        if self.insights.gen_id == gen_id {
            self.insights.building = false;
        }
    }

    pub(crate) fn ensure_album_tree(
        &mut self,
        catalog: &mut LibraryCatalog,
        view_mode: LibraryViewMode,
        bg_tx: &Sender<BgJobMsg>,
    ) {
        if !self.album_tree.should_rebuild() {
            return;
        }
        if catalog.tracks.len() <= 1000 {
            let nodes = build_library_tree(&catalog.tracks, view_mode, &catalog.roots);
            self.album_tree.finish_sync(nodes);
        } else {
            let gen_id = self.album_tree.begin_async();
            let lib_tracks = catalog.library_snapshot();
            spawn_rebuild_album_tree(
                gen_id,
                lib_tracks,
                view_mode,
                catalog.roots.clone(),
                bg_tx.clone(),
            );
        }
    }

    pub(crate) fn ensure_album_cards(
        &mut self,
        catalog: &mut LibraryCatalog,
        bg_tx: &Sender<BgJobMsg>,
    ) {
        if !self.album_cards.should_rebuild() {
            return;
        }
        if catalog.tracks.len() <= 1000 {
            let albums = build_album_cards(&catalog.tracks);
            self.artist_cards = Arc::new(build_artist_cards(&albums));
            self.track_artist_cards = Arc::new(build_track_artist_cards(&catalog.tracks));
            self.album_cards.finish_sync(albums);
        } else {
            let gen_id = self.album_cards.begin_async();
            let lib_tracks = catalog.library_snapshot();
            spawn_rebuild_album_cards(gen_id, lib_tracks, bg_tx.clone());
        }
    }

    pub(crate) fn ensure_insights(
        &mut self,
        catalog: &mut LibraryCatalog,
        db: &LibraryDb,
        db_path: &Path,
        bg_tx: &Sender<BgJobMsg>,
    ) {
        if !self.insights.should_rebuild() {
            return;
        }
        let range = self.insights_range;
        if catalog.tracks.len() <= 1000 {
            let insights = compute_listening_insights_from_db(&catalog.tracks, db, range);
            self.insights.finish_sync(insights);
        } else {
            let gen_id = self.insights.begin_async();
            let lib_tracks = catalog.library_snapshot();
            spawn_rebuild_insights(
                gen_id,
                lib_tracks,
                db_path.to_path_buf(),
                range,
                bg_tx.clone(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn async_view_slot_ignores_stale_generation_and_clears_flags() {
        let mut slot = AsyncViewSlot::new(vec![1_u32, 2]);
        assert!(slot.should_rebuild());
        let g1 = slot.begin_async();
        assert!(!slot.should_rebuild());

        slot.invalidate();
        assert!(slot.should_rebuild());
        let g2 = slot.begin_async();
        assert_ne!(g1, g2);

        // Stale g1 result must be ignored
        assert!(!slot.on_ready(g1, Arc::new(vec![99])));
        assert!(slot.dirty);
        assert!(slot.building);
        assert_eq!(slot.data.as_slice(), &[1, 2]);

        // Matching g2 result updates data and marks clean
        assert!(slot.on_ready(g2, Arc::new(vec![3, 4, 5])));
        assert!(!slot.dirty);
        assert!(!slot.building);
        assert_eq!(slot.data.as_slice(), &[3, 4, 5]);
    }
}

