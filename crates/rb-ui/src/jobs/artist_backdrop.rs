use super::{ArtworkJobMsg, BgJobMsg};
use super::runtime::send_bg;
use crate::artist_art::ArtistImageKey;
use crate::color_utils::extract_dominant_accent;
use crossbeam_channel::Sender;
use eframe::egui::ColorImage;
use rb_library::artist_art::{ArtistArtIndex, save_artist_image_bytes, save_artist_image_file};
use rb_library::cover_art::{extract_album_art, extract_embedded_artist_art};
use rb_services::artist_fetch;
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
                    &tx,
                    ArtworkJobMsg::BackdropLoaded {
                        generation,
                        image: None,
                        accent_rgb: None,
                        error: warn_on_err,
                    },
                );
                return;
            };

            match decode_backdrop_bytes(&bytes, blur_px, 1920) {
                Ok((color_img, accent_rgb)) => send_bg(
                    &tx,
                    ArtworkJobMsg::BackdropLoaded {
                        generation,
                        image: Some(color_img),
                        accent_rgb,
                        error: None,
                    },
                ),
                Err(msg) => send_bg(
                    &tx,
                    ArtworkJobMsg::BackdropLoaded {
                        generation,
                        image: None,
                        accent_rgb: None,
                        error: Some(msg),
                    },
                ),
            }
        })
    {
        warn!("Failed to spawn backdrop loader thread: {e}");
    }
}

pub(crate) fn spawn_load_artist_image(key: ArtistImageKey, tx: Sender<BgJobMsg>) {
    if let Err(e) = std::thread::Builder::new()
        .name("rb-artist-img".into())
        .spawn(move || {
            let image = std::fs::read(&key.path)
                .ok()
                .and_then(|bytes| decode_backdrop_bytes(&bytes, 0.0, key.max_side).ok())
                .map(|(img, _)| img);
            send_bg(&tx, ArtworkJobMsg::ArtistImageLoaded { key, image });
        })
    {
        warn!("Failed to spawn artist image loader thread: {e}");
    }
}

pub(crate) fn spawn_scan_artist_art_folder(
    folder: PathBuf,
    gen_id: u64,
    tx: Sender<BgJobMsg>,
) {
    if let Err(e) = std::thread::Builder::new()
        .name("rb-artist-scan".into())
        .spawn(move || {
            let index = ArtistArtIndex::build(&folder);
            send_bg(&tx, ArtworkJobMsg::ArtistArtIndexReady { gen_id, index });
        })
    {
        warn!("Failed to spawn artist art index scan thread: {e}");
    }
}

pub(crate) fn spawn_save_artist_images(
    root: PathBuf,
    artist: String,
    files: Vec<PathBuf>,
    tx: Sender<BgJobMsg>,
) {
    let err_artist = artist.clone();
    super::runtime::spawn_worker(
        "rb-artist-save",
        tx,
        move |err| {
            ArtworkJobMsg::ArtistArtSaved {
                artist: err_artist.clone(),
                saved_paths: Vec::new(),
                errors: vec![err],
            }
            .into()
        },
        move |tx| {
            let mut saved_paths = Vec::new();
            let mut errors = Vec::new();
            for src in files {
                match save_artist_image_file(&root, &artist, &src) {
                    Ok(dest) => saved_paths.push(dest),
                    Err(e) => errors.push(e),
                }
            }
            send_bg(
                tx,
                ArtworkJobMsg::ArtistArtSaved {
                    artist,
                    saved_paths,
                    errors,
                },
            );
        },
    );
}

pub(crate) fn spawn_fetch_artist_art(
    root: PathBuf,
    artist: String,
    auto: bool,
    tx: Sender<BgJobMsg>,
) {
    let err_artist = artist.clone();
    super::runtime::spawn_worker(
        "rb-artist-fetch",
        tx,
        move |err| {
            ArtworkJobMsg::ArtistArtFetched {
                artist: err_artist.clone(),
                saved_path: None,
                error: Some(err),
                auto,
            }
            .into()
        },
        move |tx| {
            let (saved_path, error) = match artist_fetch::fetch_artist_image(&artist) {
                Ok(Some(bytes)) => match save_artist_image_bytes(&root, &artist, &bytes) {
                    Ok(dest) => (Some(dest), None),
                    Err(e) => (None, Some(e)),
                },
                Ok(None) => (None, None),
                Err(e) => (None, Some(e)),
            };
            send_bg(
                tx,
                ArtworkJobMsg::ArtistArtFetched {
                    artist,
                    saved_path,
                    error,
                    auto,
                },
            );
        },
    );
}

fn decode_backdrop_bytes(
    bytes: &[u8],
    blur_px: f32,
    max_side: u32,
) -> Result<(ColorImage, Option<[u8; 3]>), String> {
    let decoded = image::load_from_memory(bytes).map_err(|e| {
        debug!("Failed to decode backdrop image: {e}");
        format!("Invalid background image format: {e}")
    })?;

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
    Ok((color_img, accent_rgb))
}

