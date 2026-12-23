use crate::KassetteApp;
use crate::file_dialogs::open_dir_in_os;
use crate::jobs::{
    ArtistImageRequest, ArtistImageSender, BgJobMsg, spawn_batch_fetch_artist_art,
    spawn_fetch_artist_art, spawn_save_artist_images, spawn_scan_artist_art_folder,
};
use crate::library_catalog::resolve_track_artists;
use crossbeam_channel::Sender;
use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use rb_core::Track;
use rb_library::artist_art::{
    ArtistArtBundle, ArtistArtIndex, normalize_artist_key, primary_artist_for_art,
    resolve_artist_art,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tracing::warn;

const MAX_ARTIST_THUMBS: usize = 512;
const MAX_ARTIST_LARGE: usize = 24;
const ARTIST_THUMB_SIDE_LIMIT: u32 = 256;
const MAX_COMPANION_CACHE: usize = 16_384;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct ArtistImageKey {
    pub(crate) path: PathBuf,
    pub(crate) max_side: u32,
}

struct CachedArtistTex {
    tex: TextureHandle,
    last_used: u64,
}

struct TexCachePool {
    map: HashMap<ArtistImageKey, CachedArtistTex>,
    lru_order: VecDeque<(ArtistImageKey, u64)>,
    max_entries: usize,
}

impl TexCachePool {
    fn new(max_entries: usize) -> Self {
        Self {
            map: HashMap::new(),
            lru_order: VecDeque::new(),
            max_entries,
        }
    }

    fn get_cached(&self, key: &ArtistImageKey) -> Option<&TextureHandle> {
        self.map.get(key).map(|e| &e.tex)
    }

    fn touch_and_get(&mut self, key: &ArtistImageKey, tick: u64) -> Option<&TextureHandle> {
        if let Some(entry) = self.map.get_mut(key) {
            if entry.last_used != tick {
                entry.last_used = tick;
                self.lru_order.push_back((key.clone(), tick));
                if self.lru_order.len() > self.max_entries.saturating_mul(4) {
                    let map = &self.map;
                    self.lru_order
                        .retain(|(k, t)| map.get(k).is_some_and(|e| e.last_used == *t));
                }
            }
            return self.map.get(key).map(|e| &e.tex);
        }
        None
    }

    fn insert(&mut self, key: ArtistImageKey, tex: TextureHandle, tick: u64) {
        if self.map.len() >= self.max_entries && !self.map.contains_key(&key) {
            evict_oldest_artist_tex(&mut self.map, &mut self.lru_order);
        }
        self.lru_order.push_back((key.clone(), tick));
        self.map.insert(
            key,
            CachedArtistTex {
                tex,
                last_used: tick,
            },
        );
    }
}

/// Owns the artist image folder index, async companion-art cache, split LRU texture caches,
/// and online fetch tracking.
pub(crate) struct ArtistArtState {
    pub(crate) index: ArtistArtIndex,
    indexed_folder: Option<PathBuf>,
    scan_gen: u64,
    thumbs: TexCachePool,
    large: TexCachePool,
    pending: HashSet<ArtistImageKey>,
    failed: HashSet<ArtistImageKey>,
    companion_cache: HashMap<PathBuf, ArtistArtBundle>,
    companion_pending: HashSet<PathBuf>,
    pending_fetches: HashSet<String>,
    auto_attempted_fetches: HashSet<String>,
    batch_gen: u64,
    batch_cancel: Option<Arc<AtomicBool>>,
    batch_progress: Option<(usize, usize, usize)>,
    tick: u64,
    req_tx: Option<ArtistImageSender>,
}

impl Drop for ArtistArtState {
    fn drop(&mut self) {
        self.cancel_batch_fetch();
    }
}

impl Default for ArtistArtState {
    fn default() -> Self {
        Self::new(None)
    }
}

impl ArtistArtState {
    pub(crate) fn new(req_tx: Option<ArtistImageSender>) -> Self {
        Self {
            index: ArtistArtIndex::default(),
            indexed_folder: None,
            scan_gen: 0,
            thumbs: TexCachePool::new(MAX_ARTIST_THUMBS),
            large: TexCachePool::new(MAX_ARTIST_LARGE),
            pending: HashSet::new(),
            failed: HashSet::new(),
            companion_cache: HashMap::new(),
            companion_pending: HashSet::new(),
            pending_fetches: HashSet::new(),
            auto_attempted_fetches: HashSet::new(),
            batch_gen: 0,
            batch_cancel: None,
            batch_progress: None,
            tick: 1,
            req_tx,
        }
    }

    pub(crate) fn batch_status(&self) -> Option<(usize, usize, usize)> {
        self.batch_progress
    }

    pub(crate) fn cancel_batch_fetch(&mut self) -> bool {
        if let Some(flag) = self.batch_cancel.take() {
            flag.store(true, Ordering::Relaxed);
            self.batch_progress = None;
            true
        } else {
            false
        }
    }

    pub(crate) fn on_batch_progress(
        &mut self,
        gen_id: u64,
        artist: &str,
        saved_path: Option<PathBuf>,
        done: usize,
        total: usize,
    ) -> bool {
        if gen_id != self.batch_gen {
            return false;
        }
        let prev_saved = self.batch_progress.map_or(0, |(_, _, s)| s);
        let got_one = saved_path.is_some();
        if let Some(path) = saved_path {
            self.on_saved_images(artist, vec![path]);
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
        true
    }

    pub(crate) fn begin_frame(&mut self) {
        self.tick = self.tick.saturating_add(1);
    }

    pub(crate) fn sync_folder(&mut self, folder: Option<&PathBuf>, bg_tx: &Sender<BgJobMsg>) {
        let normalized = folder.filter(|p| !p.as_os_str().is_empty()).cloned();
        if normalized == self.indexed_folder {
            return;
        }
        self.indexed_folder = normalized.clone();
        self.scan_gen = self.scan_gen.wrapping_add(1);
        self.failed.clear();
        if let Some(dir) = normalized {
            spawn_scan_artist_art_folder(dir, self.scan_gen, bg_tx.clone());
        } else {
            self.index = ArtistArtIndex::default();
        }
    }

    pub(crate) fn invalidate_folder_index(&mut self) {
        self.indexed_folder = None;
        self.failed.clear();
        self.companion_cache.clear();
        self.companion_pending.clear();
    }

    pub(crate) fn on_index_ready(&mut self, gen_id: u64, index: ArtistArtIndex) {
        if gen_id == self.scan_gen {
            self.index = index;
            self.failed.clear();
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

    pub(crate) fn is_fetching(&self, artist: &str) -> bool {
        let key = normalize_artist_key(artist);
        !key.is_empty() && self.pending_fetches.contains(&key)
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

    pub(crate) fn finish_fetch(&mut self, artist: &str, saved_path: Option<PathBuf>) {
        let key = normalize_artist_key(artist);
        self.pending_fetches.remove(&key);
        if let Some(path) = saved_path {
            self.on_saved_images(artist, vec![path]);
        }
    }

    pub(crate) fn on_saved_images(&mut self, artist: &str, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        for p in paths {
            self.index.upsert_saved_image(artist, p);
        }
        self.failed.clear();
    }

    pub(crate) fn resolve(&self, artist: &str, sample_track: Option<&Track>) -> ArtistArtBundle {
        let track_path = sample_track
            .filter(|t| !t.is_stream())
            .map(|t| t.path.as_path());
        resolve_artist_art(artist, track_path, Some(&self.index))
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

    pub(crate) fn resolve_for_track_cached(
        &mut self,
        track: Option<&Track>,
    ) -> (Option<String>, ArtistArtBundle) {
        let Some(t) = track else {
            return (None, ArtistArtBundle::default());
        };
        let Some(artist) = primary_artist_for_art(t) else {
            return (None, ArtistArtBundle::default());
        };
        let bundle = self.resolve_bundle_cached(&artist, Some(t));
        (Some(artist), bundle)
    }

    fn request_companion_discovery(&mut self, album_dir: &Path) {
        if self.companion_pending.contains(album_dir) {
            return;
        }
        let mut channel_closed = false;
        if let Some(ref req_tx) = self.req_tx {
            let dir_buf = album_dir.to_path_buf();
            match req_tx.send(ArtistImageRequest::DiscoverCompanion {
                album_dir: dir_buf.clone(),
            }) {
                Ok(()) => {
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

    pub(crate) fn is_image_failed(&self, path: &Path, max_side: u32) -> bool {
        let key = ArtistImageKey {
            path: path.to_path_buf(),
            max_side,
        };
        self.failed.contains(&key)
    }

    pub(crate) fn get_cached_texture(&self, path: &Path, max_side: u32) -> Option<&TextureHandle> {
        let key = ArtistImageKey {
            path: path.to_path_buf(),
            max_side,
        };
        if max_side <= ARTIST_THUMB_SIDE_LIMIT {
            self.thumbs.get_cached(&key)
        } else {
            self.large.get_cached(&key)
        }
    }

    pub(crate) fn get_or_request_image(
        &mut self,
        path: &Path,
        max_side: u32,
    ) -> Option<&TextureHandle> {
        let key = ArtistImageKey {
            path: path.to_path_buf(),
            max_side,
        };
        let pool = if max_side <= ARTIST_THUMB_SIDE_LIMIT {
            &mut self.thumbs
        } else {
            &mut self.large
        };
        if pool.touch_and_get(&key, self.tick).is_some() {
            return pool.get_cached(&key);
        }
        let mut channel_closed = false;
        if !self.pending.contains(&key)
            && !self.failed.contains(&key)
            && let Some(ref req_tx) = self.req_tx
        {
            match req_tx.send(ArtistImageRequest::LoadImage(key.clone())) {
                Ok(()) => {
                    self.pending.insert(key);
                }
                Err(e) => {
                    warn!("Artist image worker channel closed: {e}");
                    channel_closed = true;
                }
            }
        }
        if channel_closed {
            self.req_tx = None;
        }
        None
    }

    pub(crate) fn on_image_loaded(
        &mut self,
        ctx: &egui::Context,
        key: ArtistImageKey,
        image: Option<ColorImage>,
    ) {
        self.pending.remove(&key);
        let Some(img) = image else {
            if self.failed.len() >= 512 {
                self.failed.clear();
            }
            self.failed.insert(key);
            return;
        };
        self.failed.remove(&key);
        let tex_name = format!("artist_art_{}_{}", key.max_side, key.path.display());
        let tex = ctx.load_texture(tex_name, img, TextureOptions::LINEAR);
        let pool = if key.max_side <= ARTIST_THUMB_SIDE_LIMIT {
            &mut self.thumbs
        } else {
            &mut self.large
        };
        pool.insert(key, tex, self.tick);
    }
}

fn evict_oldest_artist_tex(
    map: &mut HashMap<ArtistImageKey, CachedArtistTex>,
    order: &mut VecDeque<(ArtistImageKey, u64)>,
) {
    while let Some((k, gen_tick)) = order.pop_front() {
        if let Some(entry) = map.get(&k)
            && entry.last_used == gen_tick
        {
            map.remove(&k);
            return;
        }
    }
    if let Some(any_key) = map.keys().next().cloned() {
        map.remove(&any_key);
    }
}

impl KassetteApp {
    pub(crate) fn effective_artist_art_folder(&self) -> PathBuf {
        self.theme
            .artist_art_folder
            .as_ref()
            .filter(|p| !p.as_os_str().is_empty())
            .cloned()
            .unwrap_or_else(|| rb_library::artist_art::default_artist_art_folder(&self.db_path))
    }

    pub(crate) fn ensure_artist_art_folder_configured(&mut self) -> PathBuf {
        let dir = self.effective_artist_art_folder();
        if let Err(e) = std::fs::create_dir_all(&dir) {
            warn!("Failed to create artist art folder {}: {e}", dir.display());
            self.log(format!("Failed to create artist art folder: {e}"));
        }
        if self
            .theme
            .artist_art_folder
            .as_ref()
            .is_none_or(|p| p.as_os_str().is_empty())
        {
            self.theme.artist_art_folder = Some(dir.clone());
        }
        dir
    }

    pub(crate) fn save_artist_image_files(&mut self, artist: String, files: Vec<PathBuf>) {
        if artist.trim().is_empty() || files.is_empty() {
            return;
        }
        let root = self.ensure_artist_art_folder_configured();
        spawn_save_artist_images(root, artist, files, self.bg_tx.clone());
    }

    pub(crate) fn trigger_fetch_artist_art(&mut self, artist: String, auto: bool) {
        if !self.artist_art.begin_fetch(&artist, auto) {
            return;
        }
        let root = self.ensure_artist_art_folder_configured();
        if !auto {
            self.log(format!("Looking up artist photo for '{artist}'..."));
        }
        spawn_fetch_artist_art(root, artist, auto, self.bg_tx.clone());
    }

    pub(crate) fn trigger_batch_fetch_missing_artist_art(&mut self, auto: bool) {
        self.artist_art.cancel_batch_fetch();
        let targets = collect_missing_artist_art_targets(
            &self.catalog.tracks,
            &self.artist_art.index,
            &self.artist_art.pending_fetches,
            if auto {
                Some(&self.artist_art.auto_attempted_fetches)
            } else {
                None
            },
        );
        if targets.is_empty() {
            if !auto {
                self.log("All library artists already have photos.");
            }
            return;
        }
        if auto {
            for (artist, _) in &targets {
                let key = normalize_artist_key(artist);
                if !key.is_empty() {
                    self.artist_art.auto_attempted_fetches.insert(key);
                }
            }
        }
        let count = targets.len();
        let root = self.ensure_artist_art_folder_configured();
        self.artist_art.batch_gen = self.artist_art.batch_gen.wrapping_add(1);
        let gen_id = self.artist_art.batch_gen;
        let cancel = Arc::new(AtomicBool::new(false));
        self.artist_art.batch_cancel = Some(Arc::clone(&cancel));
        self.artist_art.batch_progress = Some((0, count, 0));
        self.log(format!(
            "Fetching missing artist photos for {count} artist(s) in background..."
        ));
        spawn_batch_fetch_artist_art(gen_id, root, targets, cancel, self.bg_tx.clone());
    }

    pub(crate) fn cancel_batch_fetch_artist_art(&mut self) {
        if self.artist_art.cancel_batch_fetch() {
            self.log("Stopping batch artist photo fetch...");
        }
    }

    pub(crate) fn open_artist_art_folder_in_os(&mut self) {
        let dir = self.ensure_artist_art_folder_configured();
        if let Err(e) = open_dir_in_os(&dir) {
            warn!("Failed to open artist art folder {}: {e}", dir.display());
            self.log(format!("Failed to open artist art folder: {e}"));
        }
    }
}

fn is_non_fetchable_artist(name: &str) -> bool {
    let trimmed = name.trim();
    trimmed.is_empty()
        || trimmed == "?"
        || trimmed.eq_ignore_ascii_case("[Unknown Artist]")
        || trimmed.eq_ignore_ascii_case("Various Artists")
        || trimmed.eq_ignore_ascii_case("Various")
}

pub(crate) fn collect_missing_artist_art_targets(
    tracks: &[Arc<Track>],
    index: &ArtistArtIndex,
    pending_fetches: &HashSet<String>,
    skip_attempted: Option<&HashSet<String>>,
) -> Vec<(String, Option<PathBuf>)> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut targets = Vec::new();
    for t in tracks {
        if !t.in_library {
            continue;
        }
        let sample_path = (!t.is_stream()).then(|| t.path.clone());
        for artist in resolve_track_artists(t) {
            if is_non_fetchable_artist(&artist) {
                continue;
            }
            let key = normalize_artist_key(&artist);
            if key.is_empty() || !seen.insert(key.clone()) {
                continue;
            }
            if index.get(&artist).is_some() || pending_fetches.contains(&key) {
                continue;
            }
            if skip_attempted.is_some_and(|set| set.contains(&key)) {
                continue;
            }
            targets.push((artist, sample_path.clone()));
        }
    }
    targets
}

#[cfg(test)]
mod tests {
    use super::*;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap, TrackId};

    #[test]
    fn resolve_portrait_cached_uses_index_and_caches_companion_without_blocking() {
        let mut state = ArtistArtState::default();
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
        assert_eq!(state.resolve_portrait_cached("Boards of Canada", Some(&track)), None);

        // Once companion discovery completes in background, cache returns the portrait:
        let album_dir = track.path.parent().unwrap().to_path_buf();
        let portrait = PathBuf::from("/nonexistent_music_root/Boards of Canada/folder.jpg");
        state.on_companion_loaded(
            album_dir,
            ArtistArtBundle {
                portraits: vec![portrait.clone()],
                backdrops: Vec::new(),
            },
        );
        assert_eq!(
            state.resolve_portrait_cached("Boards of Canada", Some(&track)),
            Some(portrait)
        );

        // Managed index hits immediately regardless of companion cache:
        let managed = PathBuf::from("/artist_art/Daft Punk/artist.png");
        state.index.upsert_saved_image("Daft Punk", managed.clone());
        assert_eq!(state.resolve_portrait_cached("Daft Punk", None), Some(managed));
    }

    #[test]
    fn split_lru_pools_have_high_thumb_capacity_and_separate_large_eviction() {
        let ctx = egui::Context::default();
        let mut state = ArtistArtState::default();

        for i in 0..40_usize {
            let key = ArtistImageKey {
                path: PathBuf::from(format!("/art/thumb_{i}.jpg")),
                max_side: 256,
            };
            let img = ColorImage::filled([2, 2], egui::Color32::WHITE);
            state.on_image_loaded(&ctx, key, Some(img));
        }
        // Previously MAX_ARTIST_TEXTURES = 32 would evict thumbnails >= 32; now all 40 stay cached.
        assert_eq!(state.thumbs.map.len(), 40);

        for i in 0..(MAX_ARTIST_LARGE + 4) {
            let key = ArtistImageKey {
                path: PathBuf::from(format!("/art/bg_{i}.jpg")),
                max_side: 1920,
            };
            let img = ColorImage::filled([2, 2], egui::Color32::BLACK);
            state.on_image_loaded(&ctx, key, Some(img));
        }
        assert_eq!(state.large.map.len(), MAX_ARTIST_LARGE);
        assert_eq!(state.thumbs.map.len(), 40);
    }

    #[test]
    fn collect_missing_artist_targets_deduplicates_skips_indexed_and_placeholders() {
        let make = |id: i64, artist: &str| {
            let mut trk = crate::library_tree::tests::make_test_track(id, artist, "Alb");
            trk.path = PathBuf::from(format!("/music/{id}.flac"));
            trk
        };
        let mut t1 = make(1, "");
        t1.tags.set_multi("ARTIST", "Method One; ASC");
        let t2 = make(2, "Various Artists");
        let t3 = make(3, "Daft Punk");
        let mut t4 = make(4, "asc");
        t4.in_library = false;

        let mut idx = ArtistArtIndex::default();
        idx.upsert_saved_image("Daft Punk", PathBuf::from("/art/Daft Punk/artist.jpg"));

        let mut attempted = HashSet::new();
        attempted.insert(normalize_artist_key("Method One"));

        let tracks = vec![Arc::new(t1), Arc::new(t2), Arc::new(t3), Arc::new(t4)];
        let pending = HashSet::new();

        let auto_targets =
            collect_missing_artist_art_targets(&tracks, &idx, &pending, Some(&attempted));
        let auto_names: Vec<&str> = auto_targets.iter().map(|(a, _)| a.as_str()).collect();
        assert_eq!(auto_names, vec!["ASC"]);

        let manual_targets = collect_missing_artist_art_targets(&tracks, &idx, &pending, None);
        let manual_names: Vec<&str> = manual_targets.iter().map(|(a, _)| a.as_str()).collect();
        assert_eq!(manual_names, vec!["Method One", "ASC"]);
    }
}
