use super::runtime::send_bg;
use super::{ArtworkJobMsg, BgJobMsg};
use crate::artist_art::ArtistImageKey;
use crate::image_focus::{DEFAULT_ARTIST_FOCUS, detect_focal_point};
use crossbeam_channel::Sender;
use eframe::egui::ColorImage;
use rb_library::artist_art::{
    ArtistArtIndex, discover_companion_artist_art_in_dir, resolve_artist_art,
    save_artist_image_bytes, save_artist_image_file,
};
use rb_services::artist_fetch;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use tracing::{debug, error, warn};

pub(crate) enum ArtistImageRequest {
    LoadImage(ArtistImageKey),
    DiscoverCompanion { album_dir: PathBuf },
}

struct ArtistQueueState {
    queue: VecDeque<ArtistImageRequest>,
    closed: bool,
}

struct ArtistQueueInner {
    state: Mutex<ArtistQueueState>,
    cv: Condvar,
}

pub(crate) struct ArtistImageSender {
    inner: Arc<ArtistQueueInner>,
}

impl ArtistImageSender {
    pub(crate) fn send(&self, req: ArtistImageRequest) -> Result<(), &'static str> {
        let mut guard = self
            .inner
            .state
            .lock()
            .map_err(|_| "artist image queue lock poisoned")?;
        if guard.closed {
            return Err("artist image queue closed");
        }
        guard.queue.push_back(req);
        self.inner.cv.notify_one();
        Ok(())
    }
}

impl Drop for ArtistImageSender {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.inner.state.lock() {
            guard.closed = true;
            self.inner.cv.notify_all();
        }
    }
}

/// Spawns a bounded LIFO worker pool for artist portrait decoding and companion-art discovery
/// so visible viewport cards are serviced first without spawning per-card OS threads.
pub(crate) fn spawn_artist_image_workers(bg_tx: Sender<BgJobMsg>) -> ArtistImageSender {
    let inner = Arc::new(ArtistQueueInner {
        state: Mutex::new(ArtistQueueState {
            queue: VecDeque::with_capacity(64),
            closed: false,
        }),
        cv: Condvar::new(),
    });
    for idx in 0..2 {
        let q = Arc::clone(&inner);
        let tx = bg_tx.clone();
        if let Err(e) = std::thread::Builder::new()
            .name(format!("rb-artist-img-{idx}"))
            .spawn(move || {
                loop {
                    let req = {
                        let Ok(mut guard) = q.state.lock() else {
                            error!("Artist image queue mutex poisoned in worker {idx}; exiting");
                            break;
                        };
                        while guard.queue.is_empty() && !guard.closed {
                            guard = match q.cv.wait(guard) {
                                Ok(g) => g,
                                Err(e) => {
                                    error!(
                                        "Artist image queue condvar mutex poisoned in worker {idx}: {e}"
                                    );
                                    return;
                                }
                            };
                        }
                        if guard.closed {
                            break;
                        }
                        // Pop from back (LIFO) so currently visible cards decode before scrolled-past ones.
                        guard.queue.pop_back()
                    };
                    let Some(req) = req else { continue };
                    match req {
                        ArtistImageRequest::LoadImage(key) => {
                            let (image, focus) = match std::fs::read(&key.path) {
                                Ok(bytes) => decode_artist_image_bytes(&bytes, key.max_side),
                                Err(e) => {
                                    tracing::warn!(
                                        "Failed reading artist image '{}': {e}",
                                        key.path.display()
                                    );
                                    (None, DEFAULT_ARTIST_FOCUS)
                                }
                            };
                            if tx
                                .send(ArtworkJobMsg::ArtistImageLoaded { key, image, focus }.into())
                                .is_err()
                            {
                                break;
                            }
                        }
                        ArtistImageRequest::DiscoverCompanion { album_dir } => {
                            let bundle = discover_companion_artist_art_in_dir(&album_dir);
                            if tx
                                .send(
                                    ArtworkJobMsg::CompanionArtLoaded { album_dir, bundle }.into(),
                                )
                                .is_err()
                            {
                                break;
                            }
                        }
                    }
                }
            })
        {
            error!("Failed to spawn artist image worker thread {idx}: {e}");
        }
    }
    ArtistImageSender { inner }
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

pub(crate) fn spawn_batch_fetch_artist_art(
    gen_id: u64,
    root: PathBuf,
    targets: Vec<(String, Option<PathBuf>)>,
    cancel: Arc<AtomicBool>,
    tx: Sender<BgJobMsg>,
) {
    let total = targets.len();
    super::runtime::spawn_worker(
        "rb-artist-batch-fetch",
        tx,
        move |err| {
            warn!("Artist batch photo fetch terminated with error: {err}");
            ArtworkJobMsg::ArtistArtBatchDone {
                gen_id,
                done: 0,
                saved: 0,
                cancelled: true,
            }
            .into()
        },
        move |tx| {
            let disk_index = ArtistArtIndex::build(&root);
            let mut done = 0_usize;
            let mut saved = 0_usize;
            let mut cancelled = false;

            for (artist, sample_path) in targets {
                if cancel.load(Ordering::Relaxed) {
                    cancelled = true;
                    break;
                }
                done += 1;

                let has_local = !resolve_artist_art(
                    &artist,
                    sample_path.as_deref(),
                    Some(&disk_index),
                )
                .is_empty();
                let mut saved_path = None;
                if !has_local {
                    match artist_fetch::fetch_artist_image(&artist) {
                        Ok(Some(bytes)) => match save_artist_image_bytes(&root, &artist, &bytes) {
                            Ok(dest) => {
                                saved += 1;
                                saved_path = Some(dest);
                            }
                            Err(e) => {
                                debug!("Batch save artist photo failed for '{artist}': {e}");
                            }
                        },
                        Ok(None) => {}
                        Err(e) => {
                            debug!("Batch fetch artist photo failed for '{artist}': {e}");
                        }
                    }

                    // Polite pacing between network lookups with fast cancel checks
                    for _ in 0..4 {
                        if cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }

                send_bg(
                    tx,
                    ArtworkJobMsg::ArtistArtBatchProgress {
                        gen_id,
                        artist,
                        saved_path,
                        done,
                        total,
                    },
                );
            }

            if cancel.load(Ordering::Relaxed) {
                cancelled = true;
            }
            send_bg(
                tx,
                ArtworkJobMsg::ArtistArtBatchDone {
                    gen_id,
                    done,
                    saved,
                    cancelled,
                },
            );
        },
    );
}

fn decode_artist_image_bytes(bytes: &[u8], max_side: u32) -> (Option<ColorImage>, [f32; 2]) {
    let decoded = match image::load_from_memory(bytes) {
        Ok(img) => img,
        Err(e) => {
            debug!("Failed to decode artist image: {e}");
            return (None, DEFAULT_ARTIST_FOCUS);
        }
    };
    let focus = detect_focal_point(&decoded);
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
    (Some(img), focus)
}

