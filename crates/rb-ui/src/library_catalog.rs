use crate::album_cards::{
    AlbumCard, ArtistCard, build_album_cards, build_artist_cards, tracks_matching_album,
};
use crate::cell_cache::CellCache;
use crate::insights::{InsightRange, ListeningInsights, compute_listening_insights};
use crate::jobs::{
    BgJobMsg, spawn_rebuild_album_cards, spawn_rebuild_album_tree, spawn_rebuild_insights,
};
use crate::library_tree::{LibraryTreeNode, LibraryViewMode, build_library_tree};
use crossbeam_channel::Sender;
use rb_core::{Track, TrackId};
use rb_titlefmt::{StyledSpan, TitleFormat};
use std::borrow::Borrow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

/// Owns the in-memory track collection, lookup indices, and derived UI/library caches.
pub(crate) struct LibraryCatalog {
    pub(crate) tracks: Vec<Arc<Track>>,
    pub(crate) track_index: HashMap<TrackId, usize>,
    pub(crate) path_index: HashMap<PathBuf, TrackId>,
    pub(crate) roots: Vec<PathBuf>,
    pub(crate) metadata_rev: Cell<u64>,
    pub(crate) cached_lib_snapshot: Option<Arc<Vec<Arc<Track>>>>,
    pub(crate) cached_all_library_ids: Arc<Vec<TrackId>>,
    pub(crate) cached_library_count: usize,
    pub(crate) cached_album_tree: Arc<Vec<LibraryTreeNode>>,
    pub(crate) album_tree_dirty: bool,
    pub(crate) album_tree_building: bool,
    pub(crate) album_tree_gen: u64,
    pub(crate) cached_album_cards: Arc<Vec<AlbumCard>>,
    pub(crate) cached_artist_cards: Arc<Vec<ArtistCard>>,
    pub(crate) album_cards_dirty: bool,
    pub(crate) album_cards_building: bool,
    pub(crate) album_cards_gen: u64,
    pub(crate) cached_insights: Arc<ListeningInsights>,
    pub(crate) insights_range: InsightRange,
    pub(crate) insights_dirty: bool,
    pub(crate) insights_building: bool,
    pub(crate) insights_gen: u64,
    pub(crate) facets_dirty: bool,
    pub(crate) cell_cache: RefCell<CellCache>,
}

impl LibraryCatalog {
    pub(crate) fn new(tracks: Vec<Track>, roots: Vec<PathBuf>) -> Self {
        let mut catalog = Self {
            tracks: tracks.into_iter().map(Arc::new).collect(),
            track_index: HashMap::new(),
            path_index: HashMap::new(),
            roots,
            metadata_rev: Cell::new(1),
            cached_lib_snapshot: None,
            cached_all_library_ids: Arc::new(Vec::new()),
            cached_library_count: 0,
            cached_album_tree: Arc::new(Vec::new()),
            album_tree_dirty: true,
            album_tree_building: false,
            album_tree_gen: 1,
            cached_album_cards: Arc::new(Vec::new()),
            cached_artist_cards: Arc::new(Vec::new()),
            album_cards_dirty: true,
            album_cards_building: false,
            album_cards_gen: 1,
            cached_insights: Arc::new(ListeningInsights::default()),
            insights_range: InsightRange::AllTime,
            insights_dirty: true,
            insights_building: false,
            insights_gen: 1,
            facets_dirty: true,
            cell_cache: RefCell::new(CellCache::default()),
        };
        catalog.rebuild_track_index();
        catalog
    }

    pub(crate) fn get(&self, id: TrackId) -> Option<&Track> {
        self.track_index
            .get(&id)
            .and_then(|&idx| self.tracks.get(idx))
            .map(Borrow::borrow)
    }

    pub(crate) fn contains(&self, id: TrackId) -> bool {
        self.track_index.contains_key(&id)
    }

    pub(crate) fn metadata_rev(&self) -> u64 {
        self.metadata_rev.get()
    }

    pub(crate) fn bump_metadata_rev(&self) {
        self.metadata_rev
            .set(self.metadata_rev.get().wrapping_add(1));
    }

    pub(crate) fn replace_all(&mut self, tracks: Vec<Track>) {
        self.tracks = tracks.into_iter().map(Arc::new).collect();
        self.rebuild_track_index();
    }

