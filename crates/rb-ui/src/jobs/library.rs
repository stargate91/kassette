use super::{BgJobMsg, DbWriter, LibraryJobMsg};
use super::runtime::{send_bg, spawn_worker};
use crossbeam_channel::Sender;
use rb_core::Track;
use rb_library::LibraryDb;
use rb_library::m3u::load_playlist_file;
use std::path::PathBuf;

pub(crate) fn spawn_directory_scan(
    db_path: PathBuf,
    db_writer: DbWriter,
    roots: Vec<PathBuf>,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-dir-scan", tx, |e| LibraryJobMsg::ScanError(e).into(), move |tx| {
        let prepared = match LibraryDb::open(&db_path)
            .and_then(|db| db.prepare_scan_directories(&roots))
        {
            Ok(p) => p,
            Err(e) => {
                send_bg(tx, LibraryJobMsg::ScanError(e.to_string()));
                return;
            }
        };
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
    paths: Vec<PathBuf>,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-inc-scan", tx, |e| LibraryJobMsg::ScanError(e).into(), move |tx| {
        let prepared = match LibraryDb::open(&db_path)
            .and_then(|db| db.prepare_scan_library_paths_collecting_ids(&paths))
        {
            Ok(p) => p,
            Err(e) => {
                send_bg(
                    tx,
                    LibraryJobMsg::ScanError(format!("Incremental scan failed: {e}")),
                );
                return;
            }
        };
        match db_writer.exec_sync(move |db| {
            let (_, ids) = db.commit_prepared_scan(prepared)?;
            db.load_tracks_by_ids(&ids)
        }) {
            Ok(tracks) => send_bg(tx, LibraryJobMsg::IncrementalLibraryPathsDone { tracks }),
            Err(e) => send_bg(
                tx,
                LibraryJobMsg::ScanError(format!("Incremental scan commit failed: {e}")),
            ),
        }
    });
}

pub(crate) fn spawn_import_paths(
    db_path: PathBuf,
    db_writer: DbWriter,
    playlist_files: Vec<PathBuf>,
    media_paths: Vec<PathBuf>,
    target_playlist_idx: Option<usize>,
    auto_play_first: bool,
    tx: Sender<BgJobMsg>,
) {
    let label = media_paths
        .first()
        .and_then(|p| p.file_name().or_else(|| p.file_stem()))
        .and_then(|s| s.to_str())
        .unwrap_or("Imported Files")
        .to_string();

    spawn_worker("rb-import-paths", tx, BgJobMsg::TrackedJobError, move |tx| {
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
                        match read_db.prepare_scan_paths_collecting_ids(&local_paths) {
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
                    tracks: Vec::new(),
                    added_ids: Vec::new(),
                    label,
                    auto_play_first: false,
                },
            );
            return;
        }

        match read_db.prepare_scan_paths_collecting_ids(&media_paths) {
            Ok(prepared) => {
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

