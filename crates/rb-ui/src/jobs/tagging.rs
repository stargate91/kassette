use super::{ArtworkJobMsg, BgJobMsg, DbWriter, TaggingJobMsg, TaskProgressTracker};
use super::runtime::{send_bg, spawn_worker};
use crossbeam_channel::Sender;
use rayon::prelude::*;
use rb_core::{TagMap, Track, TrackId};
use rb_library::cover_art::{
    PictureSlot, embed_picture_slot, extract_pictures_for_slots, remove_companion_front_cover,
    remove_picture_slot,
};
use rb_library::metadata::{read_file_tag_map, write_track_tags};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use tracing::warn;

use super::messages::{LoadedSlotEntry, LoadedSlotStatus};

/// Dedicated bounded I/O pool for metadata/artwork disk probing and tag writing so slow
/// file I/O never contends with UI-thread sorting/filtering or library scans.
fn bg_io_pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        let threads = std::thread::available_parallelism()
            .map(|n| n.get().saturating_sub(1).clamp(1, 4))
            .unwrap_or(2);
        match rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|i| format!("rb-bg-io-{i}"))
            .build()
        {
            Ok(pool) => Some(pool),
            Err(e) => {
                warn!("Failed creating background I/O rayon pool: {e}");
                None
            }
        }
    })
    .as_ref()
}

fn run_in_bg_io_pool<R: Send>(f: impl FnOnce() -> R + Send) -> R {
    match bg_io_pool() {
        Some(pool) => pool.install(f),
        None => f(),
    }
}

pub(crate) fn spawn_cover_embed(
    tracks: Vec<Track>,
    slot: PictureSlot,
    img_bytes: Vec<u8>,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-cover-embed", tx, BgJobMsg::TrackedJobError, move |tx| {
        let mut embedded_ids = Vec::new();
        let mut errors = Vec::new();
        for t in &tracks {
            if t.subsong_index.is_some() || t.is_stream() {
                continue;
            }
            match embed_picture_slot(&t.path, slot, &img_bytes) {
                Ok(()) => embedded_ids.push(t.id),
                Err(e) => {
                    let msg = format!("{}: {e}", t.path.display());
                    warn!("Failed to embed {slot:?} artwork into {msg}");
                    errors.push(msg);
                }
            }
        }
        send_bg(
            tx,
            ArtworkJobMsg::CoverEmbedded {
                track_ids: embedded_ids,
                slot,
                errors,
            },
        );
    });
}

pub(crate) fn spawn_remove_picture_slot(
    tracks: Vec<Track>,
    slot: PictureSlot,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-cover-remove", tx, BgJobMsg::TrackedJobError, move |tx| {
        let mut modified_ids = Vec::new();
        let mut removed_count = 0usize;
        let mut any_embedded_removed = false;
        let mut errors = Vec::new();
        let mut seen_paths = HashSet::new();
        let mut candidate_dirs = Vec::new();
        let mut seen_dirs = HashSet::new();

        for t in &tracks {
            if t.subsong_index.is_some() || t.is_stream() {
                continue;
            }
            modified_ids.push(t.id);
            if !seen_paths.insert(t.path.clone()) {
                continue;
            }
            if let Some(dir) = t.path.parent()
                && seen_dirs.insert(dir.to_path_buf())
            {
                candidate_dirs.push(t.path.clone());
            }
            match remove_picture_slot(&t.path, slot) {
                Ok(true) => {
                    removed_count += 1;
                    any_embedded_removed = true;
                }
                Ok(false) => {}
                Err(e) => {
                    let msg = format!("{}: {e}", t.path.display());
                    warn!("Failed to remove {slot:?} artwork from {msg}");
                    errors.push(msg);
                }
            }
        }

        if slot == PictureSlot::FrontCover && !any_embedded_removed {
            for sample_path in candidate_dirs {
                match remove_companion_front_cover(&sample_path) {
                    Ok(true) => removed_count += 1,
                    Ok(false) => {}
                    Err(e) => {
                        let msg = format!("{}: {e}", sample_path.display());
                        warn!("Failed to remove companion cover for {msg}");
                        errors.push(msg);
                    }
                }
            }
        }

        send_bg(
            tx,
            ArtworkJobMsg::PictureSlotRemoved {
                track_ids: modified_ids,
                slot,
                removed_count,
                errors,
            },
        );
    });
}

pub(crate) fn spawn_load_properties_tags(
    gen_id: u64,
    tracks: Vec<Track>,
    cancel: Arc<AtomicBool>,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-props-tags", tx, BgJobMsg::Error, move |tx| {
        let refreshed: Vec<(TrackId, TagMap)> = run_in_bg_io_pool(|| {
            tracks
                .par_iter()
                .filter(|t| !t.is_stream() && t.subsong_index.is_none())
                .filter_map(|t| {
                    if cancel.load(Ordering::Relaxed) {
                        return None;
                    }
                    match read_file_tag_map(&t.path) {
                        Ok(fresh) if fresh != t.tags => Some((t.id, fresh)),
                        Ok(_) => None,
                        Err(e) => {
                            warn!(
                                "Failed reading properties tags from {}: {e}",
                                t.path.display()
                            );
                            None
                        }
                    }
                })
                .collect()
        });
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        send_bg(
            tx,
            TaggingJobMsg::PropertiesTagsLoaded { gen_id, refreshed },
        );
    });
}

