use super::BgJobMsg;
use super::runtime::send_bg;
use crate::artwork_cache::ArtworkKey;
use crate::color_utils::extract_dominant_accent;
use crossbeam_channel::{Sender, unbounded};
use eframe::egui::ColorImage;
use rb_core::TrackId;
use rb_library::cover_art::extract_album_art;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tracing::{debug, error, warn};

pub(crate) enum ArtworkRequest {
    Thumb { key: Arc<ArtworkKey>, path: PathBuf },
    Full { track_id: TrackId, path: PathBuf },
}

#[derive(Clone)]
pub(crate) enum BackdropSource {
    File(PathBuf),
    EmbeddedAudio(PathBuf),
}

/// Spawns the shared artwork decode worker pool and returns the request channel sender.
pub(crate) fn spawn_artwork_workers(bg_tx: Sender<BgJobMsg>) -> Sender<ArtworkRequest> {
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
                            let (image, dominant_rgb) = match decode_thumb(&path) {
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
    req_tx
}

pub(crate) fn spawn_load_backdrop(
    generation: u64,
    source: BackdropSource,
    blur_px: f32,
    tx: Sender<BgJobMsg>,
) {
    if let Err(e) = std::thread::Builder::new()
        .name("rb-backdrop".into())
        .spawn(move || {
            let (raw_bytes, warn_on_err) = match source {
                BackdropSource::File(ref p) => match std::fs::read(p) {
                    Ok(bytes) => (Some(bytes), None),
                    Err(e) => (
                        None,
                        Some(format!("Failed to read background image {}: {e}", p.display())),
                    ),
                },
                BackdropSource::EmbeddedAudio(ref p) => (extract_album_art(p), None),
            };

            let Some(bytes) = raw_bytes else {
                send_bg(
                    &tx,
                    BgJobMsg::BackdropLoaded {
                        generation,
                        image: None,
                        accent_rgb: None,
                        error: warn_on_err,
                    },
                );
                return;
            };

            let decoded = match image::load_from_memory(&bytes) {
                Ok(img) => img,
                Err(e) => {
                    debug!("Failed to decode backdrop image: {e}");
                    send_bg(
                        &tx,
                        BgJobMsg::BackdropLoaded {
                            generation,
                            image: None,
                            accent_rgb: None,
                            error: Some(format!("Invalid background image format: {e}")),
                        },
                    );
                    return;
                }
            };

            let sample = decoded.thumbnail(160, 160).to_rgba8();
            let sample_color = ColorImage::from_rgba_unmultiplied(
                [sample.width() as usize, sample.height() as usize],
                sample.as_raw(),
            );
            let accent_rgb = extract_dominant_accent(&sample_color);

            let blur = blur_px.clamp(0.0, 24.0);
            let final_rgba = if blur > 0.25 {
                let small = decoded.resize(420, 420, image::imageops::FilterType::Triangle);
                let small_rgba = small.to_rgba8();
                let sigma = (blur * 0.45).clamp(0.4, 12.0);
                image::imageops::fast_blur(&small_rgba, sigma)
            } else {
                let capped = if decoded.width() > 1920 || decoded.height() > 1920 {
                    decoded.resize(1920, 1920, image::imageops::FilterType::Triangle)
                } else {
                    decoded
                };
                capped.to_rgba8()
            };

            let color_img = ColorImage::from_rgba_unmultiplied(
                [final_rgba.width() as usize, final_rgba.height() as usize],
                final_rgba.as_raw(),
            );
            send_bg(
                &tx,
                BgJobMsg::BackdropLoaded {
                    generation,
                    image: Some(color_img),
                    accent_rgb,
                    error: None,
                },
            );
        })
    {
        warn!("Failed to spawn backdrop loader thread: {e}");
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

