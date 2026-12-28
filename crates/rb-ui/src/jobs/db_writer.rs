use super::BgJobMsg;
use crate::settings::PersistedUiState;
use crossbeam_channel::{Sender, bounded, unbounded};
use rb_core::{Playlist, PlaylistId, TrackId};
use rb_library::{LibraryDb, LibraryError, PlayHistoryRecord};
use std::path::PathBuf;
use std::thread::JoinHandle;
use tracing::{error, warn};

type DbWriteTask = Box<dyn FnOnce(&mut LibraryDb) + Send>;

pub(crate) enum DbWriteMsg {
    SavePlaylist(Playlist),
    SaveUiState {
        state: Box<PersistedUiState>,
        corrupt_backup: Option<String>,
    },
    ReorderPlaylists(Vec<PlaylistId>),
    RecordPlay(Box<PlayHistoryRecord>),
    ResetTracksPlayCount(Vec<TrackId>),
    SetTracksRating(Vec<TrackId>, Option<u8>),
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

fn is_batchable_cache_msg(msg: &DbWriteMsg) -> bool {
    matches!(
        msg,
        DbWriteMsg::SaveArtworkThumb { .. }
            | DbWriteMsg::SaveWaveform { .. }
            | DbWriteMsg::SaveLyricsCache { .. }
            | DbWriteMsg::RecordNegativeLookup { .. }
            | DbWriteMsg::ClearNegativeLookup { .. }
    )
}

fn apply_single_db_msg(
    db: &mut LibraryDb,
    bg_tx: &Sender<BgJobMsg>,
    msg: DbWriteMsg,
) -> bool {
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
        DbWriteMsg::SaveUiState {
            state,
            mut corrupt_backup,
        } => {
            if let Err(e) = state.save_to_db(db, &mut corrupt_backup) {
                warn!("Failed to persist UI state to SQLite: {e}");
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
                error!("Failed to reset play_count for {} track(s): {e}", ids.len());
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
        DbWriteMsg::SaveArtworkThumb {
            key,
            sig,
            png_bytes,
            dominant_rgb,
        } => {
            if let Err(e) = db.save_artwork_thumb(&key, sig, &png_bytes, dominant_rgb) {
                warn!("Failed to cache artwork thumbnail for '{key}': {e}");
            }
        }
        DbWriteMsg::SaveWaveform { track_id, peaks } => {
            if let Err(e) = db.save_waveform(track_id, &peaks) {
                warn!("Failed to cache waveform peaks for track {}: {e}", track_id.0);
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
        DbWriteMsg::Exec(task) => task(db),
        DbWriteMsg::Shutdown => return false,
    }
    true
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
    writer_dead: std::sync::Arc<std::sync::atomic::AtomicBool>,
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
                    writer_dead.store(true, std::sync::atomic::Ordering::Release);
                    let _ = init_tx.send(Err(e));
                    return;
                }
            };
            let bg_tx_loop = bg_tx.clone();
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                'writer_loop: while let Ok(first) = rx.recv() {
                    // Coalesce rapid updates targeting the same playlist ID, UI state snapshot, or artwork key.
                    let mut batch: Vec<DbWriteMsg> = vec![first];
                    for next in rx.try_iter() {
                        match next {
                            DbWriteMsg::SavePlaylist(ref pl) if pl.id.0 > 0 => {
                                if let Some(pos) = batch.iter().position(
                                    |m| matches!(m, DbWriteMsg::SavePlaylist(existing) if existing.id == pl.id),
                                ) {
                                    batch[pos] = next;
                                } else {
                                    batch.push(next);
                                }
                            }
                            DbWriteMsg::SaveUiState {
                                state,
                                corrupt_backup,
                            } => {
                                if let Some(pos) = batch
                                    .iter()
                                    .position(|m| matches!(m, DbWriteMsg::SaveUiState { .. }))
                                {
                                    let prev_bak = match &mut batch[pos] {
                                        DbWriteMsg::SaveUiState {
                                            corrupt_backup: existing_bak,
                                            ..
                                        } => existing_bak.take(),
                                        _ => None,
                                    };
                                    batch[pos] = DbWriteMsg::SaveUiState {
                                        state,
                                        corrupt_backup: prev_bak.or(corrupt_backup),
                                    };
                                } else {
                                    batch.push(DbWriteMsg::SaveUiState {
                                        state,
                                        corrupt_backup,
                                    });
                                }
                            }
                            DbWriteMsg::SaveArtworkThumb { ref key, .. } => {
                                if let Some(pos) = batch.iter().position(
                                    |m| matches!(m, DbWriteMsg::SaveArtworkThumb { key: k, .. } if k == key),
                                ) {
                                    batch[pos] = next;
                                } else {
                                    batch.push(next);
                                }
                            }
                            other => batch.push(other),
                        }
                    }

                    while !batch.is_empty() {
                        if matches!(batch[0], DbWriteMsg::Shutdown) {
                            break 'writer_loop;
                        }
                        if is_batchable_cache_msg(&batch[0]) {
                            let end = batch
                                .iter()
                                .take_while(|m| is_batchable_cache_msg(m))
                                .count();
                            if end >= 2 {
                                let run: Vec<DbWriteMsg> = batch.drain(..end).collect();
                                if let Err(e) = db.with_write_batch(|db| {
                                    for msg in run {
                                        let _ = apply_single_db_msg(db, &bg_tx_loop, msg);
                                    }
                                }) {
                                    warn!("Failed committing batched DB cache writes: {e}");
                                }
                                continue;
                            }
                        }
                        let msg = batch.remove(0);
                        if !apply_single_db_msg(&mut db, &bg_tx_loop, msg) {
                            break 'writer_loop;
                        }
                    }
                }
            }));
            writer_dead.store(true, std::sync::atomic::Ordering::Release);
            if res.is_err() {
                error!("rb-db-writer panicked unexpectedly; further DB writes disabled");
                let _ = bg_tx.send(BgJobMsg::Error(
                    "Database writer thread panicked; restart Kassette to resume writes.".into(),
                ));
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

