use super::runtime::send_bg;
use super::{ArtworkJobMsg, BgJobMsg};
use crate::artist_art::ArtistImageKey;
use crate::image_focus::{DEFAULT_ARTIST_FOCUS, detect_focal_point};
use crossbeam_channel::Sender;
use eframe::egui::ColorImage;
use rb_library::artist_art::{
    ArtistArtIndex, discover_companion_artist_art_in_dir, resolve_artist_art,
    save_artist_image_bytes, save_artist_image_file, split_artist_credit_parts,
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

struct ArtistQueueCloseGuard(Arc<ArtistQueueInner>);

impl Drop for ArtistQueueCloseGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.0.state.lock() {
            guard.closed = true;
            self.0.cv.notify_all();
        }
    }
}

#[derive(Clone)]
pub(crate) struct ArtistImageSender {
    inner: Arc<ArtistQueueInner>,
    _close_guard: Arc<ArtistQueueCloseGuard>,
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
                            if tx
                                .send(
                                    ArtworkJobMsg::ArtistImageLoaded {
                                        key,
                                        image,
                                        ambient,
                                        focus,
                                    }
                                    .into(),
                                )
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
    let close_guard = Arc::new(ArtistQueueCloseGuard(Arc::clone(&inner)));
    ArtistImageSender {
        inner,
        _close_guard: close_guard,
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

fn save_fetched_artist_blobs(
    root: &std::path::Path,
    artist: &str,
    blobs: Vec<Vec<u8>>,
) -> (Vec<PathBuf>, Option<String>) {
    let mut saved = Vec::new();
    let mut last_err = None;
    for bytes in blobs {
        match save_artist_image_bytes(root, artist, &bytes) {
            Ok(dest) => saved.push(dest),
            Err(e) => last_err = Some(e),
        }
    }
    let err = if saved.is_empty() { last_err } else { None };
    (saved, err)
}

fn stream_save_artist_images(
    root: &std::path::Path,
    artist: &str,
    mut on_saved: impl FnMut(Vec<PathBuf>),
) -> (Vec<PathBuf>, Option<String>) {
    let mut all_saved = Vec::new();
    let mut first_err = None;
    let res = artist_fetch::fetch_artist_images_streaming(artist, |blobs| {
        let (paths, err) = save_fetched_artist_blobs(root, artist, blobs);
        if paths.is_empty() {
            if first_err.is_none() {
                first_err = err;
            }
        } else {
            all_saved.extend(paths.iter().cloned());
            on_saved(paths);
        }
    });
    match res {
        Ok(_) => (all_saved, first_err),
        Err(e) => (all_saved, first_err.or(Some(e))),
    }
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
                saved_paths: Vec::new(),
                error: Some(err),
                auto,
            }
            .into()
        },
        move |tx| {
            let mut sent_primary = false;
            let mut sub_fulfilled = false;
            let mut emit_for = |target_artist: &str, paths: Vec<PathBuf>| {
                if !sent_primary && target_artist == artist {
                    sent_primary = true;
                    send_bg(
                        tx,
                        ArtworkJobMsg::ArtistArtFetched {
                            artist: target_artist.to_string(),
                            saved_paths: paths,
                            error: None,
                            auto,
                        },
                    );
                } else {
                    send_bg(
                        tx,
                        ArtworkJobMsg::ArtistArtSaved {
                            artist: target_artist.to_string(),
                            saved_paths: paths,
                            errors: Vec::new(),
                        },
                    );
                }
            };

            let (all_saved, error) = stream_save_artist_images(&root, &artist, |paths| {
                emit_for(&artist, paths);
            });

            // If compound credit like "Billx, Otyken" yielded nothing, fetch split members cleanly.
            if all_saved.is_empty() {
                let parts = split_artist_credit_parts(&artist);
                for sub in parts.into_iter().skip(1) {
                    let (sub_saved, _) = stream_save_artist_images(&root, &sub, |paths| {
                        send_bg(
                            tx,
                            ArtworkJobMsg::ArtistArtSaved {
                                artist: sub.clone(),
                                saved_paths: paths,
                                errors: Vec::new(),
                            },
                        );
                    });
                    if !sub_saved.is_empty() {
                        sub_fulfilled = true;
                    }
                }
            }

            if !sent_primary {
                // Only record negative lookup (`error: None`, empty) when neither primary nor splits yielded art.
                let err_msg = if sub_fulfilled {
                    Some("Resolved via split artist credits".to_string())
                } else {
                    error
                };
                send_bg(
                    tx,
                    ArtworkJobMsg::ArtistArtFetched {
                        artist,
                        saved_paths: Vec::new(),
                        error: err_msg,
                        auto: auto || sub_fulfilled,
                    },
                );
            }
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
                let mut saved_paths = Vec::new();
                if !has_local {
                    let (paths, err) = stream_save_artist_images(&root, &artist, |_| {});
                    if !paths.is_empty() {
                        saved += 1;
                        saved_paths = paths;
                    } else if let Some(e) = err {
                        debug!("Batch fetch artist photo failed for '{artist}': {e}");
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
                        saved_paths,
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

