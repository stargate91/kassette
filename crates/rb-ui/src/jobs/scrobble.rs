use super::{BgJobMsg, DbWriter, LastfmJobMsg};
use super::runtime::send_bg;
use crossbeam_channel::{RecvTimeoutError, Sender, unbounded};
use rb_core::TrackId;
use rb_library::{LibraryDb, LibraryError, PendingScrobble};
use rb_services::lastfm::{
    AuthSessionPoll, LastfmConfig, LastfmError, auth_get_session, auth_get_token,
    set_track_love, update_now_playing,
};
use rb_services::scrobble::{
    ScrobblePayload, ScrobbleStore, ScrobbleTransition, ScrobbleWorkerState,
    flush_pending_scrobbles_with_store,
};
use std::path::PathBuf;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tracing::{error, info, warn};

struct FifoScrobbleStore {
    read_db: LibraryDb,
    writer: DbWriter,
}

impl ScrobbleStore for FifoScrobbleStore {
    fn load_pending_scrobbles(&self, limit: usize) -> Result<Vec<PendingScrobble>, LibraryError> {
        self.read_db.load_pending_scrobbles(limit)
    }

    fn pending_scrobble_count(&self) -> Result<usize, LibraryError> {
        self.read_db.pending_scrobble_count()
    }

    fn delete_scrobbles(&mut self, ids: &[i64]) -> Result<(), LibraryError> {
        let owned = ids.to_vec();
        self.writer.exec_sync(move |db| db.delete_scrobbles(&owned))
    }

    fn mark_scrobbles_failed(
        &mut self,
        ids: &[i64],
        err: &str,
        now_unix: i64,
    ) -> Result<(), LibraryError> {
        let owned = ids.to_vec();
        let err_s = err.to_string();
        self.writer
            .exec_sync(move |db| db.mark_scrobbles_failed(&owned, &err_s, now_unix))
    }
}

pub(crate) enum ScrobbleCmd {
    UpdateConfig(LastfmConfig),
    NowPlaying(ScrobblePayload),
    EnqueueAndFlush(PendingScrobble),
    FlushNow,
    SetLove {
        track_id: TrackId,
        artist: String,
        track: String,
        loved: bool,
    },
    StartAuth {
        api_key: String,
        api_secret: String,
    },
    PollAuthOnce,
    CancelAuth,
    Shutdown,
}

pub(crate) fn send_scrobble_cmd(tx: Option<&Sender<ScrobbleCmd>>, cmd: ScrobbleCmd) {
    if let Some(tx) = tx
        && let Err(e) = tx.send(cmd)
    {
        warn!("Last.fm worker command channel closed: {e}");
    }
}

pub(crate) fn send_scrobble_transition(
    tx: Option<&Sender<ScrobbleCmd>>,
    tr: ScrobbleTransition,
) {
    if let Some(item) = tr.finalized {
        send_scrobble_cmd(tx, ScrobbleCmd::EnqueueAndFlush(item));
    }
    if let Some(np) = tr.now_playing {
        send_scrobble_cmd(tx, ScrobbleCmd::NowPlaying(np));
    }
}

struct PendingAuth {
    api_key: String,
    api_secret: String,
    token: String,
    next_poll: Instant,
    expires_at: Instant,
}

