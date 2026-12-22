use super::BgJobMsg;
use super::runtime::send_bg;
use crate::artist_art::ArtistImageKey;
use crate::artwork_cache::ArtworkKey;
use crate::color_utils::extract_dominant_accent;
use crossbeam_channel::Sender;
use eframe::egui::ColorImage;
use rb_core::TrackId;
use rb_library::LibraryDb;
use rb_library::artist_art::ArtistArtIndex;
use rb_library::cover_art::{extract_album_art, extract_embedded_artist_art};
use std::collections::VecDeque;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::UNIX_EPOCH;
use tracing::{debug, error, warn};

pub(crate) enum ArtworkRequest {
    Thumb { key: Arc<ArtworkKey>, path: PathBuf },
    Full { track_id: TrackId, path: PathBuf },
}

#[derive(Clone)]
pub(crate) enum BackdropSource {
    File(PathBuf),
    EmbeddedAudio(PathBuf),
    ArtistAudio { path: PathBuf, fallback_album: bool },
}

struct ArtworkQueueState {
    queue: VecDeque<ArtworkRequest>,
    closed: bool,
}

struct ArtworkQueueInner {
    state: Mutex<ArtworkQueueState>,
    cv: Condvar,
}

pub(crate) struct ArtworkSender {
    inner: Arc<ArtworkQueueInner>,
}

impl ArtworkSender {
    pub(crate) fn send(&self, req: ArtworkRequest) -> Result<(), &'static str> {
        let mut guard = self
            .inner
            .state
            .lock()
            .map_err(|_| "artwork queue lock poisoned")?;
        if guard.closed {
            return Err("artwork queue closed");
        }
        guard.queue.push_back(req);
        self.inner.cv.notify_one();
        Ok(())
    }
}

impl Drop for ArtworkSender {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.inner.state.lock() {
            guard.closed = true;
            self.inner.cv.notify_all();
        }
    }
}

/// Spawns the shared LIFO artwork decode worker pool (backed by SQLite thumbnail cache)
/// and returns the request sender.
pub(crate) fn spawn_artwork_workers(
    db_path: PathBuf,
    bg_tx: Sender<BgJobMsg>,
) -> ArtworkSender {
    let inner = Arc::new(ArtworkQueueInner {
        state: Mutex::new(ArtworkQueueState {
            queue: VecDeque::with_capacity(64),
            closed: false,
        }),
        cv: Condvar::new(),
    });
    for idx in 0..2 {
        let q = Arc::clone(&inner);
        let tx = bg_tx.clone();
        let worker_db_path = db_path.clone();
        if let Err(e) = std::thread::Builder::new()
            .name(format!("rb-art-worker-{idx}"))
            .spawn(move || {
                let db = match LibraryDb::open(&worker_db_path) {
                    Ok(db) => Some(db),
                    Err(e) => {
                        warn!(
                            "Artwork worker {idx} failed to open DB {}: {e}",
                            worker_db_path.display()
                        );
                        None
                    }
                };
                loop {
                    let req = {
                        let Ok(mut guard) = q.state.lock() else {
                            error!("Artwork queue mutex poisoned in worker {idx}; exiting");
                            break;
                        };
                        while guard.queue.is_empty() && !guard.closed {
                            guard = match q.cv.wait(guard) {
                                Ok(g) => g,
                                Err(e) => {
                                    error!(
                                        "Artwork queue condvar mutex poisoned in worker {idx}: {e}"
                                    );
                                    return;
                                }
                            };
                        }
                        if guard.closed {
                            break;
                        }
                        // Pop from the back (LIFO) so currently visible viewport items decode first.
                        guard.queue.pop_back()
                    };
                    let Some(req) = req else { continue };
                    match req {
                        ArtworkRequest::Thumb { key, path } => {
                            let (image, dominant_rgb) =
                                match load_or_decode_thumb(db.as_ref(), &key, &path) {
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
    ArtworkSender { inner }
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
                    BgJobMsg::BackdropLoaded {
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
                    BgJobMsg::BackdropLoaded {
                        generation,
                        image: Some(color_img),
                        accent_rgb,
                        error: None,
                    },
                ),
                Err(msg) => send_bg(
                    &tx,
                    BgJobMsg::BackdropLoaded {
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
            send_bg(&tx, BgJobMsg::ArtistImageLoaded { key, image });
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
            send_bg(&tx, BgJobMsg::ArtistArtIndexReady { gen_id, index });
        })
    {
        warn!("Failed to spawn artist art index scan thread: {e}");
    }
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

fn artwork_cache_key_str(key: &ArtworkKey) -> String {
    match key {
        ArtworkKey::Album { artist, album } => format!("alb:{artist}\0{album}"),
        ArtworkKey::Track(tid) => format!("trk:{}", tid.0),
    }
}

fn file_sig(path: &Path) -> Option<i64> {
    let meta = std::fs::metadata(path).ok()?;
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
    key: &ArtworkKey,
    path: &Path,
) -> Option<(ColorImage, Option<[u8; 3]>)> {
    let sig_opt = file_sig(path);
    let key_str = db.and(sig_opt).map(|_| artwork_cache_key_str(key));
    if let (Some(db), Some(sig), Some(k)) = (db, sig_opt, key_str.as_deref())
        && let Ok(Some((png_bytes, dom))) = db.load_artwork_thumb(k, sig)
        && let Ok(img) = image::load_from_memory(&png_bytes)
    {
        let rgba = img.to_rgba8();
        let size = [rgba.width() as usize, rgba.height() as usize];
        return Some((ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()), dom));
    }

    let bytes = extract_album_art(path)?;
    match image::load_from_memory(&bytes) {
        Ok(img) => {
            let thumb = img.thumbnail(144, 144);
            let rgba = thumb.to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            let color_img = ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
            let dom = extract_dominant_accent(&color_img);
            if let (Some(db), Some(sig), Some(k)) = (db, sig_opt, key_str.as_deref()) {
                let mut png_buf = Vec::with_capacity(24 * 1024);
                match thumb.write_to(&mut Cursor::new(&mut png_buf), image::ImageFormat::Png) {
                    Ok(()) => {
                        if let Err(e) = db.save_artwork_thumb(k, sig, &png_buf, dom) {
                            warn!("Failed to cache artwork thumbnail for '{k}': {e}");
                        }
                    }
                    Err(e) => {
                        warn!("Failed to encode PNG artwork thumbnail for '{k}': {e}");
                    }
                }
            }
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

