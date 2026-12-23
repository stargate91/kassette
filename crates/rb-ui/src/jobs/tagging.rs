use super::{ArtworkJobMsg, BgJobMsg, DbWriter, TaggingJobMsg};
use super::runtime::{send_bg, spawn_worker};
use crossbeam_channel::Sender;
use rayon::prelude::*;
use rb_core::Track;
use rb_library::cover_art::embed_album_art;
use rb_library::file_ops::{move_track_file, preview_target_path};
use rb_library::metadata::write_track_tags;
use rb_titlefmt::TitleFormat;
use std::path::PathBuf;
use tracing::warn;

pub(crate) fn spawn_cover_embed(tracks: Vec<Track>, img_bytes: Vec<u8>, tx: Sender<BgJobMsg>) {
    spawn_worker("rb-cover-embed", tx, BgJobMsg::TrackedJobError, move |tx| {
        let mut embedded_ids = Vec::new();
        let mut errors = Vec::new();
        for t in &tracks {
            if t.subsong_index.is_some() || t.is_stream() {
                continue;
            }
            match embed_album_art(&t.path, &img_bytes) {
                Ok(()) => embedded_ids.push(t.id),
                Err(e) => errors.push(format!("{}: {e}", t.path.display())),
            }
        }
        send_bg(
            tx,
            ArtworkJobMsg::CoverEmbedded {
                track_ids: embedded_ids,
                errors,
            },
        );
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

