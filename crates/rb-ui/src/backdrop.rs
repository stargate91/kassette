use crate::jobs::{BackdropSource, BgJobMsg, spawn_load_backdrop};
use crate::theme::{ThemeConfig, ThemeTokens, WorkspaceBackdropMode};
use crossbeam_channel::Sender;
use eframe::egui::{self, Color32, ColorImage, Pos2, Rect, TextureHandle, TextureOptions, Vec2};
use rb_core::{Track, TrackId};
use std::path::PathBuf;

#[derive(Clone, PartialEq, Eq)]
struct BackdropSignature {
    mode: WorkspaceBackdropMode,
    custom_path: Option<PathBuf>,
    track_id: Option<TrackId>,
    blur_half_px: u32,
}

#[derive(Default)]
pub(crate) struct BackdropState {
    pub(crate) generation: u64,
    active_sig: Option<BackdropSignature>,
    pub(crate) texture: Option<TextureHandle>,
    pub(crate) background_accent_rgb: Option<[u8; 3]>,
}

impl BackdropState {
    pub(crate) fn invalidate(&mut self) {
        self.active_sig = None;
    }

    pub(crate) fn sync(
        &mut self,
        theme: &ThemeConfig,
        playing_track: Option<&Track>,
        bg_tx: &Sender<BgJobMsg>,
    ) {
        let blur_half_px = (theme.background_blur.clamp(0.0, 24.0) * 2.0).round() as u32;
        let next_sig = match theme.background_mode {
            WorkspaceBackdropMode::None => BackdropSignature {
                mode: WorkspaceBackdropMode::None,
                custom_path: None,
                track_id: None,
                blur_half_px: 0,
            },
            WorkspaceBackdropMode::CustomImage => BackdropSignature {
                mode: WorkspaceBackdropMode::CustomImage,
                custom_path: theme.background_image_path.clone(),
                track_id: None,
                blur_half_px,
            },
            WorkspaceBackdropMode::AmbientAlbumArt => BackdropSignature {
                mode: WorkspaceBackdropMode::AmbientAlbumArt,
                custom_path: None,
                track_id: playing_track.map(|t| t.id),
                blur_half_px,
            },
        };

        if self.active_sig.as_ref() == Some(&next_sig) {
            return;
        }
        self.active_sig = Some(next_sig);
        self.generation = self.generation.wrapping_add(1);

        let source = match theme.background_mode {
            WorkspaceBackdropMode::None => {
                self.texture = None;
                self.background_accent_rgb = None;
                return;
            }
            WorkspaceBackdropMode::CustomImage => match &theme.background_image_path {
                Some(path) if !path.as_os_str().is_empty() => BackdropSource::File(path.clone()),
                _ => {
                    self.texture = None;
                    self.background_accent_rgb = None;
                    return;
                }
            },
            WorkspaceBackdropMode::AmbientAlbumArt => match playing_track {
                Some(t) if !t.is_stream() => BackdropSource::EmbeddedAudio(t.path.clone()),
                _ => {
                    self.texture = None;
                    self.background_accent_rgb = None;
                    return;
                }
            },
        };

        spawn_load_backdrop(
            self.generation,
            source,
            theme.background_blur,
            bg_tx.clone(),
        );
    }

    pub(crate) fn on_loaded(
        &mut self,
        ctx: &egui::Context,
        generation: u64,
        image: Option<ColorImage>,
        accent_rgb: Option<[u8; 3]>,
    ) {
        if generation != self.generation {
            return;
        }
        self.background_accent_rgb = accent_rgb;
        self.texture = image
            .map(|img| ctx.load_texture("kassette_workspace_backdrop", img, TextureOptions::LINEAR));
    }

    /// Paints the workspace backdrop behind all panels and returns `true` if a texture was drawn.
    pub(crate) fn paint(&self, ctx: &egui::Context, tokens: &ThemeTokens, bass_pulse: f32) -> bool {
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
        let uv = compute_cover_uv(screen.size(), tex.resolution());
        let p = ctx.layer_painter(egui::LayerId::background());
        p.rect_filled(screen, 0.0, tokens.bg_canvas);

        let pulse = bass_pulse.clamp(0.0, 1.0);
        let dim = tokens.backdrop_dim_overlay;
        let dim_alpha = if dim.a() > 0 && pulse > 0.005 {
            ((dim.a() as f32) * (1.0 - pulse * 0.28)).round().clamp(0.0, 255.0) as u8
        } else {
            dim.a()
        };
        let img_alpha = 255_u8.saturating_sub(dim_alpha);
        p.image(
            tex.id(),
            screen,
            uv,
            Color32::from_rgba_unmultiplied(255, 255, 255, img_alpha),
        );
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

/// Computes normalized Cover-fit UVs in `[0, 1]` so an image fills `container_size` without distortion.
pub(crate) fn compute_cover_uv(container_size: Vec2, image_size: [usize; 2]) -> Rect {
    let cw = container_size.x.max(1.0);
    let ch = container_size.y.max(1.0);
    let iw = image_size[0].max(1) as f32;
    let ih = image_size[1].max(1) as f32;

    let container_aspect = cw / ch;
    let image_aspect = iw / ih;

    if image_aspect > container_aspect {
        let frac = (container_aspect / image_aspect).clamp(0.01, 1.0);
        let pad = (1.0 - frac) * 0.5;
        Rect::from_min_max(Pos2::new(pad, 0.0), Pos2::new(1.0 - pad, 1.0))
    } else {
        let frac = (image_aspect / container_aspect).clamp(0.01, 1.0);
        let pad = (1.0 - frac) * 0.5;
        Rect::from_min_max(Pos2::new(0.0, pad), Pos2::new(1.0, 1.0 - pad))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_cover_uv_preserves_aspect_ratio() {
        // Wide 2:1 image inside square 1:1 container crops left/right symmetrically to 0.25..0.75
        let uv_wide = compute_cover_uv(Vec2::new(500.0, 500.0), [2000, 1000]);
        assert!((uv_wide.min.x - 0.25).abs() < 1e-4);
        assert!((uv_wide.max.x - 0.75).abs() < 1e-4);
        assert_eq!(uv_wide.min.y, 0.0);
        assert_eq!(uv_wide.max.y, 1.0);

        // Square 1:1 image inside wide 2:1 container crops top/bottom symmetrically to 0.25..0.75
        let uv_tall = compute_cover_uv(Vec2::new(1000.0, 500.0), [800, 800]);
        assert_eq!(uv_tall.min.x, 0.0);
        assert_eq!(uv_tall.max.x, 1.0);
        assert!((uv_tall.min.y - 0.25).abs() < 1e-4);
        assert!((uv_tall.max.y - 0.75).abs() < 1e-4);
    }
}