    /// Inserts or replaces a single track in memory, keeping indices and caches consistent.
    /// Returns `true` if a new track entry was appended.
    pub(crate) fn upsert_track(&mut self, mut track: Track, preserve_in_library: bool) -> bool {
        let tid = track.id;
        if track.subsong_index.is_none() {
            self.path_index.insert(track.path.clone(), tid);
        }
        let added_new = if let Some(&idx) = self.track_index.get(&tid) {
            if preserve_in_library {
                track.in_library = self.tracks[idx].in_library;
            }
            self.tracks[idx] = Arc::new(track);
            false
        } else {
            let idx = self.tracks.len();
            self.tracks.push(Arc::new(track));
            self.track_index.insert(tid, idx);
            true
        };
        self.cached_lib_snapshot = None;
        self.invalidate_cell_cache_for(tid);
        added_new
    }

    pub(crate) fn refresh_library_ids(&mut self) {
        let lib_ids: Vec<TrackId> = self
            .tracks
            .iter()
            .filter(|t| t.in_library)
            .map(|t| t.id)
            .collect();
        self.cached_library_count = lib_ids.len();
        self.cached_all_library_ids = Arc::new(lib_ids);
    }

    pub(crate) fn rebuild_track_index(&mut self) {
        self.track_index.clear();
        self.path_index.clear();
        self.cached_lib_snapshot = None;
        let mut lib_ids = Vec::new();
        for (i, t) in self.tracks.iter().enumerate() {
            self.track_index.insert(t.id, i);
            if t.subsong_index.is_none() {
                self.path_index.insert(t.path.clone(), t.id);
            }
            if t.in_library {
                lib_ids.push(t.id);
            }
        }
        self.cached_library_count = lib_ids.len();
        self.cached_all_library_ids = Arc::new(lib_ids);
        self.invalidate_album_views();
        self.invalidate_facets();
        self.clear_cell_caches();
    }

    pub(crate) fn demote_outside_roots(&mut self) {
        for t in &mut self.tracks {
            if t.in_library && !self.roots.iter().any(|root| t.path.starts_with(root)) {
                Arc::make_mut(t).in_library = false;
            }
        }
    }

    pub(crate) fn library_snapshot(&mut self) -> Arc<Vec<Arc<Track>>> {
        if let Some(ref snap) = self.cached_lib_snapshot {
            return Arc::clone(snap);
        }
        let lib_tracks: Vec<Arc<Track>> = self
            .tracks
            .iter()
            .filter(|t| t.in_library)
            .map(Arc::clone)
            .collect();
        let snap = Arc::new(lib_tracks);
        self.cached_lib_snapshot = Some(Arc::clone(&snap));
        snap
    }

    pub(crate) fn invalidate_album_tree(&mut self) {
        self.cached_lib_snapshot = None;
        self.album_tree_gen = self.album_tree_gen.wrapping_add(1);
        self.album_tree_dirty = true;
        self.album_tree_building = false;
    }

    pub(crate) fn invalidate_album_cards(&mut self) {
        self.cached_lib_snapshot = None;
        self.album_cards_gen = self.album_cards_gen.wrapping_add(1);
        self.album_cards_dirty = true;
        self.album_cards_building = false;
    }

    pub(crate) fn invalidate_insights(&mut self) {
        self.cached_lib_snapshot = None;
        self.insights_gen = self.insights_gen.wrapping_add(1);
        self.insights_dirty = true;
        self.insights_building = false;
    }

    pub(crate) fn invalidate_facets(&mut self) {
        self.facets_dirty = true;
    }

    pub(crate) fn invalidate_album_views(&mut self) {
        self.invalidate_album_tree();
        self.invalidate_album_cards();
        self.invalidate_insights();
    }

    pub(crate) fn ensure_album_tree(
        &mut self,
        view_mode: LibraryViewMode,
        bg_tx: &Sender<BgJobMsg>,
    ) {
        if !self.album_tree_dirty || self.album_tree_building {
            return;
        }
        if self.tracks.len() <= 1000 {
            self.cached_album_tree =
                Arc::new(build_library_tree(&self.tracks, view_mode, &self.roots));
            self.album_tree_dirty = false;
        } else {
            self.album_tree_building = true;
            let lib_tracks = self.library_snapshot();
            spawn_rebuild_album_tree(
                self.album_tree_gen,
                lib_tracks,
                view_mode,
                self.roots.clone(),
                bg_tx.clone(),
            );
        }
    }