pub(crate) fn spawn_load_properties_artwork(
    gen_id: u64,
    tracks: Vec<Track>,
    cancel: Arc<AtomicBool>,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-props-artwork", tx, BgJobMsg::Error, move |tx| {
        let mut seen_paths = HashSet::new();
        let unique_paths: Vec<PathBuf> = tracks
            .iter()
            .filter(|t| !t.is_stream())
            .filter_map(|t| seen_paths.insert(t.path.clone()).then(|| t.path.clone()))
            .collect();

        if unique_paths.is_empty() {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let slots = PictureSlot::ALL
                .into_iter()
                .map(|slot| LoadedSlotEntry {
                    slot,
                    status: LoadedSlotStatus::Absent,
                })
                .collect();
            send_bg(tx, ArtworkJobMsg::PropertiesArtworkLoaded { gen_id, slots });
            return;
        }

        let per_file: Vec<HashMap<PictureSlot, rb_library::cover_art::ExtractedSlotPicture>> =
            run_in_bg_io_pool(|| {
                unique_paths
                    .par_iter()
                    .filter_map(|path| {
                        if cancel.load(Ordering::Relaxed) {
                            return None;
                        }
                        Some(
                            extract_pictures_for_slots(path)
                                .into_iter()
                                .map(|pic| (pic.slot, pic))
                                .collect(),
                        )
                    })
                    .collect()
            });
        if cancel.load(Ordering::Relaxed) {
            return;
        }

        let total_files = per_file.len();
        let mut slots = Vec::with_capacity(PictureSlot::ALL.len());

        for slot in PictureSlot::ALL {
            let mut present_count = 0usize;
            let mut first: Option<&rb_library::cover_art::ExtractedSlotPicture> = None;
            let mut all_identical = true;
            let mut all_embedded = true;

            for map in &per_file {
                if let Some(pic) = map.get(&slot) {
                    present_count += 1;
                    all_embedded &= pic.is_embedded;
                    match first {
                        None => first = Some(pic),
                        Some(ref_pic) => {
                            if pic.bytes != ref_pic.bytes {
                                all_identical = false;
                            }
                        }
                    }
                }
            }

            let status = if present_count == 0 {
                LoadedSlotStatus::Absent
            } else if present_count < total_files || !all_identical {
                LoadedSlotStatus::Multiple {
                    file_count: present_count,
                }
            } else if let Some(pic) = first {
                match image::load_from_memory(&pic.bytes) {
                    Ok(img) => {
                        let width = img.width();
                        let height = img.height();
                        let thumb = if width > 144 || height > 144 {
                            img.thumbnail(144, 144)
                        } else {
                            img
                        };
                        let rgba = thumb.to_rgba8();
                        let size = [rgba.width() as usize, rgba.height() as usize];
                        let color_img =
                            egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                        LoadedSlotStatus::Present {
                            thumbnail: color_img,
                            width,
                            height,
                            byte_len: pic.bytes.len(),
                            format_label: pic.mime_label.clone(),
                            is_embedded: all_embedded,
                        }
                    }
                    Err(e) => {
                        warn!(
                            "Failed to decode artwork thumbnail for {:?} ({} bytes): {e}",
                            slot,
                            pic.bytes.len()
                        );
                        LoadedSlotStatus::Present {
                            thumbnail: egui::ColorImage::default(),
                            width: 0,
                            height: 0,
                            byte_len: pic.bytes.len(),
                            format_label: pic.mime_label.clone(),
                            is_embedded: all_embedded,
                        }
                    }
                }
            } else {
                LoadedSlotStatus::Absent
            };

            slots.push(LoadedSlotEntry { slot, status });
        }

        send_bg(tx, ArtworkJobMsg::PropertiesArtworkLoaded { gen_id, slots });
    });
}

