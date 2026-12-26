use super::runtime::send_bg;
use super::{BgJobMsg, DbWriter};
use crossbeam_channel::{RecvTimeoutError, Sender, unbounded};
use rb_library::{LibraryDb, PendingScrobble};
use rb_services::discord_rpc::{DiscordActivity, DiscordIpcClient, DiscordRpcConfig};
use rb_services::lastfm::ScrobblePayload;
use rb_services::listenbrainz::{
    ListenBrainzConfig, ListenBrainzError, submit_listens_batch, submit_playing_now,
    validate_token,
};
use rb_services::scrobble::{ScrobbleTransition, backoff_secs, now_unix_secs};
use std::path::PathBuf;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tracing::{error, info, warn};

#[derive(Default, Clone)]
pub(crate) struct LbUiStatus {
    pub(crate) pending_count: usize,
    pub(crate) validated_user: Option<String>,
    pub(crate) last_scrobbled: Option<String>,
    pub(crate) last_error: Option<String>,
    pub(crate) auth_invalid: bool,
    pub(crate) validating: bool,
}

pub(crate) enum PresenceJobMsg {
    LbStatus {
        pending_count: usize,
        last_scrobbled: Option<String>,
        last_error: Option<String>,
        auth_invalid: bool,
    },
    LbTokenCheck(Result<String, String>),
}

pub(crate) enum LbCmd {
    UpdateConfig(ListenBrainzConfig),
    NowPlaying(ScrobblePayload),
    EnqueueAndFlush(PendingScrobble),
    FlushNow,
    ValidateToken(ListenBrainzConfig),
    Shutdown,
}

pub(crate) enum DiscordCmd {
    UpdateConfig(DiscordRpcConfig),
    SetActivity(Option<DiscordActivity>),
    Shutdown,
}

pub(crate) fn send_lb_cmd(tx: Option<&Sender<LbCmd>>, cmd: LbCmd) {
    if let Some(tx) = tx
        && let Err(e) = tx.send(cmd)
    {
        warn!("ListenBrainz worker channel closed: {e}");
    }
}

pub(crate) fn send_lb_transition(tx: Option<&Sender<LbCmd>>, tr: ScrobbleTransition) {
    if let Some(item) = tr.finalized {
        send_lb_cmd(tx, LbCmd::EnqueueAndFlush(item));
    }
    if let Some(np) = tr.now_playing {
        send_lb_cmd(tx, LbCmd::NowPlaying(np));
    }
}

pub(crate) fn send_discord_cmd(tx: Option<&Sender<DiscordCmd>>, cmd: DiscordCmd) {
    if let Some(tx) = tx
        && let Err(e) = tx.send(cmd)
    {
        warn!("Discord RPC worker channel closed: {e}");
    }
}

