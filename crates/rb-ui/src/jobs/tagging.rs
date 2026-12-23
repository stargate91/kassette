use super::{ArtworkJobMsg, BgJobMsg, TaggingJobMsg};
use super::runtime::{send_bg, spawn_worker};
use crossbeam_channel::Sender;
use rayon::prelude::*;
use rb_core::Track;
use rb_library::LibraryDb;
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
    db_path: PathBuf,
    base_dir: PathBuf,
    pattern: TitleFormat,
    tracks: Vec<Track>,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-file-ops", tx, BgJobMsg::TrackedJobError, move |tx| {
        let mut moved = 0;
        let mut errors = 0;
        let mut error_samples = Vec::new();
        let mut moved_ids = Vec::new();
        match LibraryDb::open(&db_path) {
            Ok(db) => {
                for t in tracks {
                    let dest = preview_target_path(&t, &base_dir, &pattern);
                    match move_track_file(&t.path, &dest) {
                        Ok(()) => match db.update_track_path(t.id, &dest) {
                            Ok(()) => {
                                moved += 1;
                                moved_ids.push(t.id);
                            }
                            Err(e) => {
                                errors += 1;
                                warn!("DB path update failed for {}: {e}", dest.display());
                                if error_samples.len() < 5 {
                                    error_samples.push(format!("{}: {e}", dest.display()));
                                }
                            }
                        },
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
                let updated = match db.load_tracks_by_ids(&moved_ids) {
                    Ok(t) => t,
                    Err(e) => {
                        send_bg(
                            tx,
                            BgJobMsg::TrackedJobError(format!("FileOps reload tracks failed: {e}")),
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
            }
            Err(e) => {
                send_bg(
                    tx,
                    BgJobMsg::TrackedJobError(format!("FileOps failed to open DB: {e}")),
                );
            }
        }
    });
}

pub(crate) fn spawn_tag_updates(
    db_path: PathBuf,
    updated_tracks: Vec<Track>,
    context_label: String,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-tag-update", tx, BgJobMsg::TrackedJobError, move |tx| {
        let write_results: Vec<Result<Track, String>> = updated_tracks
            .into_par_iter()
            .map(|updated| {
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
            match LibraryDb::open(&db_path) {
                Ok(mut db) => match db.upsert_tracks_batch(&ready_for_db) {
                    Ok(_) => ready_for_db,
                    Err(e) => {
                        errors += ready_for_db.len();
                        error_samples.push(format!(
                            "Tags written to file(s), but DB save failed: {e}"
                        ));
                        Vec::new()
                    }
                },
                Err(e) => {
                    errors += ready_for_db.len();
                    error_samples.push(format!(
                        "Tags written to file(s), but DB open failed: {e}"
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

