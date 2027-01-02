use super::{BgJobMsg, DbWriter, LibraryJobMsg, TaskProgressTracker};
use super::runtime::{send_bg, spawn_worker};
use crossbeam_channel::Sender;
use rb_core::Track;
use rb_library::LibraryDb;
use rb_library::m3u::load_playlist_file;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn short_scan_name(path: &Path) -> String {
    path.file_name()
        .or_else(|| path.file_stem())
        .and_then(|s| s.to_str())
        .map(ToString::to_string)
        .unwrap_or_else(|| path.display().to_string())
}

pub(crate) fn spawn_directory_scan(
    db_path: PathBuf,
    db_writer: DbWriter,
    roots: Vec<PathBuf>,
    progress: Arc<TaskProgressTracker>,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-dir-scan", tx, |e| LibraryJobMsg::ScanError(e).into(), move |tx| {
        let pg = progress.start(3, "Scanning", "Discovering files...");
        let prepared = match LibraryDb::open(&db_path).and_then(|db| {
            db.prepare_scan_directories_with_progress(&roots, &|done, total, path| {
                let name = short_scan_name(path);
                if total == 0 {
                    pg.update(name, None, Some(format!("{done} found")));
                } else {
                    pg.update(
                        name,
                        Some(done as f32 / total.max(1) as f32),
                        Some(format!("{done}/{total}")),
                    );
                }
            })
        }) {
            Ok(p) => p,
            Err(e) => {
                send_bg(tx, LibraryJobMsg::ScanError(e.to_string()));
                return;
            }
        };
        pg.update("Saving tracks to database...", Some(0.99), None);
        match db_writer.exec_sync(move |db| {
            let (stats, _) = db.commit_prepared_scan(prepared)?;
            let tracks = db.load_all_tracks()?;
            Ok((stats, tracks))
        }) {
            Ok((stats, tracks)) => send_bg(tx, LibraryJobMsg::ScanDone { stats, tracks }),
            Err(e) => send_bg(tx, LibraryJobMsg::ScanError(e.to_string())),
        }
    });
}

pub(crate) fn spawn_incremental_library_scan(
    db_path: PathBuf,
    db_writer: DbWriter,
    upsert_paths: Vec<PathBuf>,
    removed_paths: Vec<PathBuf>,
    reconcile_dirs: Vec<PathBuf>,
    progress: Arc<TaskProgressTracker>,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-inc-scan", tx, |e| LibraryJobMsg::ScanError(e).into(), move |tx| {
        let pg = progress.start(2, "Updating", "Checking modified files...");
        let reconcile_dirs: Vec<PathBuf> = reconcile_dirs
            .into_iter()
            .filter(|d| d.is_dir())
            .collect();
        let upsert_paths = prune_redundant_paths(upsert_paths, &reconcile_dirs);

        let read_db = if !upsert_paths.is_empty() || !reconcile_dirs.is_empty() {
            match LibraryDb::open(&db_path) {
                Ok(db) => Some(db),
                Err(e) => {
                    send_bg(
                        tx,
                        LibraryJobMsg::ScanError(format!("Incremental scan failed: {e}")),
                    );
                    return;
                }
            }
        } else {
            None
        };

        let on_progress = |done: usize, total: usize, path: &Path| {
            let name = short_scan_name(path);
            if total == 0 {
                pg.update(name, None, Some(format!("{done} found")));
            } else {
                pg.update(
                    name,
                    Some(done as f32 / total.max(1) as f32),
                    Some(format!("{done}/{total}")),
                );
            }
        };

        let prepared_upsert = if let (Some(db), false) = (read_db.as_ref(), upsert_paths.is_empty()) {
            match db.prepare_scan_library_paths_with_progress(&upsert_paths, &on_progress) {
                Ok(p) => Some(p),
                Err(e) => {
                    send_bg(
                        tx,
                        LibraryJobMsg::ScanError(format!("Incremental scan failed: {e}")),
                    );
                    return;
                }
            }
        } else {
            None
        };

        let prepared_reconcile = if let (Some(db), false) = (read_db.as_ref(), reconcile_dirs.is_empty()) {
            match db.prepare_scan_library_reconcile_dirs_with_progress(&reconcile_dirs, &on_progress) {
                Ok(p) => Some(p),
                Err(e) => {
                    send_bg(
                        tx,
                        LibraryJobMsg::ScanError(format!("Incremental reconcile failed: {e}")),
                    );
                    return;
                }
            }
        } else {
            None
        };

        pg.update("Saving updates...", Some(0.99), None);
        match db_writer.exec_sync(move |db| {
            let mut upserted_ids = Vec::new();
            let mut demoted_ids = Vec::new();
            if let Some(p) = prepared_upsert {
                let (_, ids, dem) = db.commit_prepared_scan_with_demoted(p)?;
                upserted_ids.extend(ids);
                demoted_ids.extend(dem);
            }
            if let Some(p) = prepared_reconcile {
                let (_, ids, dem) = db.commit_prepared_scan_with_demoted(p)?;
                upserted_ids.extend(ids);
                demoted_ids.extend(dem);
            }
            if !removed_paths.is_empty() {
                demoted_ids.extend(db.demote_removed_paths(&removed_paths)?);
            }
            let tracks = if upserted_ids.is_empty() {
                Vec::new()
            } else {
                db.load_tracks_by_ids(&upserted_ids)?
            };
            Ok((tracks, demoted_ids))
        }) {
            Ok((tracks, demoted_ids)) => {
                send_bg(tx, LibraryJobMsg::IncrementalLibraryPathsDone { tracks, demoted_ids })
            }
            Err(e) => send_bg(
                tx,
                LibraryJobMsg::ScanError(format!("Incremental scan commit failed: {e}")),
            ),
        }
    });
}

