use crate::backdrop::compute_cover_uv;
use crate::jobs::{BgJobMsg, spawn_load_artist_image, spawn_scan_artist_art_folder};
use crossbeam_channel::Sender;
use eframe::egui::{self, ColorImage, Pos2, Rect, TextureHandle, TextureOptions, Vec2};
use rb_core::Track;
use rb_library::artist_art::{
    ArtistArtBundle, ArtistArtIndex, normalize_artist_key, primary_artist_for_art,
    resolve_artist_art,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const MAX_ARTIST_TEXTURES: usize = 32;
const CROSSFADE_SECS: f32 = 0.9;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct ArtistImageKey {
    pub(crate) path: PathBuf,
    pub(crate) max_side: u32,
}

struct CachedArtistTex {
    tex: TextureHandle,
    last_used: u64,
}

/// Owns the artist image folder index, async texture cache, and fullscreen theater slideshow state.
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

    // Fullscreen theater sharp artist slideshow state:
    theater_artist: Option<String>,
    theater_slides: Vec<PathBuf>,
    theater_idx: usize,
    theater_next_slide_at: Option<Instant>,
    theater_shown_path: Option<PathBuf>,
    theater_prev_tex: Option<TextureHandle>,
    theater_fade_started: Option<Instant>,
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
            theater_artist: None,
            theater_slides: Vec::new(),
            theater_idx: 0,
            theater_next_slide_at: None,
            theater_shown_path: None,
            theater_prev_tex: None,
            theater_fade_started: None,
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
        self.reset_theater_state();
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
            self.reset_theater_state();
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
        self.reset_theater_state();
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

    fn reset_theater_state(&mut self) {
        self.theater_artist = None;
        self.theater_slides.clear();
        self.theater_idx = 0;
        self.theater_next_slide_at = None;
        self.theater_shown_path = None;
        self.theater_prev_tex = None;
        self.theater_fade_started = None;
    }

    /// Updates and returns `(current_texture, prev_texture, crossfade_alpha)` for fullscreen Theater mode.
    pub(crate) fn sync_theater_slides(
        &mut self,
        ctx: &egui::Context,
        track: Option<&Track>,
        slideshow_secs: u64,
        bg_tx: &Sender<BgJobMsg>,
    ) -> (Option<TextureHandle>, Option<TextureHandle>, f32) {
        let (artist_opt, bundle) = self.resolve_for_track(track);
        let slides = bundle.backdrop_paths().to_vec();
        let interval_secs = slideshow_secs.max(12);
        let now = Instant::now();

        if artist_opt != self.theater_artist || slides != self.theater_slides {
            self.theater_artist = artist_opt;
            self.theater_slides = slides;
            self.theater_idx = 0;
            self.theater_next_slide_at = if self.theater_slides.len() > 1 {
                Some(now + Duration::from_secs(interval_secs))
            } else {
                None
            };
        } else if self.theater_slides.len() > 1 {
            if let Some(due) = self.theater_next_slide_at {
                if now >= due {
                    self.theater_idx = (self.theater_idx + 1) % self.theater_slides.len();
                    self.theater_next_slide_at = Some(now + Duration::from_secs(interval_secs));
                } else {
                    ctx.request_repaint_after(due - now);
                }
            } else {
                self.theater_next_slide_at = Some(now + Duration::from_secs(interval_secs));
            }
        }

        let target_path = self
            .theater_slides
            .get(self.theater_idx)
            .cloned();
        let cur_tex = target_path.as_ref().and_then(|p| {
            self.get_or_request_image(bg_tx, p, 1920).cloned()
        });

        if let (Some(target), Some(_)) = (&target_path, &cur_tex)
            && self.theater_shown_path.as_ref() != Some(target)
        {
            if let Some(prev_p) = self.theater_shown_path.as_ref() {
                let prev_key = ArtistImageKey {
                    path: prev_p.clone(),
                    max_side: 1920,
                };
                self.theater_prev_tex = self.textures.get(&prev_key).map(|e| e.tex.clone());
                self.theater_fade_started = self.theater_prev_tex.as_ref().map(|_| now);
            }
            self.theater_shown_path = Some(target.clone());
        } else if target_path.is_none() {
            self.theater_shown_path = None;
            self.theater_prev_tex = None;
            self.theater_fade_started = None;
        }

        let alpha = crossfade_alpha(self.theater_fade_started, CROSSFADE_SECS);
        if alpha >= 1.0 {
            self.theater_prev_tex = None;
            self.theater_fade_started = None;
        } else if self.theater_prev_tex.is_some() {
            ctx.request_repaint();
        }

        (cur_tex, self.theater_prev_tex.clone(), alpha)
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

/// Computes an ease-out crossfade progress in `[0.0, 1.0]`.
pub(crate) fn crossfade_alpha(started: Option<Instant>, duration_secs: f32) -> f32 {
    let Some(start) = started else {
        return 1.0;
    };
    let dur = duration_secs.max(0.05);
    let linear = (start.elapsed().as_secs_f32() / dur).clamp(0.0, 1.0);
    // Smoothstep ease
    linear * linear * (3.0 - 2.0 * linear)
}

/// Applies a gentle continuous zoom and pan to `compute_cover_uv` for Theater fullscreen backdrops.
/// Always stays strictly within `[0.0, 1.0]`.
pub(crate) fn compute_ken_burns_uv(
    container_size: Vec2,
    image_size: [usize; 2],
    time_secs: f64,
) -> Rect {
    let base = compute_cover_uv(container_size, image_size);
    let bw = base.width().max(0.02);
    let bh = base.height().max(0.02);
    let phase = time_secs * 0.22;
    let zoom_frac = 0.045 * (0.5 - 0.5 * phase.cos()) as f32;
    let w = (bw * (1.0 - zoom_frac)).max(0.01);
    let h = (bh * (1.0 - zoom_frac)).max(0.01);

    let slack_x = (bw - w).max(0.0);
    let slack_y = (bh - h).max(0.0);
    let pan_x = (0.5 + 0.5 * (time_secs * 0.14).sin()) as f32;
    let pan_y = (0.5 + 0.5 * (time_secs * 0.11 + 1.1).cos()) as f32;

    let min_x = (base.min.x + slack_x * pan_x).clamp(0.0, 1.0 - w);
    let min_y = (base.min.y + slack_y * pan_y).clamp(0.0, 1.0 - h);
    Rect::from_min_max(
        Pos2::new(min_x, min_y),
        Pos2::new((min_x + w).min(1.0), (min_y + h).min(1.0)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ken_burns_uv_remains_within_unit_bounds_across_cycle() {
        for step in 0..40 {
            let t = step as f64 * 0.75;
            let uv = compute_ken_burns_uv(Vec2::new(1920.0, 1080.0), [1600, 1200], t);
            assert!(uv.min.x >= 0.0 && uv.min.y >= 0.0);
            assert!(uv.max.x <= 1.0 && uv.max.y <= 1.0);
            assert!(uv.width() > 0.0 && uv.height() > 0.0);
        }
    }

    #[test]
    fn crossfade_alpha_returns_one_when_unstarted() {
        assert_eq!(crossfade_alpha(None, 0.9), 1.0);
    }
}

