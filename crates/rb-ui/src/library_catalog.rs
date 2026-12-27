use crate::cell_cache::CellCache;
use rb_core::{TagMap, Track, TrackId};
use rb_titlefmt::{StyledSpan, TitleFormat};
use std::borrow::Borrow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

/// Owns the in-memory track collection, lookup indices, and cell evaluation cache.
pub(crate) struct LibraryCatalog {
    pub(crate) tracks: Vec<Arc<Track>>,
    pub(crate) track_index: HashMap<TrackId, usize>,
    pub(crate) path_index: HashMap<PathBuf, TrackId>,
    pub(crate) roots: Vec<PathBuf>,
    pub(crate) metadata_rev: Cell<u64>,
    pub(crate) cached_lib_snapshot: Option<Arc<Vec<Arc<Track>>>>,
    pub(crate) cached_all_library_ids: Arc<Vec<TrackId>>,
    pub(crate) cached_library_count: usize,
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
        self.clear_cell_caches();
    }

    pub(crate) fn demote_outside_roots(&mut self) {
        for t in &mut self.tracks {
            if t.in_library && !self.roots.iter().any(|root| t.path.starts_with(root)) {
                Arc::make_mut(t).in_library = false;
            }
        }
    }

    pub(crate) fn demote_track_ids(&mut self, ids: &[TrackId]) -> usize {
        let mut demoted = 0_usize;
        for &tid in ids {
            if let Some(&idx) = self.track_index.get(&tid)
                && self.tracks[idx].in_library
            {
                Arc::make_mut(&mut self.tracks[idx]).in_library = false;
                self.invalidate_cell_cache_for(tid);
                demoted += 1;
            }
        }
        if demoted > 0 {
            self.cached_lib_snapshot = None;
        }
        demoted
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

    pub(crate) fn tracks_for_track_artist(&self, artist: &str) -> Vec<TrackId> {
        tracks_matching_track_artist(&self.tracks, artist)
    }

    pub(crate) fn apply_rating_in_memory(&mut self, ids: &[TrackId], rating: Option<u8>) {
        let tag_val = rating.map(|r| r.to_string()).unwrap_or_default();
        for &tid in ids {
            if let Some(&idx) = self.track_index.get(&tid) {
                let trk = Arc::make_mut(&mut self.tracks[idx]);
                trk.rating = rating;
                trk.tags.set_single("RATING", tag_val.clone());
            }
            self.invalidate_cell_cache_for(tid);
        }
    }

    pub(crate) fn increment_play_count_in_memory(&mut self, tid: TrackId, now_unix: i64) {
        if let Some(&idx) = self.track_index.get(&tid) {
            let trk = Arc::make_mut(&mut self.tracks[idx]);
            trk.play_count += 1;
            trk.last_played_unix_secs = Some(now_unix);
            self.invalidate_cell_cache_for(tid);
        }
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

pub(crate) fn push_unique_ci(out: &mut Vec<String>, val: &str) {
    TagMap::push_unique_ci(out, val);
}

pub(crate) fn resolve_library_artists(track: &Track) -> Vec<String> {
    let mut out = track.tags.first_key_group_values_ci(&[
        &["ALBUM ARTIST"],
        &["ALBUMARTIST"],
        &["ARTIST"],
    ]);
    if out.is_empty() {
        out.push(rb_titlefmt::resolve_field("album artist", track).text);
    }
    out
}

/// Resolves individual track artist names (prioritizing `ARTIST` over `ALBUM ARTIST`).
pub(crate) fn resolve_track_artists(track: &Track) -> Vec<String> {
    let mut out = track
        .tags
        .first_key_group_values_ci(&[&["ARTIST"], &["ALBUM ARTIST"], &["ALBUMARTIST"]]);
    if out.is_empty() {
        out.push("[Unknown Artist]".to_string());
    }
    out
}

pub(crate) fn resolve_track_genres(track: &Track) -> Vec<String> {
    let mut out = track.tags.first_key_group_values_ci(&[&["GENRE"]]);
    if out.is_empty() {
        out.push("[Unknown Genre]".to_string());
    }
    out
}

pub(crate) fn track_matches_album_filter_with_buf(
    t: &Track,
    artist: &str,
    album: Option<&str>,
    buf: &mut String,
) -> bool {
    buf.clear();
    rb_titlefmt::resolve_field_into("album artist", t, buf);
    let matches_art = buf.eq_ignore_ascii_case(artist)
        || t.tags
            .matches_first_key_group_ci(&[&["ALBUM ARTIST", "ALBUMARTIST"], &["ARTIST"]], artist)
            .unwrap_or(false);
    if !matches_art {
        return false;
    }
    if let Some(alb) = album {
        buf.clear();
        rb_titlefmt::resolve_field_into("album", t, buf);
        let eff_alb = if buf.is_empty() {
            "[Single Tracks]"
        } else {
            buf.as_str()
        };
        if !eff_alb.eq_ignore_ascii_case(alb) {
            return false;
        }
    }
    true
}

pub(crate) fn track_matches_track_artist(t: &Track, artist: &str) -> bool {
    t.tags
        .matches_first_key_group_ci(&[&["ARTIST"], &["ALBUM ARTIST"], &["ALBUMARTIST"]], artist)
        .unwrap_or_else(|| artist.eq_ignore_ascii_case("[Unknown Artist]"))
}

pub(crate) fn tracks_matching_track_artist(
    tracks: &[impl Borrow<Track>],
    artist: &str,
) -> Vec<TrackId> {
    tracks
        .iter()
        .map(Borrow::borrow)
        .filter(|t| t.in_library && track_matches_track_artist(t, artist))
        .map(|t| t.id)
        .collect()
}

pub(crate) fn tracks_matching_album(
    tracks: &[impl Borrow<Track>],
    artist: &str,
    album: Option<&str>,
) -> Vec<TrackId> {
    let mut buf = String::with_capacity(64);
    tracks
        .iter()
        .map(Borrow::borrow)
        .filter(|t| t.in_library && track_matches_album_filter_with_buf(t, artist, album, &mut buf))
        .map(|t| t.id)
        .collect()
}

pub(crate) fn contains_icase(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if needle_lower.is_ascii() && haystack.is_ascii() {
        let nb = needle_lower.as_bytes();
        if nb.len() > haystack.len() {
            return false;
        }
        return haystack
            .as_bytes()
            .windows(nb.len())
            .any(|w| w.eq_ignore_ascii_case(nb));
    }
    haystack.to_lowercase().contains(needle_lower)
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

