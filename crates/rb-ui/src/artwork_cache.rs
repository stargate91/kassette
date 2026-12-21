use crate::jobs::BgJobMsg;
use crate::theme::extract_dominant_accent;
use crossbeam_channel::{Sender, unbounded};
use eframe::egui::{self, ColorImage, TextureHandle, TextureId, TextureOptions};
use rb_core::{Track, TrackId};
use rb_library::ops::extract_album_art;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use tracing::{debug, error, warn};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CoverSelectionState {
    Single(Option<TextureId>),
    Multiple,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum ArtworkKey {
    Album { artist: String, album: String },
    Track(TrackId),
}

impl ArtworkKey {
    pub(crate) fn for_track(track: &Track) -> Self {
        let album = rb_titlefmt::resolve_field("album", track).text;
        if album.trim().is_empty() {
            return Self::Track(track.id);
        }
        let artist = rb_titlefmt::resolve_field("album artist", track).text;
        Self::Album {
            artist: artist.to_ascii_lowercase(),
            album: album.to_ascii_lowercase(),
        }
    }
}

enum ArtworkRequest {
    Thumb { key: ArtworkKey, path: PathBuf },
    Full { track_id: TrackId, path: PathBuf },
}

struct CachedEntry<T> {
    value: T,
    dominant_rgb: Option<[u8; 3]>,
    last_used: u64,
}

pub(crate) struct ArtworkCache {
    thumbs: HashMap<ArtworkKey, CachedEntry<TextureHandle>>,
    track_keys: HashMap<TrackId, ArtworkKey>,
    pending_thumbs: HashSet<ArtworkKey>,
    failed_thumbs: HashSet<ArtworkKey>,
    full: HashMap<TrackId, CachedEntry<TextureHandle>>,
    pending_full: HashSet<TrackId>,
    failed_full: HashSet<TrackId>,
    tick: u64,
    max_thumbs: usize,
    max_full: usize,
    req_tx: Sender<ArtworkRequest>,
}

impl ArtworkCache {
    pub(crate) fn new(bg_tx: Sender<BgJobMsg>) -> Self {
        let (req_tx, req_rx) = unbounded::<ArtworkRequest>();
        for idx in 0..2 {
            let rx = req_rx.clone();
            let tx = bg_tx.clone();
            if let Err(e) = std::thread::Builder::new()
                .name(format!("rb-art-worker-{idx}"))
                .spawn(move || {
                    while let Ok(req) = rx.recv() {
                        match req {
                            ArtworkRequest::Thumb { key, path } => {
                                let decoded = decode_thumb(&path);
                                let (image, dominant_rgb) = match decoded {
                                    Some((img, dom)) => (Some(img), dom),
                                    None => (None, None),
                                };
                                if tx
                                    .send(BgJobMsg::ThumbArtworkDone {
                                        key,
                                        image,
                                        dominant_rgb,
                                    })
                                    .is_err()
                                {
                                    break;
                                }
                            }
                            ArtworkRequest::Full { track_id, path } => {
                                let image = decode_full(&path);
                                if tx
                                    .send(BgJobMsg::FullArtworkDone { track_id, image })
                                    .is_err()
                                {
                                    break;
                                }
                            }
                        }
                    }
                })
            {
                error!("Failed to spawn artwork worker thread {idx}: {e}");
            }
        }

        Self {
            thumbs: HashMap::new(),
            track_keys: HashMap::new(),
            pending_thumbs: HashSet::new(),
            failed_thumbs: HashSet::new(),
            full: HashMap::new(),
            pending_full: HashSet::new(),
            failed_full: HashSet::new(),
            tick: 1,
            max_thumbs: 400,
            max_full: 8,
            req_tx,
        }
    }

    pub(crate) fn begin_frame(&mut self) {
        self.tick = self.tick.saturating_add(1);
    }

    pub(crate) fn get_or_request_thumb_for_track(
        &mut self,
        track: &Track,
    ) -> Option<(TextureId, Option<[u8; 3]>)> {
        let key = self.resolved_track_key(track);
        self.get_or_request_thumb(&key, &track.path)
    }

    fn resolved_track_key(&mut self, track: &Track) -> ArtworkKey {
        if let Some(key) = self.track_keys.get(&track.id) {
            return key.clone();
        }
        let key = ArtworkKey::for_track(track);
        if self.track_keys.len() >= 8192 {
            self.track_keys.clear();
        }
        self.track_keys.insert(track.id, key.clone());
        key
    }

    /// Evaluates whether `tracks` share one cover art or mix multiple distinct covers.
    pub(crate) fn inspect_selection_cover<'a, I>(&mut self, tracks: I) -> CoverSelectionState
    where
        I: IntoIterator<Item = &'a Track>,
    {
        let mut distinct: Vec<(ArtworkKey, PathBuf)> = Vec::new();
        for t in tracks {
            let key = self.resolved_track_key(t);
            if !distinct.iter().any(|(k, _)| k == &key) {
                distinct.push((key, t.path.clone()));
                if distinct.len() >= 8 {
                    break;
                }
            }
        }
        let Some((first_key, first_path)) = distinct.first() else {
            return CoverSelectionState::Single(None);
        };
        if distinct.len() == 1 {
            let tex = self.get_or_request_thumb(first_key, first_path).map(|(id, _)| id);
            return CoverSelectionState::Single(tex);
        }

        let mut all_failed = true;
        for (key, path) in &distinct {
            let _ = self.get_or_request_thumb(key, path);
            if !self.failed_thumbs.contains(key) {
                all_failed = false;
            }
        }
        if all_failed {
            CoverSelectionState::Single(None)
        } else {
            CoverSelectionState::Multiple
        }
    }

    pub(crate) fn get_or_request_thumb(
        &mut self,
        key: &ArtworkKey,
        path: &Path,
    ) -> Option<(TextureId, Option<[u8; 3]>)> {
        if let Some(entry) = self.thumbs.get_mut(key) {
            entry.last_used = self.tick;
            return Some((entry.value.id(), entry.dominant_rgb));
        }
        if !self.pending_thumbs.contains(key) && !self.failed_thumbs.contains(key) {
            if let Err(e) = self.req_tx.send(ArtworkRequest::Thumb {
                key: key.clone(),
                path: path.to_path_buf(),
            }) {
                warn!("Artwork worker channel closed while queuing thumb: {e}");
            } else {
                self.pending_thumbs.insert(key.clone());
            }
        }
        None
    }

    pub(crate) fn get_or_request_full(
        &mut self,
        track_id: TrackId,
        path: &Path,
    ) -> Option<TextureId> {
        if let Some(entry) = self.full.get_mut(&track_id) {
            entry.last_used = self.tick;
            return Some(entry.value.id());
        }
        if !self.pending_full.contains(&track_id) && !self.failed_full.contains(&track_id) {
            if let Err(e) = self.req_tx.send(ArtworkRequest::Full {
                track_id,
                path: path.to_path_buf(),
            }) {
                warn!("Artwork worker channel closed while queuing full cover: {e}");
            } else {
                self.pending_full.insert(track_id);
            }
        }
        None
    }

    pub(crate) fn on_thumb_loaded(
        &mut self,
        ctx: &egui::Context,
        key: ArtworkKey,
        image: Option<ColorImage>,
        dominant_rgb: Option<[u8; 3]>,
    ) {
        self.pending_thumbs.remove(&key);
        let Some(img) = image else {
            if self.failed_thumbs.len() >= 2048 {
                self.failed_thumbs.clear();
            }
            self.failed_thumbs.insert(key);
            return;
        };
        self.failed_thumbs.remove(&key);
        if self.thumbs.len() >= self.max_thumbs && !self.thumbs.contains_key(&key) {
            evict_oldest(&mut self.thumbs);
        }
        let tex_name = match &key {
            ArtworkKey::Album { artist, album } => format!("thumb_alb_{artist}_{album}"),
            ArtworkKey::Track(tid) => format!("thumb_trk_{}", tid.0),
        };
        let tex = ctx.load_texture(tex_name, img, TextureOptions::LINEAR);
        self.thumbs.insert(
            key,
            CachedEntry {
                value: tex,
                dominant_rgb,
                last_used: self.tick,
            },
        );
    }

    pub(crate) fn on_full_loaded(
        &mut self,
        ctx: &egui::Context,
        track_id: TrackId,
        image: Option<ColorImage>,
    ) {
        self.pending_full.remove(&track_id);
        let Some(img) = image else {
            if self.failed_full.len() >= 512 {
                self.failed_full.clear();
            }
            self.failed_full.insert(track_id);
            return;
        };
        self.failed_full.remove(&track_id);
        if self.full.len() >= self.max_full && !self.full.contains_key(&track_id) {
            evict_oldest(&mut self.full);
        }
        let tex = ctx.load_texture(format!("art_full_{}", track_id.0), img, TextureOptions::LINEAR);
        self.full.insert(
            track_id,
            CachedEntry {
                value: tex,
                dominant_rgb: None,
                last_used: self.tick,
            },
        );
    }

    pub(crate) fn invalidate_all(&mut self) {
        self.thumbs.clear();
        self.track_keys.clear();
        self.failed_thumbs.clear();
        self.full.clear();
        self.failed_full.clear();
    }

    pub(crate) fn invalidate_track(&mut self, track: &Track) {
        let key = self
            .track_keys
            .remove(&track.id)
            .unwrap_or_else(|| ArtworkKey::for_track(track));
        self.thumbs.remove(&key);
        self.failed_thumbs.remove(&key);
        self.full.remove(&track.id);
        self.failed_full.remove(&track.id);
    }
}

fn evict_oldest<K: Eq + std::hash::Hash + Clone, V>(map: &mut HashMap<K, CachedEntry<V>>) {
    if let Some(oldest_key) = map
        .iter()
        .min_by_key(|(_, entry)| entry.last_used)
        .map(|(k, _)| k.clone())
    {
        map.remove(&oldest_key);
    }
}

fn decode_thumb(path: &Path) -> Option<(ColorImage, Option<[u8; 3]>)> {
    let bytes = extract_album_art(path)?;
    match image::load_from_memory(&bytes) {
        Ok(img) => {
            let thumb = img.thumbnail(144, 144);
            let rgba = thumb.to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            let color_img = ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
            let dom = extract_dominant_accent(&color_img);
            Some((color_img, dom))
        }
        Err(e) => {
            debug!("Failed to decode thumbnail cover art for {}: {e}", path.display());
            None
        }
    }
}

fn decode_full(path: &Path) -> Option<ColorImage> {
    let bytes = extract_album_art(path)?;
    match image::load_from_memory(&bytes) {
        Ok(img) => {
            let scaled = if img.width() > 1024 || img.height() > 1024 {
                img.thumbnail(1024, 1024)
            } else {
                img
            };
            let rgba = scaled.to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            Some(ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
        }
        Err(e) => {
            debug!("Failed to decode full cover art for {}: {e}", path.display());
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap};

    fn make_track(id: i64, artist: &str, album: &str) -> Track {
        let mut tags = TagMap::new();
        tags.set_single("ALBUM ARTIST", artist);
        if !album.is_empty() {
            tags.set_single("ALBUM", album);
        }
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
    fn artwork_key_shares_album_key_and_separates_singles() {
        let t1 = make_track(1, "Daft Punk", "Discovery");
        let t2 = make_track(2, "daft punk", "discovery");
        assert_eq!(ArtworkKey::for_track(&t1), ArtworkKey::for_track(&t2));

        let s1 = make_track(10, "Burial", "");
        let s2 = make_track(11, "Burial", "");
        assert_ne!(ArtworkKey::for_track(&s1), ArtworkKey::for_track(&s2));
    }

    #[test]
    fn evict_oldest_removes_least_recently_used_entry() {
        let mut map = HashMap::new();
        map.insert(
            "a",
            CachedEntry {
                value: 1,
                dominant_rgb: None,
                last_used: 10,
            },
        );
        map.insert(
            "b",
            CachedEntry {
                value: 2,
                dominant_rgb: None,
                last_used: 3,
            },
        );
        map.insert(
            "c",
            CachedEntry {
                value: 3,
                dominant_rgb: None,
                last_used: 8,
            },
        );
        evict_oldest(&mut map);
        assert!(!map.contains_key("b"));
        assert_eq!(map.len(), 2);
    }

    #[test]
    fn inspect_selection_cover_detects_single_multiple_and_all_empty() {
        let (tx, _rx) = unbounded();
        let mut cache = ArtworkCache::new(tx);
        let a1 = make_track(1, "Artist A", "Album 1");
        let a2 = make_track(2, "Artist A", "Album 1");
        let b1 = make_track(3, "Artist B", "Album 2");

        // Same album -> Single
        assert_eq!(
            cache.inspect_selection_cover([&a1, &a2]),
            CoverSelectionState::Single(None)
        );
        // Distinct albums -> Multiple
        assert_eq!(
            cache.inspect_selection_cover([&a1, &b1]),
            CoverSelectionState::Multiple
        );
        // If all distinct keys failed to find cover art -> Single(None)
        cache.failed_thumbs.insert(ArtworkKey::for_track(&a1));
        cache.failed_thumbs.insert(ArtworkKey::for_track(&b1));
        assert_eq!(
            cache.inspect_selection_cover([&a1, &b1]),
            CoverSelectionState::Single(None)
        );
    }
}

