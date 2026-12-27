use super::runtime::send_bg;
use super::{ArtworkJobMsg, BgJobMsg};
use crate::color_utils::extract_dominant_accent;
use crate::image_focus::{DEFAULT_ARTIST_FOCUS, detect_focal_point};
use crossbeam_channel::Sender;
use eframe::egui::ColorImage;
use rb_library::cover_art::{extract_album_art, extract_embedded_artist_art};
use std::path::PathBuf;
use tracing::{debug, warn};

#[derive(Clone)]
pub(crate) enum BackdropSource {
    File(PathBuf),
    EmbeddedAudio(PathBuf),
    ArtistAudio { path: PathBuf, fallback_album: bool },
}

pub(crate) fn spawn_load_backdrop(
    generation: u64,
    source: BackdropSource,
    blur_px: f32,
    tx: Sender<BgJobMsg>,
) {
    super::runtime::spawn_worker(
        "rb-backdrop",
        tx,
        move |err| {
            warn!("Backdrop loader terminated with error: {err}");
            ArtworkJobMsg::BackdropLoaded {
                generation,
                image: None,
                ambient_image: None,
                accent_rgb: None,
                focus: DEFAULT_ARTIST_FOCUS,
                error: Some(err),
            }
            .into()
        },
        move |tx| {
            let (raw_bytes, warn_on_err) = match source {
                BackdropSource::File(ref p) => match std::fs::read(p) {
                    Ok(bytes) => (Some(bytes), None),
                    Err(e) => (
                        None,
                        Some(format!("Failed to read background image {}: {e}", p.display())),
                    ),
                },
                BackdropSource::EmbeddedAudio(ref p) => (extract_album_art(p), None),
                BackdropSource::ArtistAudio {
                    ref path,
                    fallback_album,
                } => {
                    let bytes = extract_embedded_artist_art(path)
                        .or_else(|| fallback_album.then(|| extract_album_art(path)).flatten());
                    (bytes, None)
                }
            };

            let Some(bytes) = raw_bytes else {
                send_bg(
                    tx,
                    ArtworkJobMsg::BackdropLoaded {
                        generation,
                        image: None,
                        ambient_image: None,
                        accent_rgb: None,
                        focus: DEFAULT_ARTIST_FOCUS,
                        error: warn_on_err,
                    },
                );
                return;
            };

            match decode_backdrop_bytes(&bytes, blur_px, 2560) {
                Ok((color_img, ambient_img, accent_rgb, focus)) => send_bg(
                    tx,
                    ArtworkJobMsg::BackdropLoaded {
                        generation,
                        image: Some(color_img),
                        ambient_image: Some(ambient_img),
                        accent_rgb,
                        focus,
                        error: None,
                    },
                ),
                Err(msg) => send_bg(
                    tx,
                    ArtworkJobMsg::BackdropLoaded {
                        generation,
                        image: None,
                        ambient_image: None,
                        accent_rgb: None,
                        focus: DEFAULT_ARTIST_FOCUS,
                        error: Some(msg),
                    },
                ),
            }
        },
    );
}

fn decode_backdrop_bytes(
    bytes: &[u8],
    blur_px: f32,
    max_side: u32,
) -> Result<(ColorImage, ColorImage, Option<[u8; 3]>, [f32; 2]), String> {
    let decoded = image::load_from_memory(bytes).map_err(|e| {
        debug!("Failed to decode backdrop image: {e}");
        format!("Invalid background image format: {e}")
    })?;
    let focus = detect_focal_point(&decoded);

    let sample = decoded.thumbnail(160, 160).to_rgba8();
    let sample_color = ColorImage::from_rgba_unmultiplied(
        [sample.width() as usize, sample.height() as usize],
        sample.as_raw(),
    );
    let accent_rgb = extract_dominant_accent(&sample_color);

    // Precompute a silky-smooth ambient wash for fullscreen Showcase fallback so album covers never
    // appear as blocky, stretched low-resolution thumbnails when the workspace blur setting is low.
    let ambient_src = decoded.resize(256, 256, image::imageops::FilterType::Triangle);
    let ambient_blurred = image::imageops::fast_blur(&ambient_src.to_rgba8(), 14.0);
    let ambient_img = ColorImage::from_rgba_unmultiplied(
        [ambient_blurred.width() as usize, ambient_blurred.height() as usize],
        ambient_blurred.as_raw(),
    );

    let blur = blur_px.clamp(0.0, 24.0);
    let final_rgba = if blur > 0.25 {
        let small = decoded.resize(420, 420, image::imageops::FilterType::Triangle);
        let small_rgba = small.to_rgba8();
        let sigma = (blur * 0.45).clamp(0.4, 12.0);
        image::imageops::fast_blur(&small_rgba, sigma)
    } else {
        let cap = max_side.max(64);
        let capped = if decoded.width() > cap || decoded.height() > cap {
            decoded.resize(cap, cap, image::imageops::FilterType::Triangle)
        } else {
            decoded
        };
        capped.to_rgba8()
    };

    let color_img = ColorImage::from_rgba_unmultiplied(
        [final_rgba.width() as usize, final_rgba.height() as usize],
        final_rgba.as_raw(),
    );
    Ok((color_img, ambient_img, accent_rgb, focus))
}