pub(crate) fn spawn_scrobble_worker(
    db_path: PathBuf,
    db_writer: DbWriter,
    initial_cfg: LastfmConfig,
    bg_tx: Sender<BgJobMsg>,
) -> (Sender<ScrobbleCmd>, JoinHandle<()>) {
    let (tx, rx) = unbounded::<ScrobbleCmd>();
    let join = std::thread::Builder::new()
        .name("rb-lastfm".into())
        .spawn(move || {
            let read_db = match LibraryDb::open(&db_path) {
                Ok(db) => db,
                Err(e) => {
                    error!("Last.fm worker failed to open DB: {e}");
                    send_bg(
                        &bg_tx,
                        LastfmJobMsg::Status {
                            pending_count: 0,
                            last_scrobbled: None,
                            last_error: Some(format!("Scrobble DB error: {e}")),
                            auth_invalid: false,
                        },
                    );
                    return;
                }
            };
            let mut store = FifoScrobbleStore {
                read_db,
                writer: db_writer,
            };

            let mut cfg = initial_cfg;
            let mut pending_auth: Option<PendingAuth> = None;
            let mut worker_state = ScrobbleWorkerState::default();
            let mut next_flush_at = if cfg.enabled && cfg.is_connected() {
                Some(Instant::now() + Duration::from_secs(2))
            } else {
                None
            };

            let init_count = match store.read_db.pending_scrobble_count() {
                Ok(n) => n,
                Err(e) => {
                    warn!("Failed to read initial pending scrobble count: {e}");
                    0
                }
            };
            if init_count > 0 {
                send_bg(
                    &bg_tx,
                    LastfmJobMsg::Status {
                        pending_count: init_count,
                        last_scrobbled: None,
                        last_error: None,
                        auth_invalid: false,
                    },
                );
            }

            loop {
                let wait_dur = compute_next_wake(pending_auth.as_ref(), next_flush_at);
                let cmd = match wait_dur {
                    Some(d) => match rx.recv_timeout(d) {
                        Ok(c) => Some(c),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => break,
                    },
                    None => match rx.recv() {
                        Ok(c) => Some(c),
                        Err(_) => break,
                    },
                };

                if let Some(c) = cmd {
                    match c {
                        ScrobbleCmd::UpdateConfig(new_cfg) => {
                            let session_changed = new_cfg.session_key != cfg.session_key
                                || new_cfg.custom_api_key != cfg.custom_api_key;
                            cfg = new_cfg;
                            if session_changed {
                                worker_state.auth_invalid = false;
                                worker_state.last_error = None;
                            }
                            if cfg.enabled && cfg.is_connected() && !worker_state.auth_invalid {
                                next_flush_at = Some(Instant::now());
                            } else {
                                next_flush_at = None;
                            }
                        }
                        ScrobbleCmd::NowPlaying(payload) => {
                            if cfg.enabled
                                && cfg.send_now_playing
                                && !worker_state.auth_invalid
                                && let Some(creds) = cfg.resolve_session()
                            {
                                match update_now_playing(&creds, &payload) {
                                    Ok(()) => {}
                                    Err(LastfmError::AuthInvalid(msg)) => {
                                        warn!("Last.fm session rejected on Now Playing: {msg}");
                                        worker_state.auth_invalid = true;
                                        worker_state.last_error = Some(msg);
                                        next_flush_at = None;
                                        publish_status(&store.read_db, &bg_tx, &worker_state);
                                    }
                                    Err(e) => {
                                        warn!("Last.fm Now Playing failed: {e}");
                                    }
                                }
                            }
                        }
                        ScrobbleCmd::EnqueueAndFlush(item) => {
                            let item_clone = item.clone();
                            match store.writer.exec_sync(move |db| db.enqueue_scrobble(&item_clone)) {
                                Ok(_) => {
                                    if cfg.enabled && cfg.is_connected() && !worker_state.auth_invalid {
                                        next_flush_at = Some(Instant::now());
                                    } else {
                                        publish_status(&store.read_db, &bg_tx, &worker_state);
                                    }
                                }
                                Err(e) => {
                                    error!("Failed to enqueue pending scrobble: {e}");
                                    worker_state.last_error = Some(format!("Scrobble queue DB error: {e}"));
                                    publish_status(&store.read_db, &bg_tx, &worker_state);
                                }
                            }
                        }
                        ScrobbleCmd::FlushNow => {
                            if cfg.is_connected() {
                                worker_state.auth_invalid = false;
                                worker_state.last_error = None;
                                next_flush_at = Some(Instant::now());
                            }
                        }
                        ScrobbleCmd::SetLove {
                            track_id,
                            artist,
                            track,
                            loved,
                        } => {
                            if let Some(creds) = cfg.resolve_session() {
                                match set_track_love(&creds, &artist, &track, loved) {
                                    Ok(()) => {
                                        send_bg(
                                            &bg_tx,
                                            LastfmJobMsg::LoveDone {
                                                track_id,
                                                loved,
                                                label: format!("{artist} - {track}"),
                                            },
                                        );
                                    }
                                    Err(LastfmError::AuthInvalid(msg)) => {
                                        worker_state.auth_invalid = true;
                                        worker_state.last_error = Some(msg);
                                        publish_status(&store.read_db, &bg_tx, &worker_state);
                                    }
                                    Err(e) => {
                                        warn!("Last.fm love failed: {e}");
                                        worker_state.last_error = Some(e.to_string());
                                        publish_status(&store.read_db, &bg_tx, &worker_state);
                                    }
                                }
                            }
                        }
                        ScrobbleCmd::StartAuth {
                            api_key,
                            api_secret,
                        } => match auth_get_token(&api_key, &api_secret) {
                            Ok((token, auth_url)) => {
                                let now = Instant::now();
                                pending_auth = Some(PendingAuth {
                                    api_key,
                                    api_secret,
                                    token,
                                    next_poll: now + Duration::from_secs(3),
                                    expires_at: now + Duration::from_secs(180),
                                });
                                send_bg(&bg_tx, LastfmJobMsg::AuthStarted { auth_url });
                            }
                            Err(e) => {
                                send_bg(&bg_tx, LastfmJobMsg::AuthFailed(e));
                            }
                        },
                        ScrobbleCmd::PollAuthOnce => {
                            if let Some(ref mut pa) = pending_auth {
                                pa.next_poll = Instant::now();
                            }
                        }
                        ScrobbleCmd::CancelAuth => {
                            pending_auth = None;
                        }
                        ScrobbleCmd::Shutdown => break,
                    }
                }

                if let Some(pa) = pending_auth.as_mut()
                    && Instant::now() >= pa.next_poll
                {
                    if Instant::now() >= pa.expires_at {
                        pending_auth = None;
                        send_bg(
                            &bg_tx,
                            LastfmJobMsg::AuthFailed(
                                "Last.fm authorization timed out after 3 minutes.".into(),
                            ),
                        );
                    } else {
                        match auth_get_session(&pa.api_key, &pa.api_secret, &pa.token) {
                            Ok(AuthSessionPoll::Ready {
                                username,
                                session_key,
                            }) => {
                                info!("Last.fm connected as '{username}'");
                                pending_auth = None;
                                worker_state.auth_invalid = false;
                                worker_state.last_error = None;
                                send_bg(
                                    &bg_tx,
                                    LastfmJobMsg::AuthCompleted {
                                        username,
                                        session_key,
                                    },
                                );
                            }
                            Ok(AuthSessionPoll::Pending) => {
                                pa.next_poll = Instant::now() + Duration::from_secs(2);
                            }
                            Err(e) => {
                                pending_auth = None;
                                send_bg(&bg_tx, LastfmJobMsg::AuthFailed(e.to_string()));
                            }
                        }
                    }
                }

                if let Some(due) = next_flush_at
                    && Instant::now() >= due
                {
                    next_flush_at =
                        flush_pending_scrobbles_with_store(&mut store, &cfg, &mut worker_state)
                            .map(|delay| Instant::now() + delay);
                    publish_status(&store.read_db, &bg_tx, &worker_state);
                }
            }
        })
        .expect("failed to spawn Last.fm scrobble worker");
    (tx, join)
}

fn compute_next_wake(
    pending_auth: Option<&PendingAuth>,
    next_flush_at: Option<Instant>,
) -> Option<Duration> {
    let now = Instant::now();
    let target = match (pending_auth.map(|p| p.next_poll), next_flush_at) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }?;
    Some(target.saturating_duration_since(now))
}

fn publish_status(
    db: &LibraryDb,
    bg_tx: &Sender<BgJobMsg>,
    state: &ScrobbleWorkerState,
) {
    let pending_count = match db.pending_scrobble_count() {
        Ok(n) => n,
        Err(e) => {
            warn!("Failed to query pending scrobble count: {e}");
            0
        }
    };
    send_bg(
        bg_tx,
        LastfmJobMsg::Status {
            pending_count,
            last_scrobbled: state.last_scrobbled.clone(),
            last_error: state.last_error.clone(),
            auth_invalid: state.auth_invalid,
        },
    );
}
