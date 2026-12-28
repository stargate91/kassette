use crate::jobs::{ArtistCompanionSender, BgJobMsg, spawn_scan_artist_art_folder};
use crossbeam_channel::Sender;
use rb_core::Track;
use rb_library::artist_art::{
    ArtistArtBundle, ArtistArtIndex, artist_art_candidates, normalize_artist_key,
    resolve_artist_art,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tracing::warn;

const MAX_COMPANION_CACHE: usize = 16_384;

/// Owns the artist image folder index, async companion-art cache, and online fetch/batch state
/// without any GPU or `egui` dependency.
#[derive(Default)]
pub(crate) struct ArtistArtCatalog {
    pub(crate) index: ArtistArtIndex,
    indexed_folder: Option<PathBuf>,
    scan_gen: u64,
    companion_cache: HashMap<PathBuf, ArtistArtBundle>,
    companion_pending: HashSet<PathBuf>,
    pending_fetches: HashSet<String>,
    auto_attempted_fetches: HashSet<String>,
    batch_gen: u64,
    batch_auto: bool,
    batch_cancel: Option<Arc<AtomicBool>>,
    batch_progress: Option<(usize, usize, usize)>,
    req_tx: Option<ArtistCompanionSender>,
}

impl Drop for ArtistArtCatalog {
    fn drop(&mut self) {
        self.cancel_batch_fetch();
    }
}

impl ArtistArtCatalog {
    pub(crate) fn new(req_tx: Option<ArtistCompanionSender>) -> Self {
        let mut catalog = Self::default();
        catalog.req_tx = req_tx;
        catalog
    }

    pub(crate) fn batch_status(&self) -> Option<(usize, usize, usize)> {
        self.batch_progress
    }

    pub(crate) fn pending_fetches(&self) -> &HashSet<String> {
        &self.pending_fetches
    }

    pub(crate) fn auto_attempted_fetches(&self) -> &HashSet<String> {
        &self.auto_attempted_fetches
    }

    pub(crate) fn seed_auto_attempted(&mut self, keys: HashSet<String>) {
        self.auto_attempted_fetches.extend(keys);
    }

    pub(crate) fn mark_auto_attempted(&mut self, artist: &str) {
        let key = normalize_artist_key(artist);
        if !key.is_empty() {
            self.auto_attempted_fetches.insert(key);
        }
    }

    pub(crate) fn start_batch_fetch(
        &mut self,
        targets: &[(String, Option<PathBuf>)],
        auto: bool,
    ) -> (u64, Arc<AtomicBool>) {
        // Record `auto_attempted_fetches` per artist as the batch actually processes them in
        // `on_batch_progress`, so starting a background batch never blocks immediate high-priority
        // per-track auto-fetches when playback starts.
        self.batch_gen = self.batch_gen.wrapping_add(1);
        let gen_id = self.batch_gen;
        self.batch_auto = auto;
        let cancel = Arc::new(AtomicBool::new(false));
        self.batch_cancel = Some(Arc::clone(&cancel));
        self.batch_progress = Some((0, targets.len(), 0));
        (gen_id, cancel)
    }

    pub(crate) fn cancel_batch_fetch(&mut self) -> bool {
        if let Some(flag) = self.batch_cancel.take() {
            flag.store(true, Ordering::Relaxed);
            self.batch_progress = None;
            self.batch_auto = false;
            true
        } else {
            false
        }
    }

    pub(crate) fn on_batch_progress(
        &mut self,
        gen_id: u64,
        artist: &str,
        saved_paths: Vec<PathBuf>,
        done: usize,
        total: usize,
    ) -> bool {
        if gen_id != self.batch_gen {
            return false;
        }
        if self.batch_auto {
            let key = normalize_artist_key(artist);
            if !key.is_empty() {
                self.auto_attempted_fetches.insert(key);
            }
        }
        let prev_saved = self.batch_progress.map_or(0, |(_, _, s)| s);
        let got_one = !saved_paths.is_empty();
        if got_one {
            self.on_saved_images(artist, saved_paths);
        }
        let next_saved = prev_saved + usize::from(got_one);
        self.batch_progress = Some((done, total, next_saved));
        got_one
    }

    pub(crate) fn on_batch_done(&mut self, gen_id: u64) -> bool {
        if gen_id != self.batch_gen {
            return false;
        }
        self.batch_cancel = None;
        self.batch_progress = None;
        self.batch_auto = false;
        true
    }

    /// Returns `true` when the active folder changed and a rescan/reset occurred.
    pub(crate) fn sync_folder(&mut self, folder: Option<&PathBuf>, bg_tx: &Sender<BgJobMsg>) -> bool {
        let normalized = folder.filter(|p| !p.as_os_str().is_empty()).cloned();
        if normalized == self.indexed_folder {
            return false;
        }
        self.indexed_folder = normalized.clone();
        self.scan_gen = self.scan_gen.wrapping_add(1);
        if let Some(dir) = normalized {
            spawn_scan_artist_art_folder(dir, self.scan_gen, bg_tx.clone());
        } else {
            self.index = ArtistArtIndex::default();
        }
        true
    }

    pub(crate) fn invalidate_folder_index(&mut self) {
        self.indexed_folder = None;
        self.companion_cache.clear();
        self.companion_pending.clear();
    }

    pub(crate) fn on_index_ready(&mut self, gen_id: u64, index: ArtistArtIndex) -> bool {
        if gen_id == self.scan_gen {
            self.index = index;
            true
        } else {
            false
        }
    }

    pub(crate) fn on_companion_loaded(&mut self, album_dir: PathBuf, bundle: ArtistArtBundle) {
        self.companion_pending.remove(&album_dir);
        if self.companion_cache.len() >= MAX_COMPANION_CACHE
            && !self.companion_cache.contains_key(&album_dir)
        {
            self.companion_cache.clear();
        }
        self.companion_cache.insert(album_dir, bundle);
    }

    pub(crate) fn begin_fetch(&mut self, artist: &str, auto: bool) -> bool {
        let key = normalize_artist_key(artist);
        if key.is_empty() || self.pending_fetches.contains(&key) {
            return false;
        }
        if auto && self.auto_attempted_fetches.contains(&key) {
            return false;
        }
        if auto {
            self.auto_attempted_fetches.insert(key.clone());
        }
        self.pending_fetches.insert(key);
        true
    }

    pub(crate) fn finish_fetch(&mut self, artist: &str, saved_paths: Vec<PathBuf>) -> bool {
        let key = normalize_artist_key(artist);
        self.pending_fetches.remove(&key);
        if !saved_paths.is_empty() {
            self.on_saved_images(artist, saved_paths);
            true
        } else {
            false
        }
    }

    pub(crate) fn on_saved_images(&mut self, artist: &str, paths: Vec<PathBuf>) -> bool {
        if paths.is_empty() {
            return false;
        }
        for p in paths {
            self.index.upsert_saved_image(artist, p);
        }
        true
    }

    /// Non-blocking portrait lookup for per-frame UI rendering: checks the in-memory index
    /// and cached companion discovery, scheduling background `read_dir` discovery on cache miss.
    pub(crate) fn resolve_portrait_cached(
        &mut self,
        artist: &str,
        sample_track: Option<&Track>,
    ) -> Option<PathBuf> {
        if let Some(p) = self.index.get(artist).and_then(|b| b.primary_portrait()) {
            return Some(p.to_path_buf());
        }
        let album_dir = sample_track
            .filter(|t| !t.is_stream())
            .and_then(|t| t.path.parent())?;
        if let Some(comp) = self.companion_cache.get(album_dir) {
            return comp.primary_portrait().map(Path::to_path_buf);
        }
        self.request_companion_discovery(album_dir);
        None
    }

    /// Non-blocking full bundle lookup (managed folder + cached companion discovery).
    pub(crate) fn resolve_bundle_cached(
        &mut self,
        artist: &str,
        sample_track: Option<&Track>,
    ) -> ArtistArtBundle {
        let mut bundle = self.index.get(artist).cloned().unwrap_or_default();
        if let Some(album_dir) = sample_track
            .filter(|t| !t.is_stream())
            .and_then(|t| t.path.parent())
        {
            if let Some(comp) = self.companion_cache.get(album_dir) {
                bundle.merge_from(comp.clone());
            } else {
                self.request_companion_discovery(album_dir);
            }
        }
        bundle
    }

    pub(crate) fn resolve_any_for_track(&self, track: &Track) -> bool {
        let track_path = (!track.is_stream()).then_some(track.path.as_path());
        artist_art_candidates(track)
            .into_iter()
            .any(|cand| !resolve_artist_art(&cand, track_path, Some(&self.index)).is_empty())
    }

    pub(crate) fn resolve_for_track_cached(
        &mut self,
        track: Option<&Track>,
    ) -> (Option<String>, ArtistArtBundle) {
        let Some(t) = track else {
            return (None, ArtistArtBundle::default());
        };
        let candidates = artist_art_candidates(t);
        if candidates.is_empty() {
            return (None, ArtistArtBundle::default());
        }
        // Prefer any candidate already present in the managed artist_art index (e.g. "Billx, Otyken" -> "Otyken").
        for cand in &candidates {
            if self.index.get(cand).is_some() {
                let bundle = self.resolve_bundle_cached(cand, Some(t));
                return (Some(cand.clone()), bundle);
            }
        }
        let first = candidates.into_iter().next().unwrap();
        let bundle = self.resolve_bundle_cached(&first, Some(t));
        (Some(first), bundle)
    }

    fn request_companion_discovery(&mut self, album_dir: &Path) {
        if self.companion_pending.contains(album_dir) {
            return;
        }
        let mut channel_closed = false;
        if let Some(ref req_tx) = self.req_tx {
            let dir_buf = album_dir.to_path_buf();
            match req_tx.send(dir_buf.clone()) {
                Ok(evicted) => {
                    if let Some(ev_dir) = evicted {
                        self.companion_pending.remove(&ev_dir);
                    }
                    self.companion_pending.insert(dir_buf);
                }
                Err(e) => {
                    warn!("Artist companion worker channel closed: {e}");
                    channel_closed = true;
                }
            }
        }
        if channel_closed {
            self.req_tx = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap, TrackId};

    #[test]
    fn resolve_portrait_cached_uses_index_and_caches_companion_without_blocking() {
        let mut catalog = ArtistArtCatalog::default();
        let mut tags = TagMap::new();
        tags.set_single("ARTIST", "Boards of Canada");
        let track = Track {
            id: TrackId(1),
            path: PathBuf::from("/nonexistent_music_root/Boards of Canada/Geogaddi/01.flac"),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 0,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties::default(),
            replay_gain: ReplayGainInfo::default(),
            tags,
            rating: None,
            play_count: 0,
            in_library: true,
        };

        // Cache miss returns None without blocking UI thread:
        assert_eq!(catalog.resolve_portrait_cached("Boards of Canada", Some(&track)), None);

        // Once companion discovery completes in background, cache returns the portrait:
        let album_dir = track.path.parent().unwrap().to_path_buf();
        let portrait = PathBuf::from("/nonexistent_music_root/Boards of Canada/folder.jpg");
        catalog.on_companion_loaded(
            album_dir,
            ArtistArtBundle {
                portraits: vec![portrait.clone()],
                backdrops: Vec::new(),
            },
        );
        assert_eq!(
            catalog.resolve_portrait_cached("Boards of Canada", Some(&track)),
            Some(portrait)
        );

        // Managed index hits immediately regardless of companion cache:
        let managed = PathBuf::from("/artist_art/Daft Punk/artist.png");
        catalog.index.upsert_saved_image("Daft Punk", managed.clone());
        assert_eq!(catalog.resolve_portrait_cached("Daft Punk", None), Some(managed));
    }

    #[test]
    fn active_auto_batch_does_not_block_priority_playback_fetch() {
        let mut catalog = ArtistArtCatalog::default();
        let targets = vec![
            ("Artist One".to_string(), None),
            ("Now Playing Artist".to_string(), None),
        ];
        let (gen_id, _cancel) = catalog.start_batch_fetch(&targets, true);

        // Unprocessed batch target must still be allowed for immediate auto-fetch on play.
        assert!(catalog.begin_fetch("Now Playing Artist", true));

        // Once the batch processes an artist in auto mode, mark it auto-attempted.
        catalog.on_batch_progress(gen_id, "Artist One", Vec::new(), 1, 2);
        assert!(!catalog.begin_fetch("Artist One", true));
        // Manual fetch remains allowed even after auto attempt.
        assert!(catalog.begin_fetch("Artist One", false));
    }
}

