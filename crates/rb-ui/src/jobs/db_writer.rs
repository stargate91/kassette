use super::BgJobMsg;
use crossbeam_channel::{Sender, unbounded};
use rb_core::{Playlist, TrackId};
use rb_library::LibraryDb;
use std::path::PathBuf;
use std::thread::JoinHandle;
use tracing::{error, warn};

pub(crate) enum DbWriteMsg {
    SavePlaylist(Playlist),
    IncrementPlayCount {
        track_id: TrackId,
        played_at_unix: i64,
    },
    ResetTracksPlayCount(Vec<TrackId>),
    SetTracksRating(Vec<TrackId>, Option<u8>),
    RemoveLibraryRoot {
        root: PathBuf,
        remaining_roots: Vec<PathBuf>,
    },
}

pub(crate) fn spawn_playlist_writer(
    db_path: PathBuf,
    bg_tx: Sender<BgJobMsg>,
) -> (Sender<DbWriteMsg>, JoinHandle<()>) {
    let (tx, rx) = unbounded::<DbWriteMsg>();
    let join = std::thread::Builder::new()
        .name("rb-db-writer".into())
        .spawn(move || {
            let mut db = match LibraryDb::open(&db_path) {
                Ok(db) => db,
                Err(e) => {
                    error!("Playlist writer failed to open DB: {e}");
                    let _ = bg_tx.send(BgJobMsg::Warning(format!(
                        "Playlist background writer unavailable: {e}"
                    )));
                    return;
                }
            };
            while let Ok(first) = rx.recv() {
                // Coalesce rapid updates targeting the same playlist ID.
                let mut batch: Vec<DbWriteMsg> = vec![first];
                for next in rx.try_iter() {
                    if let DbWriteMsg::SavePlaylist(ref pl) = next
                        && pl.id.0 > 0
                        && let Some(pos) = batch.iter().position(
                            |m| matches!(m, DbWriteMsg::SavePlaylist(existing) if existing.id == pl.id),
                        )
                    {
                        batch[pos] = next;
                    } else {
                        batch.push(next);
                    }
                }
                for msg in batch {
                    match msg {
                        DbWriteMsg::SavePlaylist(pl) => {
                            if let Err(e) = db.save_playlist(&pl) {
                                error!("Failed to persist playlist '{}': {e}", pl.name);
                                let _ = bg_tx.send(BgJobMsg::Warning(format!(
                                    "Failed to save playlist '{}': {e}",
                                    pl.name
                                )));
                            }
                        }
                        DbWriteMsg::IncrementPlayCount {
                            track_id,
                            played_at_unix,
                        } => {
                            if let Err(e) = db.increment_play_count_at(track_id, played_at_unix) {
                                warn!(
                                    "Failed to increment play_count for track {}: {e}",
                                    track_id.0
                                );
                            }
                        }
                        DbWriteMsg::ResetTracksPlayCount(ids) => {
                            if let Err(e) = db.reset_tracks_play_count_batch(&ids) {
                                error!(
                                    "Failed to reset play_count for {} track(s): {e}",
                                    ids.len()
                                );
                                let _ = bg_tx.send(BgJobMsg::Warning(format!(
                                    "Failed to reset play count: {e}"
                                )));
                            }
                        }
                        DbWriteMsg::SetTracksRating(ids, rating) => {
                            if let Err(e) = db.set_tracks_rating_batch(&ids, rating) {
                                error!("Failed to update rating for {} track(s): {e}", ids.len());
                                let _ = bg_tx.send(BgJobMsg::Warning(format!(
                                    "Failed to save track rating: {e}"
                                )));
                            }
                        }
                        DbWriteMsg::RemoveLibraryRoot {
                            root,
                            remaining_roots,
                        } => {
                            if let Err(e) = db.remove_root(&root) {
                                warn!("Failed to remove root {}: {e}", root.display());
                                let _ = bg_tx.send(BgJobMsg::Warning(format!(
                                    "DB error removing root {}: {e}",
                                    root.display()
                                )));
                            }
                            if let Err(e) = db.demote_tracks_outside_roots(&remaining_roots) {
                                warn!(
                                    "Failed to update library membership after root removal: {e}"
                                );
                                let _ = bg_tx.send(BgJobMsg::Warning(format!(
                                    "DB error updating library membership after root removal: {e}"
                                )));
                            }
                        }
                    }
                }
            }
        })
        .expect("failed to spawn playlist writer thread");
    (tx, join)
}

