use super::BgJobMsg;
use super::runtime::send_bg;
use crossbeam_channel::{RecvTimeoutError, Sender, unbounded};
use rb_core::TrackId;
use rb_library::{LibraryDb, PendingScrobble};
use rb_services::lastfm::{
    AuthSessionPoll, LastfmConfig, LastfmError, ScrobblePayload, auth_get_session, auth_get_token,
    scrobble_batch, set_track_love, update_now_playing,
};
use std::path::PathBuf;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tracing::{error, info, warn};

const FOURTEEN_DAYS_SECS: i64 = 14 * 24 * 60 * 60;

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

struct PendingAuth {
    api_key: String,
    api_secret: String,
    token: String,
    next_poll: Instant,
    expires_at: Instant,
}

fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn backoff_secs(attempts: u32) -> u64 {
    match attempts {
        0 => 0,
        1 => 15,
        2 => 30,
        3 => 60,
        4 => 180,
        5 => 300,
        _ => 900,
    }
}

pub(crate) fn spawn_scrobble_worker(
    db_path: PathBuf,
    initial_cfg: LastfmConfig,
    bg_tx: Sender<BgJobMsg>,
) -> (Sender<ScrobbleCmd>, JoinHandle<()>) {
    let (tx, rx) = unbounded::<ScrobbleCmd>();
    let join = std::thread::Builder::new()
        .name("rb-lastfm".into())
        .spawn(move || {
            let mut db = match LibraryDb::open(&db_path) {
                Ok(db) => db,
                Err(e) => {
                    error!("Last.fm worker failed to open DB: {e}");
                    send_bg(
                        &bg_tx,
                        BgJobMsg::LastfmStatus {
                            pending_count: 0,
                            last_scrobbled: None,
                            last_error: Some(format!("Scrobble DB error: {e}")),
                            auth_invalid: false,
                        },
                    );
                    return;
                }
            };

            let mut cfg = initial_cfg;
            let mut pending_auth: Option<PendingAuth> = None;
            let mut auth_invalid = false;
            let mut last_scrobbled: Option<String> = None;
            let mut last_error: Option<String> = None;
            let mut next_flush_at = if cfg.enabled && cfg.is_connected() {
                Some(Instant::now() + Duration::from_secs(2))
            } else {
                None
            };

            let init_count = db.pending_scrobble_count().unwrap_or(0);
            if init_count > 0 {
                send_bg(
                    &bg_tx,
                    BgJobMsg::LastfmStatus {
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
                                auth_invalid = false;
                                last_error = None;
                            }
                            if cfg.enabled && cfg.is_connected() && !auth_invalid {
                                next_flush_at = Some(Instant::now());
                            } else {
                                next_flush_at = None;
                            }
                        }
                        ScrobbleCmd::NowPlaying(payload) => {
                            if cfg.enabled
                                && cfg.send_now_playing
                                && !auth_invalid
                                && let Some(creds) = cfg.resolve_session()
                            {
                                match update_now_playing(&creds, &payload) {
                                    Ok(()) => {}
                                    Err(LastfmError::AuthInvalid(msg)) => {
                                        warn!("Last.fm session rejected on Now Playing: {msg}");
                                        auth_invalid = true;
                                        last_error = Some(msg.clone());
                                        next_flush_at = None;
                                        publish_status(
                                            &db,
                                            &bg_tx,
                                            &last_scrobbled,
                                            &last_error,
                                            auth_invalid,
                                        );
                                    }
                                    Err(e) => {
                                        warn!("Last.fm Now Playing failed: {e}");
                                    }
                                }
                            }
                        }
                        ScrobbleCmd::EnqueueAndFlush(item) => {
                            match db.enqueue_scrobble(&item) {
                                Ok(_) => {
                                    if cfg.enabled && cfg.is_connected() && !auth_invalid {
                                        next_flush_at = Some(Instant::now());
                                    } else {
                                        publish_status(
                                            &db,
                                            &bg_tx,
                                            &last_scrobbled,
                                            &last_error,
                                            auth_invalid,
                                        );
                                    }
                                }
                                Err(e) => {
                                    error!("Failed to enqueue pending scrobble: {e}");
                                    last_error = Some(format!("Scrobble queue DB error: {e}"));
                                    publish_status(
                                        &db,
                                        &bg_tx,
                                        &last_scrobbled,
                                        &last_error,
                                        auth_invalid,
                                    );
                                }
                            }
                        }
                        ScrobbleCmd::FlushNow => {
                            if cfg.is_connected() {
                                auth_invalid = false;
                                last_error = None;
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
                                            BgJobMsg::LastfmLoveDone {
                                                track_id,
                                                loved,
                                                label: format!("{artist} — {track}"),
                                            },
                                        );
                                    }
                                    Err(LastfmError::AuthInvalid(msg)) => {
                                        auth_invalid = true;
                                        last_error = Some(msg);
                                        publish_status(
                                            &db,
                                            &bg_tx,
                                            &last_scrobbled,
                                            &last_error,
                                            auth_invalid,
                                        );
                                    }
                                    Err(e) => {
                                        warn!("Last.fm love failed: {e}");
                                        last_error = Some(e.to_string());
                                        publish_status(
                                            &db,
                                            &bg_tx,
                                            &last_scrobbled,
                                            &last_error,
                                            auth_invalid,
                                        );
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
                                send_bg(&bg_tx, BgJobMsg::LastfmAuthStarted { auth_url });
                            }
                            Err(e) => {
                                send_bg(&bg_tx, BgJobMsg::LastfmAuthFailed(e));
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

                // Poll pending desktop auth token if due.
                if let Some(pa) = pending_auth.as_mut()
                    && Instant::now() >= pa.next_poll
                {
                    if Instant::now() >= pa.expires_at {
                        pending_auth = None;
                        send_bg(
                            &bg_tx,
                            BgJobMsg::LastfmAuthFailed(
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
                                auth_invalid = false;
                                last_error = None;
                                send_bg(
                                    &bg_tx,
                                    BgJobMsg::LastfmAuthCompleted {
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
                                send_bg(&bg_tx, BgJobMsg::LastfmAuthFailed(e.to_string()));
                            }
                        }
                    }
                }

                // Flush pending scrobbles if enabled, connected, and scheduled.
                if let Some(due) = next_flush_at
                    && Instant::now() >= due
                {
                    next_flush_at = flush_pending_scrobbles(
                        &mut db,
                        &cfg,
                        &bg_tx,
                        &mut last_scrobbled,
                        &mut last_error,
                        &mut auth_invalid,
                    );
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

fn flush_pending_scrobbles(
    db: &mut LibraryDb,
    cfg: &LastfmConfig,
    bg_tx: &Sender<BgJobMsg>,
    last_scrobbled: &mut Option<String>,
    last_error: &mut Option<String>,
    auth_invalid: &mut bool,
) -> Option<Instant> {
    if !cfg.enabled || *auth_invalid {
        return None;
    }
    let creds = cfg.resolve_session()?;

    let now_unix = now_unix_secs();
    let rows = match db.load_pending_scrobbles(50) {
        Ok(r) => r,
        Err(e) => {
            warn!("Failed to read pending scrobbles: {e}");
            *last_error = Some(e.to_string());
            publish_status(db, bg_tx, last_scrobbled, last_error, *auth_invalid);
            return Some(Instant::now() + Duration::from_secs(30));
        }
    };
    if rows.is_empty() {
        publish_status(db, bg_tx, last_scrobbled, last_error, *auth_invalid);
        return None;
    }

    // Prune items older than Last.fm's 14-day scrobble acceptance window.
    let mut expired_ids = Vec::new();
    let mut active_rows = Vec::new();
    for item in rows {
        if now_unix.saturating_sub(item.timestamp_unix) > FOURTEEN_DAYS_SECS {
            expired_ids.push(item.id);
        } else {
            active_rows.push(item);
        }
    }
    if !expired_ids.is_empty()
        && let Err(e) = db.delete_scrobbles(&expired_ids)
    {
        warn!("Failed to delete expired scrobbles: {e}");
    }
    if active_rows.is_empty() {
        publish_status(db, bg_tx, last_scrobbled, last_error, *auth_invalid);
        return None;
    }

    let ids: Vec<i64> = active_rows.iter().map(|r| r.id).collect();
    let max_attempts = active_rows.iter().map(|r| r.attempts).max().unwrap_or(0);

    match scrobble_batch(&creds, &active_rows) {
        Ok(report) => {
            if let Some(last_lbl) = report.accepted_labels.last() {
                *last_scrobbled = Some(last_lbl.clone());
            }
            *last_error = None;
            if let Err(e) = db.delete_scrobbles(&report.accepted_ids) {
                warn!("Failed to remove sent scrobbles from DB: {e}");
            }
            let remaining = db.pending_scrobble_count().unwrap_or(0);
            publish_status(db, bg_tx, last_scrobbled, last_error, *auth_invalid);
            if remaining > 0 {
                Some(Instant::now() + Duration::from_secs(1))
            } else {
                None
            }
        }
        Err(LastfmError::AuthInvalid(msg)) => {
            warn!("Last.fm auth invalid during scrobble batch: {msg}");
            *auth_invalid = true;
            *last_error = Some(msg);
            publish_status(db, bg_tx, last_scrobbled, last_error, *auth_invalid);
            None
        }
        Err(LastfmError::Rejected(msg)) => {
            warn!("Last.fm permanently rejected batch ({}): {msg}", ids.len());
            *last_error = Some(msg);
            if let Err(e) = db.delete_scrobbles(&ids) {
                warn!("Failed to delete rejected scrobbles: {e}");
            }
            publish_status(db, bg_tx, last_scrobbled, last_error, *auth_invalid);
            None
        }
        Err(LastfmError::Transient(msg)) => {
            warn!("Last.fm temporary scrobble failure: {msg}");
            *last_error = Some(msg.clone());
            if let Err(e) = db.mark_scrobbles_failed(&ids, &msg, now_unix) {
                warn!("Failed to update scrobble retry count: {e}");
            }
            publish_status(db, bg_tx, last_scrobbled, last_error, *auth_invalid);
            Some(Instant::now() + Duration::from_secs(backoff_secs(max_attempts + 1)))
        }
    }
}

fn publish_status(
    db: &LibraryDb,
    bg_tx: &Sender<BgJobMsg>,
    last_scrobbled: &Option<String>,
    last_error: &Option<String>,
    auth_invalid: bool,
) {
    let pending_count = db.pending_scrobble_count().unwrap_or(0);
    send_bg(
        bg_tx,
        BgJobMsg::LastfmStatus {
            pending_count,
            last_scrobbled: last_scrobbled.clone(),
            last_error: last_error.clone(),
            auth_invalid,
        },
    );
}