    pub(crate) fn ensure_album_cards(&mut self, bg_tx: &Sender<BgJobMsg>) {
        if !self.album_cards_dirty || self.album_cards_building {
            return;
        }
        if self.tracks.len() <= 1000 {
            let albums = build_album_cards(&self.tracks);
            self.cached_artist_cards = Arc::new(build_artist_cards(&albums));
            self.cached_album_cards = Arc::new(albums);
            self.album_cards_dirty = false;
        } else {
            self.album_cards_building = true;
            let lib_tracks = self.library_snapshot();
            spawn_rebuild_album_cards(self.album_cards_gen, lib_tracks, bg_tx.clone());
        }
    }

    pub(crate) fn ensure_insights(
        &mut self,
        db: &rb_library::LibraryDb,
        db_path: &std::path::Path,
        bg_tx: &Sender<BgJobMsg>,
    ) {
        if !self.insights_dirty || self.insights_building {
            return;
        }
        let range = self.insights_range;
        if self.tracks.len() <= 1000 {
            let now_unix = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let hist = db.summarize_play_history(range.since_unix(now_unix), 35).ok();
            let linked_ids = db.load_linked_track_ids().ok();
            self.cached_insights = Arc::new(compute_listening_insights(
                &self.tracks,
                hist.as_ref(),
                linked_ids.as_ref(),
                range,
            ));
            self.insights_dirty = false;
            self.insights_building = false;
        } else {
            self.insights_building = true;
            let lib_tracks = self.library_snapshot();
            spawn_rebuild_insights(
                self.insights_gen,
                lib_tracks,
                db_path.to_path_buf(),
                range,
                bg_tx.clone(),
            );
        }
    }

    pub(crate) fn set_insights_range(&mut self, range: InsightRange) {
        if self.insights_range != range {
            self.insights_range = range;
            self.invalidate_insights();
        }
    }

    pub(crate) fn on_album_tree_ready(
        &mut self,
        gen_id: u64,
        nodes: Arc<Vec<LibraryTreeNode>>,
    ) {
        if gen_id == self.album_tree_gen {
            self.cached_album_tree = nodes;
            self.album_tree_dirty = false;
            self.album_tree_building = false;
        }
    }

    pub(crate) fn on_album_cards_ready(&mut self, gen_id: u64, cards: Arc<Vec<AlbumCard>>) {
        if gen_id == self.album_cards_gen {
            self.cached_artist_cards = Arc::new(build_artist_cards(&cards));
            self.cached_album_cards = cards;
            self.album_cards_dirty = false;
            self.album_cards_building = false;
        }
    }

    pub(crate) fn on_insights_ready(&mut self, gen_id: u64, insights: Arc<ListeningInsights>) {
        if gen_id == self.insights_gen {
            self.cached_insights = insights;
            self.insights_dirty = false;
            self.insights_building = false;
        }
    }

    pub(crate) fn invalidate_cell_cache_for(&self, tid: TrackId) {
        self.cell_cache.borrow_mut().remove(&tid);
        self.bump_metadata_rev();
    }

    pub(crate) fn clear_cell_caches(&self) {
        self.cell_cache.borrow_mut().clear();
        self.bump_metadata_rev();
    }

    pub(crate) fn eval_track_cells(
        &self,
        track: &Track,
        compiled_cols: &[Option<TitleFormat>],
    ) -> Arc<Vec<Vec<StyledSpan>>> {
        if let Some(cached) = self.cell_cache.borrow_mut().get(&track.id) {
            return cached;
        }
        let cols = Arc::new(
            compiled_cols
                .iter()
                .map(|tf_opt| match tf_opt {
                    Some(tf) => tf.evaluate_styled(track),
                    None => Vec::new(),
                })
                .collect(),
        );
        self.cell_cache
            .borrow_mut()
            .insert(track.id, Arc::clone(&cols));
        cols
    }

    pub(crate) fn tracks_for_album_filter(&self, artist: &str, album: Option<&str>) -> Vec<TrackId> {
        tracks_matching_album(&self.tracks, artist, album)
    }

    pub(crate) fn apply_rating_in_memory(&mut self, ids: &[TrackId], rating: Option<u8>) {
        for &tid in ids {
            if let Some(&idx) = self.track_index.get(&tid) {
                Arc::make_mut(&mut self.tracks[idx]).rating = rating;
            }
            self.invalidate_cell_cache_for(tid);
        }
        self.invalidate_insights();
    }

    pub(crate) fn increment_play_count_in_memory(&mut self, tid: TrackId, now_unix: i64) {
        if let Some(&idx) = self.track_index.get(&tid) {
            let trk = Arc::make_mut(&mut self.tracks[idx]);
            trk.play_count += 1;
            trk.last_played_unix_secs = Some(now_unix);
            self.invalidate_cell_cache_for(tid);
        }
        self.invalidate_album_cards();
        self.invalidate_insights();
    }

