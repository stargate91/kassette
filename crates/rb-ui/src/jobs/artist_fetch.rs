use super::runtime::send_bg;
use super::{ArtworkJobMsg, BgJobMsg};
use crossbeam_channel::Sender;
use rb_library::artist_art::{
    ArtistArtIndex, resolve_artist_art, sanitize_artist_folder_name, save_artist_image_bytes,
    save_artist_image_file, split_artist_credit_parts,
};
use rb_services::artist_fetch;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tracing::{debug, warn};

pub(crate) fn spawn_scan_artist_art_folder(
    folder: PathBuf,
    gen_id: u64,
    tx: Sender<BgJobMsg>,
) {
    super::runtime::spawn_worker(
        "rb-artist-scan",
        tx,
        move |err| {
            warn!("Artist art folder scan failed: {err}");
            ArtworkJobMsg::ArtistArtIndexReady {
                gen_id,
                index: ArtistArtIndex::default(),
            }
            .into()
        },
        move |tx| {
            let index = ArtistArtIndex::build(&folder);
            send_bg(tx, ArtworkJobMsg::ArtistArtIndexReady { gen_id, index });
        },
    );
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
            Err(e) => {
                warn!("Failed saving fetched artist image for '{artist}': {e}");
                last_err = Some(e);
            }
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
                    let (sub_saved, sub_err) = stream_save_artist_images(&root, &sub, |paths| {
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
                    } else if let Some(e) = sub_err {
                        debug!("Split artist credit fetch failed for '{sub}' (primary '{artist}'): {e}");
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
                .is_empty()
                    || has_saved_artist_dir_images(&root, &artist);
                let mut saved_paths = Vec::new();
                let mut record_negative = false;
                if !has_local {
                    let (paths, err) = stream_save_artist_images(&root, &artist, |_| {});
                    if !paths.is_empty() {
                        saved += 1;
                        saved_paths = paths;
                    } else if let Some(e) = err {
                        debug!("Batch fetch artist photo failed for '{artist}': {e}");
                    } else {
                        record_negative = true;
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
                        record_negative,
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

/// Checks live on disk whether a priority per-track fetch already saved images in `<root>/<artist>/`
/// after the batch started.
fn has_saved_artist_dir_images(root: &std::path::Path, artist: &str) -> bool {
    let sanitized = sanitize_artist_folder_name(artist);
    if sanitized.is_empty() {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(root.join(sanitized)) else {
        return false;
    };
    entries.flatten().any(|e| {
        let p = e.path();
        p.is_file()
            && p.extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    matches!(
                        ext.to_ascii_lowercase().as_str(),
                        "png" | "jpg" | "jpeg" | "webp"
                    )
                })
    })
}

