use super::BgJobMsg;
use crossbeam_channel::{Sender, bounded, unbounded};
use rb_core::{Playlist, PlaylistId, TrackId};
use rb_library::{LibraryDb, LibraryError, PlayHistoryRecord};
use std::path::PathBuf;
use std::thread::JoinHandle;
use tracing::{error, warn};

type DbWriteTask = Box<dyn FnOnce(&mut LibraryDb) + Send>;

pub(crate) enum DbWriteMsg {
    SavePlaylist(Playlist),
    ReorderPlaylists(Vec<PlaylistId>),
    RecordPlay(Box<PlayHistoryRecord>),
    ResetTracksPlayCount(Vec<TrackId>),
    SetTracksRating(Vec<TrackId>, Option<u8>),
    RemoveLibraryRoot {
        root: PathBuf,
        remaining_roots: Vec<PathBuf>,
    },
    SaveArtworkThumb {
        key: String,
        sig: i64,
        png_bytes: Vec<u8>,
        dominant_rgb: Option<[u8; 3]>,
    },
    SaveWaveform {
        track_id: TrackId,
        peaks: Vec<f32>,
    },
    SaveLyricsCache {
        track_id: TrackId,
        raw_lyrics: String,
    },
    RecordNegativeLookup {
        kind: String,
        cache_key: String,
        now_unix: i64,
    },
    ClearNegativeLookup {
        kind: String,
        cache_key: String,
    },
    Exec(DbWriteTask),
    Shutdown,
}

/// Single FIFO writer handle serializing every SQLite write across the entire application
/// so concurrent workers never hit `SQLITE_BUSY` ("database is locked").
#[derive(Clone)]
pub(crate) struct DbWriter {
    tx: Sender<DbWriteMsg>,
}

impl DbWriter {
    pub(crate) fn send(&self, msg: DbWriteMsg) -> bool {
        if let Err(e) = self.tx.send(msg) {
            warn!("DB writer channel closed: {e}");
            false
        } else {
            true
        }
    }

    pub(crate) fn exec_sync<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut LibraryDb) -> Result<T, LibraryError> + Send + 'static,
    ) -> Result<T, LibraryError> {
        let (resp_tx, resp_rx) = bounded(1);
        self.tx
            .send(DbWriteMsg::Exec(Box::new(move |db| {
                let _ = resp_tx.send(f(db));
            })))
            .map_err(|_| {
                LibraryError::Io(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "DB writer channel closed",
                ))
            })?;
        resp_rx.recv().map_err(|_| {
            LibraryError::Io(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "DB writer worker disconnected",
            ))
        })?
    }
}

pub(crate) fn spawn_db_writer(
    db_path: PathBuf,
    bg_tx: Sender<BgJobMsg>,
) -> Result<(DbWriter, JoinHandle<()>), LibraryError> {
    let (tx, rx) = unbounded::<DbWriteMsg>();
    let (init_tx, init_rx) = bounded::<Result<(), LibraryError>>(1);
    let join = std::thread::Builder::new()
        .name("rb-db-writer".into())
        .spawn(move || {
            let mut db = match LibraryDb::open(&db_path) {
                Ok(db) => {
                    let _ = init_tx.send(Ok(()));
                    db
                }
                Err(e) => {
                    error!("DB writer failed to open DB: {e}");
                    let _ = init_tx.send(Err(e));
                    return;
                }
            };
            'writer_loop: while let Ok(first) = rx.recv() {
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
                    if matches!(msg, DbWriteMsg::Shutdown) {
                        break 'writer_loop;
                    }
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
                        DbWriteMsg::ReorderPlaylists(ids) => {
                            if let Err(e) = db.reorder_playlists(&ids) {
                                warn!("Failed to persist playlist tab order: {e}");
                            }
                        }
                        DbWriteMsg::RecordPlay(event) => {
                            if let Err(e) = db.record_play_event(&event) {
                                warn!("Failed to persist play history event: {e}");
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
                        DbWriteMsg::SaveArtworkThumb {
                            key,
                            sig,
                            png_bytes,
                            dominant_rgb,
                        } => {
                            if let Err(e) =
                                db.save_artwork_thumb(&key, sig, &png_bytes, dominant_rgb)
                            {
                                warn!("Failed to cache artwork thumbnail for '{key}': {e}");
                            }
                        }
                        DbWriteMsg::SaveWaveform { track_id, peaks } => {
                            if let Err(e) = db.save_waveform(track_id, &peaks) {
                                warn!(
                                    "Failed to cache waveform peaks for track {}: {e}",
                                    track_id.0
                                );
                            }
                        }
                        DbWriteMsg::SaveLyricsCache {
                            track_id,
                            raw_lyrics,
                        } => {
                            if let Err(e) = db.save_lyrics_cache(track_id, &raw_lyrics) {
                                warn!("Failed to cache lyrics in DB: {e}");
                            }
                        }
                        DbWriteMsg::RecordNegativeLookup {
                            kind,
                            cache_key,
                            now_unix,
                        } => {
                            if let Err(e) = db.record_negative_lookup(&kind, &cache_key, now_unix) {
                                warn!("Failed to record negative lookup cache ({kind}): {e}");
                            }
                        }
                        DbWriteMsg::ClearNegativeLookup { kind, cache_key } => {
                            if let Err(e) = db.clear_negative_lookup(&kind, &cache_key) {
                                warn!("Failed to clear negative lookup cache ({kind}): {e}");
                            }
                        }
                        DbWriteMsg::Exec(task) => task(&mut db),
                        DbWriteMsg::Shutdown => break 'writer_loop,
                    }
                }
            }
        })
        .map_err(LibraryError::Io)?;
    match init_rx.recv() {
        Ok(Ok(())) => Ok((DbWriter { tx }, join)),
        Ok(Err(e)) => {
            let _ = join.join();
            Err(e)
        }
        Err(_) => {
            let _ = join.join();
            Err(LibraryError::Io(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "DB writer worker exited during initialization",
            )))
        }
    }
}

