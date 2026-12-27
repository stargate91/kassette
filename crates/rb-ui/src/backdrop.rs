use crate::artist_art::ArtistArtState;
use crate::jobs::{BackdropSource, BgJobMsg, spawn_load_backdrop};
use crate::image_focus::DEFAULT_ARTIST_FOCUS;
use crate::slideshow::{
    ArtistSlideshowTrack, compute_cover_uv, compute_cover_uv_with_focus, crossfade_alpha,
};
use crate::theme::{ThemeConfig, ThemeTokens, WorkspaceBackdropMode};
use crossbeam_channel::Sender;
use eframe::egui::{self, Color32, ColorImage, TextureHandle, TextureOptions, Vec2};
use rb_core::{Track, TrackId};
use std::path::{Path, PathBuf};
use std::time::Instant;

const CROSSFADE_SECS: f32 = 0.9;

#[derive(Clone, PartialEq, Eq)]
struct BackdropSignature {
    mode: WorkspaceBackdropMode,
    custom_path: Option<PathBuf>,
    track_id: Option<TrackId>,
    blur_half_px: u32,
    fallback_album: bool,
}

#[derive(Default)]
pub(crate) struct BackdropState {
    pub(crate) generation: u64,
    loaded_generation: u64,
    active_sig: Option<BackdropSignature>,
    pub(crate) texture: Option<TextureHandle>,
    ambient_texture: Option<TextureHandle>,
    prev_texture: Option<TextureHandle>,
    focus: [f32; 2],
    prev_focus: [f32; 2],
    crossfade_started: Option<Instant>,
    pub(crate) background_accent_rgb: Option<[u8; 3]>,
    slideshow: ArtistSlideshowTrack,
}

impl BackdropState {
    pub(crate) fn invalidate(&mut self) {
        self.active_sig = None;
        self.slideshow.reset();
    }

    pub(crate) fn sync(
        &mut self,
        ctx: &egui::Context,
        theme: &ThemeConfig,
        playing_track: Option<&Track>,
        artist_art: &mut ArtistArtState,
        bg_tx: &Sender<BgJobMsg>,
    ) {
        let blur_half_px = (theme.background_blur.clamp(0.0, 24.0) * 2.0).round() as u32;
        let next_sig = match theme.background_mode {
            WorkspaceBackdropMode::None => {
                self.slideshow.reset();
                BackdropSignature {
                    mode: WorkspaceBackdropMode::None,
                    custom_path: None,
                    track_id: None,
                    blur_half_px: 0,
                    fallback_album: false,
                }
            }
            WorkspaceBackdropMode::CustomImage => {
                self.slideshow.reset();
                BackdropSignature {
                    mode: WorkspaceBackdropMode::CustomImage,
                    custom_path: theme.background_image_path.clone(),
                    track_id: None,
                    blur_half_px,
                    fallback_album: false,
                }
            }
            WorkspaceBackdropMode::AmbientAlbumArt => {
                self.slideshow.reset();
                BackdropSignature {
                    mode: WorkspaceBackdropMode::AmbientAlbumArt,
                    custom_path: None,
                    track_id: playing_track.map(|t| t.id),
                    blur_half_px,
                    fallback_album: false,
                }
            }
            WorkspaceBackdropMode::ArtistArt => {
                let (artist_opt, bundle) = artist_art.resolve_for_track_cached(playing_track);
                let paths = bundle.all_slideshow_paths();
                let slide_path = self
                    .slideshow
                    .sync(ctx, artist_opt, paths, theme.artist_slideshow_secs)
                    .map(Path::to_path_buf);
                let fallback_tid = if slide_path.is_none() {
                    playing_track.map(|t| t.id)
                } else {
                    None
                };
                BackdropSignature {
                    mode: WorkspaceBackdropMode::ArtistArt,
                    custom_path: slide_path,
                    track_id: fallback_tid,
                    blur_half_px,
                    fallback_album: theme.artist_fallback_to_album,
                }
            }
        };

        if self.active_sig.as_ref() == Some(&next_sig) {
            return;
        }
        let chosen_artist_file = next_sig.custom_path.clone();
        self.active_sig = Some(next_sig);
        self.generation = self.generation.wrapping_add(1);

        let source = match theme.background_mode {
            WorkspaceBackdropMode::None => {
                self.loaded_generation = self.generation;
                self.texture = None;
                self.ambient_texture = None;
                self.prev_texture = None;
                self.crossfade_started = None;
                self.background_accent_rgb = None;
                return;
            }
            WorkspaceBackdropMode::CustomImage => match &theme.background_image_path {
                Some(path) if !path.as_os_str().is_empty() => BackdropSource::File(path.clone()),
                _ => {
                    self.loaded_generation = self.generation;
                    self.texture = None;
                    self.ambient_texture = None;
                    self.prev_texture = None;
                    self.crossfade_started = None;
                    self.background_accent_rgb = None;
                    return;
                }
            },
            WorkspaceBackdropMode::AmbientAlbumArt => match playing_track {
                Some(t) if !t.is_stream() => BackdropSource::EmbeddedAudio(t.path.clone()),
                _ => {
                    self.loaded_generation = self.generation;
                    self.texture = None;
                    self.ambient_texture = None;
                    self.prev_texture = None;
                    self.crossfade_started = None;
                    self.background_accent_rgb = None;
                    return;
                }
            },
            WorkspaceBackdropMode::ArtistArt => {
                if let Some(path) = chosen_artist_file {
                    BackdropSource::File(path)
                } else if let Some(t) = playing_track
                    && !t.is_stream()
                {
                    BackdropSource::ArtistAudio {
                        path: t.path.clone(),
                        fallback_album: theme.artist_fallback_to_album,
                    }
                } else {
                    self.loaded_generation = self.generation;
                    self.texture = None;
                    self.ambient_texture = None;
                    self.prev_texture = None;
                    self.crossfade_started = None;
                    self.background_accent_rgb = None;
                    return;
                }
            }
        };

        spawn_load_backdrop(
            self.generation,
            source,
            theme.background_blur,
            bg_tx.clone(),
        );
    }

