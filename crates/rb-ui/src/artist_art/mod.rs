mod catalog;
mod tex_cache;

pub(crate) use catalog::ArtistArtCatalog;
pub(crate) use tex_cache::{ArtistImageKey, ArtistTextureCache};

use crate::jobs::{ArtistImageSender, BgJobMsg};
use crossbeam_channel::Sender;
use eframe::egui::{self, ColorImage, TextureHandle};
use rb_core::Track;
use rb_library::artist_art::{ArtistArtBundle, ArtistArtIndex};
use std::path::{Path, PathBuf};

/// Coordinates the non-UI artist art index/fetch catalog with the GPU texture LRU cache.
#[derive(Default)]
pub(crate) struct ArtistArtState {
    pub(crate) catalog: ArtistArtCatalog,
    pub(crate) textures: ArtistTextureCache,
}

impl ArtistArtState {
    pub(crate) fn new(req_tx: Option<ArtistImageSender>) -> Self {
        Self {
            catalog: ArtistArtCatalog::new(req_tx.clone()),
            textures: ArtistTextureCache::new(req_tx),
        }
    }

    pub(crate) fn begin_frame(&mut self) {
        self.textures.begin_frame();
    }

    pub(crate) fn sync_folder(&mut self, folder: Option<&PathBuf>, bg_tx: &Sender<BgJobMsg>) {
        if self.catalog.sync_folder(folder, bg_tx) {
            self.textures.clear_failed();
        }
    }

    pub(crate) fn invalidate_folder_index(&mut self) {
        self.catalog.invalidate_folder_index();
        self.textures.clear_failed();
    }

    pub(crate) fn on_index_ready(&mut self, gen_id: u64, index: ArtistArtIndex) {
        if self.catalog.on_index_ready(gen_id, index) {
            self.textures.clear_failed();
        }
    }

    pub(crate) fn on_companion_loaded(&mut self, album_dir: PathBuf, bundle: ArtistArtBundle) {
        self.catalog.on_companion_loaded(album_dir, bundle);
    }

    pub(crate) fn on_saved_images(&mut self, artist: &str, paths: Vec<PathBuf>) {
        if self.catalog.on_saved_images(artist, paths) {
            self.textures.clear_failed();
        }
    }

    pub(crate) fn finish_fetch(&mut self, artist: &str, saved_paths: Vec<PathBuf>) {
        if self.catalog.finish_fetch(artist, saved_paths) {
            self.textures.clear_failed();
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
        let got_one = self
            .catalog
            .on_batch_progress(gen_id, artist, saved_paths, done, total);
        if got_one {
            self.textures.clear_failed();
        }
        got_one
    }

    pub(crate) fn on_batch_done(&mut self, gen_id: u64) -> bool {
        self.catalog.on_batch_done(gen_id)
    }

    pub(crate) fn batch_status(&self) -> Option<(usize, usize, usize)> {
        self.catalog.batch_status()
    }

    pub(crate) fn is_fetching(&self, artist: &str) -> bool {
        self.catalog.is_fetching(artist)
    }

    pub(crate) fn resolve_portrait_cached(
        &mut self,
        artist: &str,
        sample_track: Option<&Track>,
    ) -> Option<PathBuf> {
        self.catalog.resolve_portrait_cached(artist, sample_track)
    }

    pub(crate) fn resolve_bundle_cached(
        &mut self,
        artist: &str,
        sample_track: Option<&Track>,
    ) -> ArtistArtBundle {
        self.catalog.resolve_bundle_cached(artist, sample_track)
    }

    pub(crate) fn resolve_any_for_track(&self, track: &Track) -> bool {
        self.catalog.resolve_any_for_track(track)
    }

    pub(crate) fn resolve_for_track_cached(
        &mut self,
        track: Option<&Track>,
    ) -> (Option<String>, ArtistArtBundle) {
        self.catalog.resolve_for_track_cached(track)
    }

    pub(crate) fn is_image_failed(&self, path: &Path, max_side: u32) -> bool {
        self.textures.is_image_failed(path, max_side)
    }

    pub(crate) fn get_cached_theater_image(
        &self,
        path: &Path,
        max_side: u32,
    ) -> Option<(TextureHandle, Option<TextureHandle>, [f32; 2])> {
        self.textures.get_cached_theater_image(path, max_side)
    }

    pub(crate) fn get_or_request_image(
        &mut self,
        path: &Path,
        max_side: u32,
    ) -> Option<&TextureHandle> {
        self.textures.get_or_request_image(path, max_side)
    }

    pub(crate) fn get_or_request_image_with_focus(
        &mut self,
        path: &Path,
        max_side: u32,
    ) -> Option<(&TextureHandle, [f32; 2])> {
        self.textures.get_or_request_image_with_focus(path, max_side)
    }

    pub(crate) fn get_or_request_theater_image(
        &mut self,
        path: &Path,
        max_side: u32,
    ) -> Option<(TextureHandle, Option<TextureHandle>, [f32; 2])> {
        self.textures.get_or_request_theater_image(path, max_side)
    }

    pub(crate) fn on_image_loaded(
        &mut self,
        ctx: &egui::Context,
        key: ArtistImageKey,
        image: Option<ColorImage>,
        ambient: Option<ColorImage>,
        focus: [f32; 2],
    ) {
        self.textures.on_image_loaded(ctx, key, image, ambient, focus);
    }
}