pub(crate) fn spawn_listenbrainz_worker(
    db_path: PathBuf,
    db_writer: DbWriter,
    initial_cfg: ListenBrainzConfig,
    bg_tx: Sender<BgJobMsg>,
) -> (Sender<LbCmd>, JoinHandle<()>) {
    let (tx, rx) = unbounded::<LbCmd>();
    let join = std::thread::Builder::new()
        .name("rb-listenbrainz".into())
        .spawn(move || {
            let read_db = match LibraryDb::open(&db_path) {
                Ok(db) => db,
                Err(e) => {
                    error!("ListenBrainz worker failed opening DB: {e}");
                    return;
                }
            };
            let mut cfg = initial_cfg;
            let mut auth_invalid = false;
            let mut last_scrobbled: Option<String> = None;
            let mut last_error: Option<String> = None;
            let mut next_flush_at = if cfg.enabled && cfg.has_token() {
                Some(Instant::now() + Duration::from_secs(3))
            } else {
                None
            };

            let init_count = read_db.pending_lb_scrobble_count().unwrap_or(0);
            if init_count > 0 {
                send_bg(
                    &bg_tx,
                    PresenceJobMsg::LbStatus {
                        pending_count: init_count,
                        last_scrobbled: None,
                        last_error: None,
                        auth_invalid: false,
                    },
                );
            }

            loop {
                let cmd = match next_flush_at {
                    Some(due) => {
                        let wait = due.saturating_duration_since(Instant::now());
                        match rx.recv_timeout(wait) {
                            Ok(c) => Some(c),
                            Err(RecvTimeoutError::Timeout) => None,
                            Err(RecvTimeoutError::Disconnected) => break,
                        }
                    }
                    None => match rx.recv() {
                        Ok(c) => Some(c),
                        Err(_) => break,
                    },
                };

                if let Some(c) = cmd {
                    match c {
                        LbCmd::UpdateConfig(new_cfg) => {
                            let tok_changed = new_cfg.user_token != cfg.user_token;
                            cfg = new_cfg;
                            if tok_changed {
                                auth_invalid = false;
                                last_error = None;
                            }
                            next_flush_at = if cfg.enabled && cfg.has_token() && !auth_invalid {
                                Some(Instant::now())
                            } else {
                                None
                            };
                        }
                        LbCmd::NowPlaying(payload) => {
                            if cfg.enabled && cfg.send_now_playing && cfg.has_token() && !auth_invalid
                            {
                                match submit_playing_now(&cfg, &payload) {
                                    Ok(()) => {}
                                    Err(ListenBrainzError::AuthInvalid(msg)) => {
                                        auth_invalid = true;
                                        last_error = Some(msg);
                                        next_flush_at = None;
                                        publish_lb_status(
                                            &read_db,
                                            &bg_tx,
                                            last_scrobbled.clone(),
                                            last_error.clone(),
                                            auth_invalid,
                                        );
                                    }
                                    Err(e) => warn!("ListenBrainz playing_now failed: {e}"),
                                }
                            }
                        }
                        LbCmd::EnqueueAndFlush(item) => {
                            let item_clone = item.clone();
                            if let Err(e) =
                                db_writer.exec_sync(move |db| db.enqueue_lb_scrobble(&item_clone))
                            {
                                error!("Failed enqueuing ListenBrainz scrobble: {e}");
                                last_error = Some(format!("DB error: {e}"));
                            } else if cfg.enabled && cfg.has_token() && !auth_invalid {
                                next_flush_at = Some(Instant::now());
                            }
                            publish_lb_status(
                                &read_db,
                                &bg_tx,
                                last_scrobbled.clone(),
                                last_error.clone(),
                                auth_invalid,
                            );
                        }
                        LbCmd::FlushNow => {
                            if cfg.has_token() {
                                auth_invalid = false;
                                next_flush_at = Some(Instant::now());
                            }
                        }
                        LbCmd::ValidateToken(test_cfg) => {
                            let res = validate_token(&test_cfg).map_err(|e| e.to_string());
                            if res.is_ok() {
                                auth_invalid = false;
                                last_error = None;
                            }
                            send_bg(&bg_tx, PresenceJobMsg::LbTokenCheck(res));
                        }
                        LbCmd::Shutdown => break,
                    }
                }

                if let Some(due) = next_flush_at
                    && Instant::now() >= due
                {
                    next_flush_at = flush_lb_batch(
                        &read_db,
                        &db_writer,
                        &cfg,
                        &mut auth_invalid,
                        &mut last_scrobbled,
                        &mut last_error,
                    )
                    .map(|d| Instant::now() + d);
                    publish_lb_status(
                        &read_db,
                        &bg_tx,
                        last_scrobbled.clone(),
                        last_error.clone(),
                        auth_invalid,
                    );
                }
            }
        })
        .expect("failed to spawn ListenBrainz worker");
    (tx, join)
}

