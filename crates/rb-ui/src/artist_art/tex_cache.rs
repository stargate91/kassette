use crate::jobs::ArtistImageSender;
use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use tracing::warn;

const MAX_ARTIST_THUMBS: usize = 128;
const MAX_ARTIST_LARGE: usize = 4;
const ARTIST_THUMB_SIDE_LIMIT: u32 = 256;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct ArtistImageKey {
    pub(crate) path: PathBuf,
    pub(crate) max_side: u32,
}

struct CachedArtistTex {
    tex: TextureHandle,
    ambient: Option<TextureHandle>,
    last_used: u64,
    focus: [f32; 2],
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

    fn get_cached(&self, key: &ArtistImageKey) -> Option<&CachedArtistTex> {
        self.map.get(key)
    }

    fn touch_and_get(&mut self, key: &ArtistImageKey, tick: u64) -> Option<&CachedArtistTex> {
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
            return self.map.get(key);
        }
        None
    }

    fn insert(
        &mut self,
        key: ArtistImageKey,
        tex: TextureHandle,
        ambient: Option<TextureHandle>,
        focus: [f32; 2],
        tick: u64,
    ) {
        if self.map.len() >= self.max_entries && !self.map.contains_key(&key) {
            evict_oldest_artist_tex(&mut self.map, &mut self.lru_order);
        }
        self.lru_order.push_back((key.clone(), tick));
        self.map.insert(
            key,
            CachedArtistTex {
                tex,
                ambient,
                last_used: tick,
                focus,
            },
        );
    }
}

/// Owns the split LRU GPU texture caches (`thumbs` and `large`) and async decode request tracking.
pub(crate) struct ArtistTextureCache {
    thumbs: TexCachePool,
    large: TexCachePool,
    pending: HashSet<ArtistImageKey>,
    failed: HashSet<ArtistImageKey>,
    tick: u64,
    req_tx: Option<ArtistImageSender>,
}

impl Default for ArtistTextureCache {
    fn default() -> Self {
        Self::new(None)
    }
}

impl ArtistTextureCache {
    pub(crate) fn new(req_tx: Option<ArtistImageSender>) -> Self {
        Self {
            thumbs: TexCachePool::new(MAX_ARTIST_THUMBS),
            large: TexCachePool::new(MAX_ARTIST_LARGE),
            pending: HashSet::new(),
            failed: HashSet::new(),
            tick: 1,
            req_tx,
        }
    }

    pub(crate) fn begin_frame(&mut self) {
        self.tick = self.tick.saturating_add(1);
    }

    pub(crate) fn clear_failed(&mut self) {
        self.failed.clear();
    }

    pub(crate) fn is_image_failed(&self, path: &Path, max_side: u32) -> bool {
        let key = ArtistImageKey {
            path: path.to_path_buf(),
            max_side,
        };
        self.failed.contains(&key)
    }

    pub(crate) fn get_cached_theater_image(
        &self,
        path: &Path,
        max_side: u32,
    ) -> Option<(TextureHandle, Option<TextureHandle>, [f32; 2])> {
        let key = ArtistImageKey {
            path: path.to_path_buf(),
            max_side,
        };
        let pool = if max_side <= ARTIST_THUMB_SIDE_LIMIT {
            &self.thumbs
        } else {
            &self.large
        };
        pool.get_cached(&key)
            .map(|e| (e.tex.clone(), e.ambient.clone(), e.focus))
    }

    pub(crate) fn get_or_request_image(
        &mut self,
        path: &Path,
        max_side: u32,
    ) -> Option<&TextureHandle> {
        self.get_or_request_image_with_focus(path, max_side)
            .map(|(tex, _)| tex)
    }

    pub(crate) fn get_or_request_image_with_focus(
        &mut self,
        path: &Path,
        max_side: u32,
    ) -> Option<(&TextureHandle, [f32; 2])> {
        let key = ArtistImageKey {
            path: path.to_path_buf(),
            max_side,
        };
        let hit = {
            let pool = if max_side <= ARTIST_THUMB_SIDE_LIMIT {
                &mut self.thumbs
            } else {
                &mut self.large
            };
            pool.touch_and_get(&key, self.tick).is_some()
        };
        if hit {
            let pool = if max_side <= ARTIST_THUMB_SIDE_LIMIT {
                &self.thumbs
            } else {
                &self.large
            };
            return pool.get_cached(&key).map(|e| (&e.tex, e.focus));
        }
        self.queue_image_request(key);
        None
    }

    pub(crate) fn get_or_request_theater_image(
        &mut self,
        path: &Path,
        max_side: u32,
    ) -> Option<(TextureHandle, Option<TextureHandle>, [f32; 2])> {
        let key = ArtistImageKey {
            path: path.to_path_buf(),
            max_side,
        };
        let pool = if max_side <= ARTIST_THUMB_SIDE_LIMIT {
            &mut self.thumbs
        } else {
            &mut self.large
        };
        if let Some(entry) = pool.touch_and_get(&key, self.tick) {
            return Some((entry.tex.clone(), entry.ambient.clone(), entry.focus));
        }
        self.queue_image_request(key);
        None
    }

    fn queue_image_request(&mut self, key: ArtistImageKey) {
        let mut channel_closed = false;
        if !self.pending.contains(&key)
            && !self.failed.contains(&key)
            && let Some(ref req_tx) = self.req_tx
        {
            match req_tx.send(key.clone()) {
                Ok(evicted) => {
                    if let Some(ev_key) = evicted {
                        self.pending.remove(&ev_key);
                    }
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
    }

    pub(crate) fn on_image_loaded(
        &mut self,
        ctx: &egui::Context,
        key: ArtistImageKey,
        image: Option<ColorImage>,
        ambient: Option<ColorImage>,
        focus: [f32; 2],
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
        let ambient_tex = ambient.map(|aimg| {
            let amb_name = format!("artist_art_amb_{}_{}", key.max_side, key.path.display());
            ctx.load_texture(amb_name, aimg, TextureOptions::LINEAR)
        });
        let pool = if key.max_side <= ARTIST_THUMB_SIDE_LIMIT {
            &mut self.thumbs
        } else {
            &mut self.large
        };
        pool.insert(key, tex, ambient_tex, focus, self.tick);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_lru_pools_have_high_thumb_capacity_and_separate_large_eviction() {
        let ctx = egui::Context::default();
        let mut cache = ArtistTextureCache::default();

        for i in 0..40_usize {
            let key = ArtistImageKey {
                path: PathBuf::from(format!("/art/thumb_{i}.jpg")),
                max_side: 256,
            };
            let img = ColorImage::filled([2, 2], egui::Color32::WHITE);
            cache.on_image_loaded(&ctx, key, Some(img), None, [0.5, 0.18]);
        }
        assert_eq!(cache.thumbs.map.len(), 40);

        for i in 0..(MAX_ARTIST_LARGE + 4) {
            let key = ArtistImageKey {
                path: PathBuf::from(format!("/art/bg_{i}.jpg")),
                max_side: 1920,
            };
            let img = ColorImage::filled([2, 2], egui::Color32::BLACK);
            cache.on_image_loaded(&ctx, key, Some(img), None, [0.5, 0.18]);
        }
        assert_eq!(cache.large.map.len(), MAX_ARTIST_LARGE);
        assert_eq!(cache.thumbs.map.len(), 40);
    }
}

