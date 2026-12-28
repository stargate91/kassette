use super::lifo_pool::{LifoSender, spawn_lifo_workers};
use super::{ArtworkJobMsg, BgJobMsg};
use crate::artist_art::ArtistImageKey;
use crate::image_focus::{DEFAULT_ARTIST_FOCUS, detect_focal_point};
use crossbeam_channel::Sender;
use eframe::egui::ColorImage;
use rb_library::artist_art::discover_companion_artist_art_in_dir;
use std::path::PathBuf;
use tracing::debug;

pub(crate) type ArtistImageSender = LifoSender<ArtistImageKey>;
pub(crate) type ArtistCompanionSender = LifoSender<PathBuf>;

/// Spawns bounded LIFO worker pools for artist portrait decoding and companion-art discovery
/// so visible viewport cards are serviced first without disk `read_dir` blocking image decoding.
pub(crate) fn spawn_artist_image_workers(
    bg_tx: Sender<BgJobMsg>,
) -> (ArtistImageSender, ArtistCompanionSender) {
    let img_tx = bg_tx.clone();
    let (image_sender, _img_joins) = spawn_lifo_workers(
        "rb-artist-img",
        "Artist image queue",
        2,
        128,
        move |_| img_tx.clone(),
        |tx, key: ArtistImageKey| {
            let (image, ambient, focus) = match std::fs::read(&key.path) {
                Ok(bytes) => decode_artist_image_bytes(&bytes, key.max_side),
                Err(e) => {
                    tracing::warn!(
                        "Failed reading artist image '{}': {e}",
                        key.path.display()
                    );
                    (None, None, DEFAULT_ARTIST_FOCUS)
                }
            };
            tx.send(
                ArtworkJobMsg::ArtistImageLoaded {
                    key,
                    image,
                    ambient,
                    focus,
                }
                .into(),
            )
            .is_ok()
        },
    );
    let (companion_sender, _comp_joins) = spawn_lifo_workers(
        "rb-artist-dir",
        "Artist companion queue",
        1,
        128,
        move |_| bg_tx.clone(),
        |tx, album_dir: PathBuf| {
            let bundle = discover_companion_artist_art_in_dir(&album_dir);
            tx.send(ArtworkJobMsg::CompanionArtLoaded { album_dir, bundle }.into())
                .is_ok()
        },
    );
    (image_sender, companion_sender)
}

fn build_ambient_color_image(decoded: &image::DynamicImage) -> ColorImage {
    let small = decoded.resize(160, 160, image::imageops::FilterType::Triangle);
    let blurred = image::imageops::fast_blur(&small.to_rgba8(), 10.0);
    ColorImage::from_rgba_unmultiplied(
        [blurred.width() as usize, blurred.height() as usize],
        blurred.as_raw(),
    )
}

fn decode_artist_image_bytes(
    bytes: &[u8],
    max_side: u32,
) -> (Option<ColorImage>, Option<ColorImage>, [f32; 2]) {
    let decoded = match image::load_from_memory(bytes) {
        Ok(img) => img,
        Err(e) => {
            debug!("Failed to decode artist image: {e}");
            return (None, None, DEFAULT_ARTIST_FOCUS);
        }
    };
    let focus = detect_focal_point(&decoded);
    let ambient = (max_side > 256).then(|| build_ambient_color_image(&decoded));
    let cap = max_side.max(64);
    let scaled = if decoded.width() > cap || decoded.height() > cap {
        decoded.thumbnail(cap, cap)
    } else {
        decoded
    };
    let rgba = scaled.to_rgba8();
    let img = ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        rgba.as_raw(),
    );
    (Some(img), ambient, focus)
}