fn flush_lb_batch(
    read_db: &LibraryDb,
    writer: &DbWriter,
    cfg: &ListenBrainzConfig,
    auth_invalid: &mut bool,
    last_scrobbled: &mut Option<String>,
    last_error: &mut Option<String>,
) -> Option<Duration> {
    if !cfg.enabled || !cfg.has_token() || *auth_invalid {
        return None;
    }
    let batch = match read_db.load_pending_lb_scrobbles(50) {
        Ok(b) => b,
        Err(e) => {
            *last_error = Some(format!("DB read error: {e}"));
            return Some(Duration::from_secs(30));
        }
    };
    if batch.is_empty() {
        return None;
    }
    let now = now_unix_secs();
    let max_attempts = batch.iter().map(|i| i.attempts).max().unwrap_or(0);
    let ids: Vec<i64> = batch.iter().map(|i| i.id).collect();
    match submit_listens_batch(cfg, &batch) {
        Ok(()) => {
            let last_item = batch.last().map(|i| format!("{} - {}", i.artist, i.track));
            if let Err(e) = writer.exec_sync(move |db| db.delete_lb_scrobbles(&ids)) {
                *last_error = Some(format!("DB delete error: {e}"));
            } else {
                *last_error = None;
                if let Some(s) = last_item {
                    info!("ListenBrainz submitted {} listen(s); latest: {s}", batch.len());
                    *last_scrobbled = Some(s);
                }
            }
            let remaining = read_db.pending_lb_scrobble_count().unwrap_or(0);
            (remaining > 0).then(|| Duration::from_secs(1))
        }
        Err(ListenBrainzError::AuthInvalid(msg)) => {
            *auth_invalid = true;
            *last_error = Some(msg.clone());
            let _ = writer.exec_sync(move |db| db.mark_lb_scrobbles_failed(&ids, &msg, now));
            None
        }
        Err(e) => {
            let msg = e.to_string();
            *last_error = Some(msg.clone());
            let _ = writer.exec_sync(move |db| db.mark_lb_scrobbles_failed(&ids, &msg, now));
            Some(Duration::from_secs(backoff_secs(max_attempts.saturating_add(1))))
        }
    }
}

fn publish_lb_status(
    db: &LibraryDb,
    bg_tx: &Sender<BgJobMsg>,
    last_scrobbled: Option<String>,
    last_error: Option<String>,
    auth_invalid: bool,
) {
    let pending_count = db.pending_lb_scrobble_count().unwrap_or(0);
    send_bg(
        bg_tx,
        PresenceJobMsg::LbStatus {
            pending_count,
            last_scrobbled,
            last_error,
            auth_invalid,
        },
    );
}

pub(crate) fn spawn_discord_worker(
    initial_cfg: DiscordRpcConfig,
) -> (Sender<DiscordCmd>, JoinHandle<()>) {
    let (tx, rx) = unbounded::<DiscordCmd>();
    let join = std::thread::Builder::new()
        .name("rb-discord-rpc".into())
        .spawn(move || {
            let mut cfg = initial_cfg;
            let mut client = DiscordIpcClient::new();

            while let Ok(cmd) = rx.recv() {
                match cmd {
                    DiscordCmd::UpdateConfig(new_cfg) => {
                        let was_enabled = cfg.enabled;
                        let id_changed = cfg.effective_client_id() != new_cfg.effective_client_id();
                        cfg = new_cfg;
                        if !cfg.enabled {
                            if was_enabled && client.is_connected() {
                                let _ = client.set_activity(cfg.effective_client_id(), None);
                            }
                            client.disconnect();
                        } else if id_changed {
                            client.disconnect();
                        }
                    }
                    DiscordCmd::SetActivity(act) => {
                        if cfg.enabled {
                            let _ = client.set_activity(cfg.effective_client_id(), act.as_ref());
                        }
                    }
                    DiscordCmd::Shutdown => {
                        if cfg.enabled && client.is_connected() {
                            let _ = client.set_activity(cfg.effective_client_id(), None);
                        }
                        break;
                    }
                }
            }
        })
        .expect("failed to spawn Discord RPC worker");
    (tx, join)
}