    pub(crate) fn reset_play_count_in_memory(&mut self, ids: &[TrackId]) {
        for &tid in ids {
            if let Some(&idx) = self.track_index.get(&tid) {
                let trk = Arc::make_mut(&mut self.tracks[idx]);
                trk.play_count = 0;
                trk.last_played_unix_secs = None;
                self.invalidate_cell_cache_for(tid);
            }
        }
        self.invalidate_album_cards();
        self.invalidate_insights();
    }

    pub(crate) fn apply_stream_metadata(
        &mut self,
        track_id: TrackId,
        title: &str,
    ) -> Option<Arc<Track>> {
        let &idx = self.track_index.get(&track_id)?;
        {
            let trk = Arc::make_mut(&mut self.tracks[idx]);
            if let Some((artist, song)) = title.split_once(" - ") {
                let art = artist.trim();
                let t_str = song.trim();
                if !art.is_empty() && !t_str.is_empty() {
                    trk.tags.set_single("ARTIST", art.to_string());
                    trk.tags.set_single("TITLE", t_str.to_string());
                } else {
                    trk.tags.set_single("ARTIST", "");
                    trk.tags.set_single("TITLE", title.to_string());
                }
            } else {
                trk.tags.set_single("ARTIST", "");
                trk.tags.set_single("TITLE", title.to_string());
            }
        }
        self.invalidate_cell_cache_for(track_id);
        Some(Arc::clone(&self.tracks[idx]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap};

    fn make_track(id: i64, path: &str, in_library: bool) -> Track {
        Track {
            id: TrackId(id),
            path: PathBuf::from(path),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 100,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties::default(),
            replay_gain: ReplayGainInfo::default(),
            tags: TagMap::new(),
            rating: None,
            play_count: 0,
            in_library,
        }
    }

    #[test]
    fn upsert_track_maintains_indices_and_invalidates_cell_cache() {
        let mut cat = LibraryCatalog::new(
            vec![make_track(1, "/music/a.flac", true)],
            vec![PathBuf::from("/music")],
        );
        let rev0 = cat.metadata_rev();
        assert_eq!(cat.cached_library_count, 1);

        let added = cat.upsert_track(make_track(2, "/ext/b.flac", false), false);
        assert!(added);
        assert!(cat.contains(TrackId(2)));
        assert_eq!(cat.path_index.get(&PathBuf::from("/ext/b.flac")), Some(&TrackId(2)));
        assert!(cat.metadata_rev() > rev0);

        // Updating existing track preserves in_library when requested
        let updated_existing = cat.upsert_track(make_track(1, "/music/a.flac", false), true);
        assert!(!updated_existing);
        assert!(cat.get(TrackId(1)).unwrap().in_library);
    }

    #[test]
    fn demote_outside_roots_clears_library_flag_for_removed_roots() {
        let mut cat = LibraryCatalog::new(
            vec![
                make_track(1, "/keep/a.flac", true),
                make_track(2, "/drop/b.flac", true),
            ],
            vec![PathBuf::from("/keep")],
        );
        cat.demote_outside_roots();
        cat.rebuild_track_index();
        assert!(cat.get(TrackId(1)).unwrap().in_library);
        assert!(!cat.get(TrackId(2)).unwrap().in_library);
        assert_eq!(cat.cached_library_count, 1);
    }

    #[test]
    fn apply_stream_metadata_updates_tags_clears_stale_artist_and_invalidates_rev() {
        let stream = Track::new_stream(PathBuf::from("https://radio.example.com/live"), Some("Station"));
        let mut cat = LibraryCatalog::new(vec![stream], Vec::new());
        let tid = cat.tracks[0].id;
        let rev0 = cat.metadata_rev();

        let t1 = cat.apply_stream_metadata(tid, "Alpha Artist - Track One").unwrap();
        assert_eq!(t1.tags.get_first("ARTIST"), Some("Alpha Artist"));
        assert_eq!(t1.tags.get_first("TITLE"), Some("Track One"));
        assert!(cat.metadata_rev() > rev0);

        let rev1 = cat.metadata_rev();
        let t2 = cat.apply_stream_metadata(tid, "Live Station Jingle").unwrap();
        assert_eq!(t2.tags.get_first("ARTIST"), None);
        assert_eq!(t2.tags.get_first("TITLE"), Some("Live Station Jingle"));
        assert!(cat.metadata_rev() > rev1);
    }
}