    /// Returns the silky pre-blurred ambient wash texture if loaded (holding the previous valid
    /// texture during async reloads to avoid flickering).
    pub(crate) fn current_ambient_texture(&self) -> Option<&TextureHandle> {
        self.ambient_texture.as_ref().or(self.texture.as_ref())
    }

    pub(crate) fn on_loaded(
        &mut self,
        ctx: &egui::Context,
        generation: u64,
        image: Option<ColorImage>,
        ambient_image: Option<ColorImage>,
        accent_rgb: Option<[u8; 3]>,
        focus: [f32; 2],
    ) {
        if generation != self.generation {
            return;
        }
        self.loaded_generation = generation;
        self.background_accent_rgb = accent_rgb;
        if let Some(img) = image {
            self.prev_texture = self.texture.take();
            self.prev_focus = self.focus;
            self.texture = Some(ctx.load_texture(
                format!("kassette_workspace_backdrop_{generation}"),
                img,
                TextureOptions::LINEAR,
            ));
            self.ambient_texture = ambient_image.map(|amb| {
                ctx.load_texture(
                    format!("kassette_workspace_backdrop_ambient_{generation}"),
                    amb,
                    TextureOptions::LINEAR,
                )
            });
            self.focus = focus;
            self.crossfade_started = Some(Instant::now());
        } else {
            self.prev_texture = self.texture.take();
            self.prev_focus = self.focus;
            self.texture = None;
            self.ambient_texture = None;
            self.focus = DEFAULT_ARTIST_FOCUS;
            self.crossfade_started = None;
        }
    }

    /// Paints the workspace backdrop behind all panels and returns `true` if a texture was drawn.
    pub(crate) fn paint(&mut self, ctx: &egui::Context, tokens: &ThemeTokens, bass_pulse: f32) -> bool {
        if !tokens.has_backdrop {
            return false;
        }
        let Some(ref tex) = self.texture else {
            return false;
        };
        let screen = ctx.content_rect();
        if screen.width() <= 1.0 || screen.height() <= 1.0 {
            return false;
        }
        let p = ctx.layer_painter(egui::LayerId::background());
        p.rect_filled(screen, 0.0, tokens.bg_canvas);

        let pulse = bass_pulse.clamp(0.0, 1.0);
        let dim = tokens.backdrop_dim_overlay;
        let dim_alpha = if dim.a() > 0 && pulse > 0.005 {
            ((dim.a() as f32) * (1.0 - pulse * 0.28)).round().clamp(0.0, 255.0) as u8
        } else {
            dim.a()
        };
        let base_img_alpha = 255_u8.saturating_sub(dim_alpha);
        let is_artist_mode = self
            .active_sig
            .as_ref()
            .is_some_and(|s| s.mode == WorkspaceBackdropMode::ArtistArt);
        let cover_uv = |size: Vec2, res: [usize; 2], focus: [f32; 2]| {
            if is_artist_mode {
                compute_cover_uv_with_focus(size, res, focus[0], focus[1])
            } else {
                compute_cover_uv(size, res)
            }
        };

        let fade_t = crossfade_alpha(self.crossfade_started, CROSSFADE_SECS);
        if fade_t < 1.0 {
            ctx.request_repaint();
            if let Some(ref prev) = self.prev_texture {
                let prev_a = ((base_img_alpha as f32) * (1.0 - fade_t)).round() as u8;
                if prev_a > 0 {
                    let prev_uv = cover_uv(screen.size(), prev.resolution(), self.prev_focus);
                    p.image(
                        prev.id(),
                        screen,
                        prev_uv,
                        Color32::from_rgba_unmultiplied(255, 255, 255, prev_a),
                    );
                }
            }
            let cur_a = ((base_img_alpha as f32) * fade_t).round() as u8;
            if cur_a > 0 {
                let uv = cover_uv(screen.size(), tex.resolution(), self.focus);
                p.image(
                    tex.id(),
                    screen,
                    uv,
                    Color32::from_rgba_unmultiplied(255, 255, 255, cur_a),
                );
            }
        } else {
            self.prev_texture = None;
            self.crossfade_started = None;
            let uv = cover_uv(screen.size(), tex.resolution(), self.focus);
            p.image(
                tex.id(),
                screen,
                uv,
                Color32::from_rgba_unmultiplied(255, 255, 255, base_img_alpha),
            );
        }

        if pulse > 0.005 {
            let lift_alpha = (pulse * 18.0).round().clamp(0.0, 22.0) as u8;
            if lift_alpha > 0 {
                p.rect_filled(
                    screen,
                    0.0,
                    Color32::from_rgba_unmultiplied(
                        tokens.accent.r(),
                        tokens.accent.g(),
                        tokens.accent.b(),
                        lift_alpha,
                    ),
                );
            }
        }
        true
    }
}
