use super::lifo_pool::{LifoSender, spawn_lifo_workers};
use super::{ArtworkJobMsg, BgJobMsg, DbWriteMsg, DbWriter};
use crate::artwork_cache::ArtworkKey;
use crate::color_utils::extract_dominant_accent;
use crossbeam_channel::Sender;
use eframe::egui::ColorImage;
use rb_core::TrackId;
use rb_library::LibraryDb;
use rb_library::cover_art::extract_album_art;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::UNIX_EPOCH;
use tracing::{debug, warn};

pub(crate) enum ArtworkRequest {
    Thumb { key: Arc<ArtworkKey>, path: PathBuf },
    Full { track_id: TrackId, path: PathBuf },
}

pub(crate) type ArtworkSender = LifoSender<ArtworkRequest>;

/// Spawns the shared LIFO artwork decode worker pool (backed by SQLite thumbnail cache)
/// and returns the request sender.
pub(crate) fn spawn_artwork_workers(
    db_path: PathBuf,
    db_writer: DbWriter,
    bg_tx: Sender<BgJobMsg>,
) -> (ArtworkSender, Vec<JoinHandle<()>>) {
    spawn_lifo_workers(
        "rb-art-worker",
        "Artwork queue",
        2,
        64,
        move |idx| {
            let db = match LibraryDb::open(&db_path) {
                Ok(db) => Some(db),
                Err(e) => {
                    warn!(
                        "Artwork worker {idx} failed to open DB {}: {e}",
                        db_path.display()
                    );
                    None
                }
            };
            (db, db_writer.clone(), bg_tx.clone())
        },
        |(db, writer, tx), req| match req {
            ArtworkRequest::Thumb { key, path } => {
                let (image, dominant_rgb) =
                    match load_or_decode_thumb(db.as_ref(), writer, &key, &path) {
                        Some((img, dom)) => (Some(img), dom),
                        None => (None, None),
                    };
                tx.send(
                    ArtworkJobMsg::ThumbDone {
                        key,
                        image,
                        dominant_rgb,
                    }
                    .into(),
                )
                .is_ok()
            }
            ArtworkRequest::Full { track_id, path } => {
                let image = decode_full(&path);
                tx.send(ArtworkJobMsg::FullDone { track_id, image }.into())
                    .is_ok()
            }
        },
    )
}

fn artwork_cache_key_str(key: &ArtworkKey) -> String {
    match key {
        ArtworkKey::Album { artist, album } => format!("alb:{artist}\0{album}"),
        ArtworkKey::Track(tid) => format!("trk:{}", tid.0),
    }
}

fn file_sig(path: &Path) -> Option<i64> {
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) => {
            debug!("Artwork stat failed for {}: {e}", path.display());
            return None;
        }
    };
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Some((meta.len() ^ mtime.rotate_left(17)) as i64)
}

fn load_or_decode_thumb(
    db: Option<&LibraryDb>,
    db_writer: &DbWriter,
    key: &ArtworkKey,
    path: &Path,
) -> Option<(ColorImage, Option<[u8; 3]>)> {
    let sig_opt = file_sig(path);
    let key_str = db.and(sig_opt).map(|_| artwork_cache_key_str(key));
    if let (Some(db), Some(sig), Some(k)) = (db, sig_opt, key_str.as_deref()) {
        match db.load_artwork_thumb(k, sig) {
            Ok(Some((png_bytes, cached_dom))) => match image::load_from_memory(&png_bytes) {
                Ok(img) => {
                    let rgba = img.to_rgba8();
                    let size = [rgba.width() as usize, rgba.height() as usize];
                    let color_img = ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                    let dom = extract_dominant_accent(&color_img);
                    if dom != cached_dom {
                        db_writer.send(DbWriteMsg::SaveArtworkThumb {
                            key: k.to_string(),
                            sig,
                            png_bytes,
                            dominant_rgb: dom,
                        });
                    }
                    return Some((color_img, dom));
                }
                Err(e) => {
                    warn!("Corrupt cached artwork thumbnail for '{k}': {e}");
                }
            },
            Ok(None) => {}
            Err(e) => {
                warn!("DB error reading cached artwork thumbnail for '{k}': {e}");
            }
        }
    }

    let bytes = extract_album_art(path)?;
    match image::load_from_memory(&bytes) {
        Ok(img) => {
            let thumb = img.thumbnail(144, 144);
            let rgba = thumb.to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            let color_img = ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
            let dom = extract_dominant_accent(&color_img);
            if let (Some(sig), Some(k)) = (sig_opt, key_str) {
                let mut png_buf = Vec::with_capacity(24 * 1024);
                match thumb.write_to(&mut Cursor::new(&mut png_buf), image::ImageFormat::Png) {
                    Ok(()) => {
                        db_writer.send(DbWriteMsg::SaveArtworkThumb {
                            key: k,
                            sig,
                            png_bytes: png_buf,
                            dominant_rgb: dom,
                        });
                    }
                    Err(e) => {
                        warn!("Failed to encode PNG artwork thumbnail for '{k}': {e}");
                    }
                }
            }
            Some((color_img, dom))
        }
        Err(e) => {
            warn!("Failed to decode thumbnail cover art for {}: {e}", path.display());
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
            warn!("Failed to decode full cover art for {}: {e}", path.display());
            None
        }
    }
}

