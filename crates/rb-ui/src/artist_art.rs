use crate::KassetteApp;
use crate::file_dialogs::open_dir_in_os;
use crate::jobs::{
    BgJobMsg, spawn_fetch_artist_art, spawn_load_artist_image, spawn_save_artist_images,
    spawn_scan_artist_art_folder,
};
use crossbeam_channel::Sender;
use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use rb_core::Track;
use rb_library::artist_art::{
    ArtistArtBundle, ArtistArtIndex, normalize_artist_key, primary_artist_for_art,
    resolve_artist_art,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use tracing::warn;

const MAX_ARTIST_TEXTURES: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct ArtistImageKey {
    pub(crate) path: PathBuf,
    pub(crate) max_side: u32,
}

struct CachedArtistTex {
    tex: TextureHandle,
    last_used: u64,
}

/// Owns the artist image folder index, async LRU texture cache, and online fetch tracking.
pub(crate) struct ArtistArtState {
    pub(crate) index: ArtistArtIndex,
    indexed_folder: Option<PathBuf>,
    scan_gen: u64,
    textures: HashMap<ArtistImageKey, CachedArtistTex>,
    lru_order: VecDeque<(ArtistImageKey, u64)>,
    pending: HashSet<ArtistImageKey>,
    failed: HashSet<ArtistImageKey>,
    pending_fetches: HashSet<String>,
    auto_attempted_fetches: HashSet<String>,
    tick: u64,
}

impl Default for ArtistArtState {
    fn default() -> Self {
        Self {
            index: ArtistArtIndex::default(),
            indexed_folder: None,
            scan_gen: 0,
            textures: HashMap::new(),
            lru_order: VecDeque::new(),
            pending: HashSet::new(),
            failed: HashSet::new(),
            pending_fetches: HashSet::new(),
            auto_attempted_fetches: HashSet::new(),
            tick: 1,
        }
    }
}

impl ArtistArtState {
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
    }

    pub(crate) fn on_index_ready(&mut self, gen_id: u64, index: ArtistArtIndex) {
        if gen_id == self.scan_gen {
            self.index = index;
            self.failed.clear();
        }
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

    pub(crate) fn resolve_for_track(&self, track: Option<&Track>) -> (Option<String>, ArtistArtBundle) {
        let Some(t) = track else {
            return (None, ArtistArtBundle::default());
        };
        let Some(artist) = primary_artist_for_art(t) else {
            return (None, ArtistArtBundle::default());
        };
        let bundle = self.resolve(&artist, Some(t));
        (Some(artist), bundle)
    }

    pub(crate) fn get_cached_texture(&self, path: &Path, max_side: u32) -> Option<&TextureHandle> {
        let key = ArtistImageKey {
            path: path.to_path_buf(),
            max_side,
        };
        self.textures.get(&key).map(|e| &e.tex)
    }

    pub(crate) fn get_or_request_image(
        &mut self,
        bg_tx: &Sender<BgJobMsg>,
        path: &Path,
        max_side: u32,
    ) -> Option<&TextureHandle> {
        let key = ArtistImageKey {
            path: path.to_path_buf(),
            max_side,
        };
        if let Some(entry) = self.textures.get_mut(&key) {
            entry.last_used = self.tick;
            self.lru_order.push_back((key.clone(), self.tick));
            if self.lru_order.len() > MAX_ARTIST_TEXTURES * 4 {
                let map = &self.textures;
                self.lru_order
                    .retain(|(k, t)| map.get(k).is_some_and(|e| e.last_used == *t));
            }
            return self.textures.get(&key).map(|e| &e.tex);
        }
        if !self.pending.contains(&key) && !self.failed.contains(&key) {
            self.pending.insert(key.clone());
            spawn_load_artist_image(key, bg_tx.clone());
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
            if self.failed.len() >= 256 {
                self.failed.clear();
            }
            self.failed.insert(key);
            return;
        };
        self.failed.remove(&key);
        if self.textures.len() >= MAX_ARTIST_TEXTURES && !self.textures.contains_key(&key) {
            evict_oldest_artist_tex(&mut self.textures, &mut self.lru_order);
        }
        let tex_name = format!("artist_art_{}_{}", key.max_side, key.path.display());
        let tex = ctx.load_texture(tex_name, img, TextureOptions::LINEAR);
        self.lru_order.push_back((key.clone(), self.tick));
        self.textures.insert(
            key,
            CachedArtistTex {
                tex,
                last_used: self.tick,
            },
        );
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

    pub(crate) fn open_artist_art_folder_in_os(&mut self) {
        let dir = self.ensure_artist_art_folder_configured();
        if let Err(e) = open_dir_in_os(&dir) {
            warn!("Failed to open artist art folder {}: {e}", dir.display());
            self.log(format!("Failed to open artist art folder: {e}"));
        }
    }
}