pub(crate) fn spawn_tag_updates(
    db_writer: DbWriter,
    updated_tracks: Vec<Track>,
    context_label: String,
    progress: Arc<TaskProgressTracker>,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-tag-update", tx, BgJobMsg::TrackedJobError, move |tx| {
        let total = updated_tracks.len().max(1);
        let pg = progress.start(4, "Saving tags", format!("0/{total}"));
        let done_count = AtomicUsize::new(0);
        let write_results: Vec<Result<Track, String>> = run_in_bg_io_pool(|| {
            updated_tracks
                .into_par_iter()
                .map(|mut updated| {
                    let item_name = updated
                        .path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .map(str::to_string)
                        .unwrap_or_else(|| updated.path.display().to_string());
                    let is_clip = updated.is_stream()
                        || rb_library::metadata::is_video_file(&updated.path);
                    let res = if is_clip {
                        // Persist clip tags directly in SQLite and promote into library/stats.
                        updated.in_library = true;
                        Ok(updated)
                    } else if updated.subsong_index.is_some() {
                        Ok(updated)
                    } else {
                        match write_track_tags(&updated.path, &updated.tags) {
                            Ok(()) => {
                                if let Ok(meta) = std::fs::metadata(&updated.path) {
                                    updated.file_size = meta.len();
                                    if let Ok(mtime) = meta.modified()
                                        && let Ok(dur) = mtime.duration_since(std::time::UNIX_EPOCH)
                                    {
                                        updated.modified_unix_secs = dur.as_secs() as i64;
                                    }
                                }
                                Ok(updated)
                            }
                            Err(e) => Err(format!(
                                "{context_label} tag write failed for {}: {e}",
                                updated.path.display()
                            )),
                        }
                    };
                    let done = done_count.fetch_add(1, Ordering::Relaxed) + 1;
                    pg.update(
                        item_name,
                        Some(done as f32 / total as f32),
                        Some(format!("{done}/{total}")),
                    );
                    res
                })
                .collect()
        });

        let mut ready_for_db = Vec::with_capacity(write_results.len());
        let mut errors = 0_usize;
        let mut error_samples = Vec::new();
        for res in write_results {
            match res {
                Ok(t) => ready_for_db.push(t),
                Err(msg) => {
                    warn!("{msg}");
                    errors += 1;
                    if error_samples.len() < 5 {
                        error_samples.push(msg);
                    }
                }
            }
        }

        let saved_tracks = if ready_for_db.is_empty() {
            Vec::new()
        } else {
            pg.update(
                "Updating library database...",
                Some(0.99),
                Some(format!("{total}/{total}")),
            );
            let batch = ready_for_db.clone();
            match db_writer.exec_sync(move |db| db.upsert_tracks_batch(&batch)) {
                Ok(_) => ready_for_db,
                Err(e) => {
                    tracing::error!(
                        "{context_label} wrote tags to {} file(s), but DB save failed: {e}",
                        ready_for_db.len()
                    );
                    errors += ready_for_db.len();
                    error_samples.push(format!(
                        "Tags written to file(s), but DB save failed: {e}"
                    ));
                    Vec::new()
                }
            }
        };

        send_bg(
            tx,
            TaggingJobMsg::TagUpdates {
                context_label,
                saved_tracks,
                errors,
                error_samples,
            },
        );
    });
}

/// Writes updated `RATING` (and ID3v2 `POPM`) tags to audio files after a user rating change,
/// keeping `file_size`/`modified_unix` synced in SQLite so incremental scans skip unchanged files.
pub(crate) fn spawn_rating_tag_writes(
    db_writer: DbWriter,
    tracks: Vec<rb_core::Track>,
    tx: Sender<BgJobMsg>,
) {
    let file_tracks: Vec<rb_core::Track> = tracks
        .into_iter()
        .filter(|t| {
            !t.is_stream()
                && t.subsong_index.is_none()
                && !rb_library::metadata::is_video_file(&t.path)
        })
        .collect();
    if file_tracks.is_empty() {
        return;
    }
    spawn_worker("rb-rating-tag-write", tx, BgJobMsg::Warning, move |tx| {
        let results: Vec<(Option<(TrackId, u64, i64)>, Option<String>)> = run_in_bg_io_pool(|| {
            file_tracks
                .into_par_iter()
                .map(|t| match write_track_tags(&t.path, &t.tags) {
                    Ok(()) => {
                        let stats = match std::fs::metadata(&t.path) {
                            Ok(m) => {
                                let mtime = match m.modified() {
                                    Ok(mt) => mt
                                        .duration_since(std::time::UNIX_EPOCH)
                                        .map_or(0, |d| d.as_secs() as i64),
                                    Err(e) => {
                                        warn!(
                                            "Failed reading modified timestamp after rating write on {}: {e}",
                                            t.path.display()
                                        );
                                        0
                                    }
                                };
                                Some((t.id, m.len(), mtime))
                            }
                            Err(e) => {
                                warn!(
                                    "Failed reading file metadata after rating write on {}: {e}",
                                    t.path.display()
                                );
                                None
                            }
                        };
                        (stats, None)
                    }
                    Err(e) => (
                        None,
                        Some(format!(
                            "Failed writing RATING tag to {}: {e}",
                            t.path.display()
                        )),
                    ),
                })
                .collect()
        });

        let mut db_stats = Vec::new();
        for (stat, warn_opt) in results {
            if let Some(s) = stat {
                db_stats.push(s);
            }
            if let Some(msg) = warn_opt {
                warn!("{msg}");
                send_bg(tx, BgJobMsg::Warning(msg));
            }
        }
        if !db_stats.is_empty()
            && let Err(e) = db_writer.exec_sync(move |db| db.update_track_file_stats_batch(&db_stats))
        {
            warn!("Failed updating track file stats after rating write: {e}");
        }
    });
}