/// Drops paths whose ancestor directory is already covered by `reconcile_dirs` or another
/// directory in `paths`, so creating an album folder with hundreds of files walks it only once.
fn prune_redundant_paths(paths: Vec<PathBuf>, reconcile_dirs: &[PathBuf]) -> Vec<PathBuf> {
    let existing: Vec<PathBuf> = paths.into_iter().filter(|p| p.exists()).collect();
    let dir_set: Vec<PathBuf> = existing
        .iter()
        .filter(|p| p.is_dir())
        .chain(reconcile_dirs.iter())
        .cloned()
        .collect();
    existing
        .into_iter()
        .filter(|p| {
            !dir_set
                .iter()
                .any(|d| d != p && p.starts_with(d))
        })
        .collect()
}

/// Resolves a smart new-playlist name for OS-dropped paths:
/// single directory → folder name, single file → file stem, multiple items → `None`.
pub(crate) fn playlist_name_for_import_paths(paths: &[PathBuf]) -> Option<String> {
    if paths.len() != 1 {
        return None;
    }
    let p = &paths[0];
    let os_name = if p.is_dir() {
        p.file_name()
    } else {
        p.file_stem().or_else(|| p.file_name())
    };
    os_name
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub(crate) fn spawn_import_paths(
    db_path: PathBuf,
    db_writer: DbWriter,
    playlist_files: Vec<PathBuf>,
    media_paths: Vec<PathBuf>,
    target_playlist_idx: Option<usize>,
    insert_at: Option<usize>,
    auto_play_first: bool,
    progress: Arc<TaskProgressTracker>,
    tx: Sender<BgJobMsg>,
) {
    let suggested = playlist_name_for_import_paths(&media_paths);
    let label = suggested.clone().unwrap_or_default();
    let initial_label = suggested.unwrap_or_else(|| "Imported Files".to_string());

    spawn_worker("rb-import-paths", tx, BgJobMsg::TrackedJobError, move |tx| {
        let pg = progress.start(3, "Importing", initial_label);
        let read_db = match LibraryDb::open(&db_path) {
            Ok(db) => db,
            Err(e) => {
                send_bg(
                    tx,
                    BgJobMsg::TrackedJobError(format!("Failed to open library DB for import: {e}")),
                );
                return;
            }
        };

        for p in playlist_files {
            match load_playlist_file(&p) {
                Ok(entries) => {
                    let mut local_paths = Vec::new();
                    let mut stream_entries = Vec::new();
                    for entry in entries {
                        let s = entry.path.to_string_lossy();
                        if s.starts_with("http://") || s.starts_with("https://") {
                            stream_entries.push(entry);
                        } else {
                            local_paths.push(entry.path);
                        }
                    }

                    let mut pl_ids = Vec::new();
                    let mut loaded_tracks = Vec::new();
                    if !local_paths.is_empty() {
                        match read_db.prepare_scan_paths_with_progress(
                            &local_paths,
                            &|done, total, path| {
                                let name = short_scan_name(path);
                                if total == 0 {
                                    pg.update(name, None, Some(format!("{done} found")));
                                } else {
                                    pg.update(
                                        name,
                                        Some(done as f32 / total.max(1) as f32),
                                        Some(format!("{done}/{total}")),
                                    );
                                }
                            },
                        ) {
                            Ok(prepared) => {
                                match db_writer.exec_sync(move |db| {
                                    let (_, ids) = db.commit_prepared_scan(prepared)?;
                                    let tracks = db.load_tracks_by_ids(&ids)?;
                                    Ok((ids, tracks))
                                }) {
                                    Ok((ids, tracks)) => {
                                        pl_ids.extend(ids);
                                        loaded_tracks.extend(tracks);
                                    }
                                    Err(e) => {
                                        send_bg(
                                            tx,
                                            BgJobMsg::Warning(format!(
                                                "Failed saving imported playlist tracks: {e}"
                                            )),
                                        );
                                    }
                                }
                            }
                            Err(e) => {
                                send_bg(
                                    tx,
                                    BgJobMsg::Warning(format!(
                                        "Failed to scan playlist entries in {}: {e}",
                                        p.display()
                                    )),
                                );
                            }
                        }
                    }
                    if !stream_entries.is_empty() {
                        match db_writer.exec_sync(move |db| {
                            let mut ids = Vec::with_capacity(stream_entries.len());
                            let mut trks = Vec::with_capacity(stream_entries.len());
                            for entry in stream_entries {
                                let mut track = Track::new_stream(entry.path, entry.title.as_deref());
                                let tid = db.upsert_single_track(&track)?;
                                track.id = tid;
                                ids.push(tid);
                                trks.push(track);
                            }
                            Ok((ids, trks))
                        }) {
                            Ok((ids, trks)) => {
                                pl_ids.extend(ids);
                                loaded_tracks.extend(trks);
                            }
                            Err(e) => {
                                send_bg(
                                    tx,
                                    BgJobMsg::Warning(format!(
                                        "DB error importing streams from {}: {e}",
                                        p.display()
                                    )),
                                );
                            }
                        }
                    }
                    if !pl_ids.is_empty() {
                        let pl_name = p
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("Imported Playlist")
                            .to_string();
                        send_bg(
                            tx,
                            LibraryJobMsg::ImportedPlaylistFile {
                                name: pl_name,
                                tracks: loaded_tracks,
                                track_ids: pl_ids,
                                auto_play_first,
                            },
                        );
                    }
                }
                Err(e) => {
                    send_bg(
                        tx,
                        BgJobMsg::Warning(format!(
                            "Failed to load playlist {}: {e}",
                            p.display()
                        )),
                    );
                }
            }
        }

        if media_paths.is_empty() {
            send_bg(
                tx,
                LibraryJobMsg::ImportPathsDone {
                    target_playlist_idx,
                    insert_at,
                    tracks: Vec::new(),
                    added_ids: Vec::new(),
                    label,
                    auto_play_first: false,
                },
            );
            return;
        }

        match read_db.prepare_scan_paths_with_progress(&media_paths, &|done, total, path| {
            let name = short_scan_name(path);
            if total == 0 {
                pg.update(name, None, Some(format!("{done} found")));
            } else {
                pg.update(
                    name,
                    Some(done as f32 / total.max(1) as f32),
                    Some(format!("{done}/{total}")),
                );
            }
        }) {
            Ok(prepared) => {
                pg.update("Saving imported tracks...", Some(0.99), None);
                match db_writer.exec_sync(move |db| {
                    let (_, added_ids) = db.commit_prepared_scan(prepared)?;
                    let tracks = db.load_tracks_by_ids(&added_ids)?;
                    Ok((added_ids, tracks))
                }) {
                    Ok((added_ids, tracks)) => {
                        send_bg(
                            tx,
                            LibraryJobMsg::ImportPathsDone {
                                target_playlist_idx,
                                insert_at,
                                tracks,
                                added_ids,
                                label,
                                auto_play_first,
                            },
                        );
                    }
                    Err(e) => {
                        send_bg(
                            tx,
                            BgJobMsg::TrackedJobError(format!(
                                "Failed to commit imported tracks: {e}"
                            )),
                        );
                    }
                }
            }
            Err(e) => {
                send_bg(
                    tx,
                    BgJobMsg::TrackedJobError(format!("Import failed: {e}")),
                );
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playlist_name_for_import_paths_handles_dir_file_and_multi() {
        let tmp = std::env::temp_dir().join(format!(
            "sonde_import_name_test_{}",
            std::process::id()
        ));
        let dir = tmp.join("Ambient Mix");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("01 - Track.flac");
        std::fs::write(&file, b"").unwrap();

        assert_eq!(
            playlist_name_for_import_paths(&[dir.clone()]).as_deref(),
            Some("Ambient Mix")
        );
        assert_eq!(
            playlist_name_for_import_paths(&[file.clone()]).as_deref(),
            Some("01 - Track")
        );
        assert_eq!(playlist_name_for_import_paths(&[dir.clone(), file]), None);
        assert_eq!(playlist_name_for_import_paths(&[]), None);

        let _ = std::fs::remove_dir_all(&tmp);
    }
}

