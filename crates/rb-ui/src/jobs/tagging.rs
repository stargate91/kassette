use super::{ArtworkJobMsg, BgJobMsg, DbWriter, TaggingJobMsg};
use super::runtime::{send_bg, spawn_worker};
use crossbeam_channel::Sender;
use rayon::prelude::*;
use rb_core::{TagMap, Track, TrackId};
use rb_library::cover_art::{
    PictureSlot, embed_picture_slot, extract_pictures_for_slots, remove_companion_front_cover,
    remove_picture_slot,
};
use rb_library::file_ops::{move_track_file, preview_target_path};
use rb_library::metadata::{read_file_tag_map, write_track_tags};
use rb_titlefmt::TitleFormat;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use tracing::warn;

use super::messages::{LoadedSlotEntry, LoadedSlotStatus};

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
                Err(e) => errors.push(format!("{}: {e}", t.path.display())),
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
                Err(e) => errors.push(format!("{}: {e}", t.path.display())),
            }
        }

        if slot == PictureSlot::FrontCover && !any_embedded_removed {
            for sample_path in candidate_dirs {
                match remove_companion_front_cover(&sample_path) {
                    Ok(true) => removed_count += 1,
                    Ok(false) => {}
                    Err(e) => errors.push(format!("{}: {e}", sample_path.display())),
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
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-props-tags", tx, BgJobMsg::Error, move |tx| {
        let refreshed: Vec<(TrackId, TagMap)> = tracks
            .par_iter()
            .filter(|t| !t.is_stream() && t.subsong_index.is_none())
            .filter_map(|t| match read_file_tag_map(&t.path) {
                Ok(fresh) if fresh != t.tags => Some((t.id, fresh)),
                _ => None,
            })
            .collect();
        send_bg(
            tx,
            TaggingJobMsg::PropertiesTagsLoaded { gen_id, refreshed },
        );
    });
}

pub(crate) fn spawn_load_properties_artwork(
    gen_id: u64,
    tracks: Vec<Track>,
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
            unique_paths
                .par_iter()
                .map(|path| {
                    extract_pictures_for_slots(path)
                        .into_iter()
                        .map(|pic| (pic.slot, pic))
                        .collect()
                })
                .collect();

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

pub(crate) fn spawn_file_ops(
    db_writer: DbWriter,
    base_dir: PathBuf,
    pattern: TitleFormat,
    tracks: Vec<Track>,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-file-ops", tx, BgJobMsg::TrackedJobError, move |tx| {
        let mut errors = 0;
        let mut error_samples = Vec::new();
        let mut moved_updates = Vec::new();
        for t in tracks {
            let dest = preview_target_path(&t, &base_dir, &pattern);
            match move_track_file(&t.path, &dest) {
                Ok(()) => moved_updates.push((t.id, dest)),
                Err(e) => {
                    errors += 1;
                    warn!(
                        "Move failed {} -> {}: {e}",
                        t.path.display(),
                        dest.display()
                    );
                    if error_samples.len() < 5 {
                        error_samples.push(format!("{}: {e}", t.path.display()));
                    }
                }
            }
        }
        let (moved, updated) = match db_writer.exec_sync(move |db| {
            let mut moved_ids = Vec::with_capacity(moved_updates.len());
            let mut err_msgs = Vec::new();
            for (tid, dest) in moved_updates {
                match db.update_track_path(tid, &dest) {
                    Ok(()) => moved_ids.push(tid),
                    Err(e) => {
                        warn!("DB path update failed for {}: {e}", dest.display());
                        err_msgs.push(format!("{}: {e}", dest.display()));
                    }
                }
            }
            let tracks = db.load_tracks_by_ids(&moved_ids)?;
            Ok((tracks, moved_ids.len(), err_msgs))
        }) {
            Ok((tracks, ok_count, db_errs)) => {
                errors += db_errs.len();
                for msg in db_errs {
                    if error_samples.len() < 5 {
                        error_samples.push(msg);
                    }
                }
                (ok_count, tracks)
            }
            Err(e) => {
                send_bg(
                    tx,
                    BgJobMsg::TrackedJobError(format!("FileOps DB commit failed: {e}")),
                );
                return;
            }
        };
        send_bg(
            tx,
            TaggingJobMsg::FileOps {
                moved,
                errors,
                error_samples,
                tracks: updated,
            },
        );
    });
}

pub(crate) fn spawn_tag_updates(
    db_writer: DbWriter,
    updated_tracks: Vec<Track>,
    context_label: String,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-tag-update", tx, BgJobMsg::TrackedJobError, move |tx| {
        let write_results: Vec<Result<Track, String>> = updated_tracks
            .into_par_iter()
            .map(|mut updated| {
                let is_clip = updated.is_stream()
                    || rb_library::metadata::is_video_file(&updated.path);
                if is_clip {
                    // Persist clip tags directly in SQLite and promote into library/stats.
                    updated.in_library = true;
                    return Ok(updated);
                }
                if updated.subsong_index.is_some() {
                    return Ok(updated);
                }
                match write_track_tags(&updated.path, &updated.tags) {
                    Ok(()) => Ok(updated),
                    Err(e) => Err(format!(
                        "{context_label} tag write failed for {}: {e}",
                        updated.path.display()
                    )),
                }
            })
            .collect();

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
            let batch = ready_for_db.clone();
            match db_writer.exec_sync(move |db| db.upsert_tracks_batch(&batch)) {
                Ok(_) => ready_for_db,
                Err(e) => {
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

