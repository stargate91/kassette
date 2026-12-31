use crossbeam_channel::{Sender, unbounded};
use rb_services::discord_cover::{DiscordCoverQuery, DiscordCoverResolver};
use rb_services::discord_rpc::{DiscordActivity, DiscordIpcClient, DiscordRpcConfig};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;
use tracing::{debug, warn};

const COVER_DEBOUNCE: Duration = Duration::from_millis(250);

pub(crate) enum DiscordCmd {
    UpdateConfig(DiscordRpcConfig),
    SetTrackActivity {
        activity: Option<DiscordActivity>,
        cover_query: Option<DiscordCoverQuery>,
    },
    ApplyResolvedCover {
        generation: u64,
        url: String,
    },
    Shutdown,
}

#[derive(Clone, PartialEq, Eq)]
struct CoverLookupKey {
    query: DiscordCoverQuery,
    imgbb_key: String,
}

struct CoverLookupJob {
    generation: u64,
    query: DiscordCoverQuery,
    imgbb_api_key: String,
}

pub(crate) fn send_discord_cmd(tx: Option<&Sender<DiscordCmd>>, cmd: DiscordCmd) {
    if let Some(tx) = tx
        && let Err(e) = tx.send(cmd)
    {
        warn!("Discord RPC worker channel closed: {e}");
    }
}

fn record_rpc_res(last_err: &mut Option<String>, res: Result<(), String>, context: &str) {
    match res {
        Ok(()) => {
            if last_err.take().is_some() {
                debug!("Discord RPC recovered ({context})");
            }
        }
        Err(e) => {
            if last_err.as_deref() != Some(e.as_str()) {
                warn!("Discord RPC {context} failed: {e}");
                *last_err = Some(e);
            } else {
                debug!("Discord RPC {context} repeated failure: {e}");
            }
        }
    }
}

fn spawn_cover_resolver_worker(
    cmd_tx: Sender<DiscordCmd>,
    latest_gen: Arc<AtomicU64>,
) -> (Sender<CoverLookupJob>, JoinHandle<()>) {
    let (tx, rx) = unbounded::<CoverLookupJob>();
    let join = std::thread::Builder::new()
        .name("rb-discord-cover".into())
        .spawn(move || {
            let mut resolver = DiscordCoverResolver::new();
            while let Ok(mut job) = rx.recv() {
                // Coalesce rapid track skips so only the final track triggers upload/lookup.
                while let Ok(newer) = rx.recv_timeout(COVER_DEBOUNCE) {
                    job = newer;
                }
                if latest_gen.load(Ordering::SeqCst) != job.generation {
                    continue;
                }
                if let Some(url) = resolver.resolve(&job.query, &job.imgbb_api_key)
                    && latest_gen.load(Ordering::SeqCst) == job.generation
                {
                    let _ = cmd_tx.send(DiscordCmd::ApplyResolvedCover {
                        generation: job.generation,
                        url,
                    });
                }
            }
        })
        .expect("failed to spawn Discord cover resolver");
    (tx, join)
}

pub(crate) fn spawn_discord_worker(
    initial_cfg: DiscordRpcConfig,
) -> (Sender<DiscordCmd>, JoinHandle<()>) {
    let (tx, rx) = unbounded::<DiscordCmd>();
    let cmd_tx_for_cover = tx.clone();
    let join = std::thread::Builder::new()
        .name("rb-discord-rpc".into())
        .spawn(move || {
            let cover_gen = Arc::new(AtomicU64::new(0));
            let (cover_tx, cover_join) =
                spawn_cover_resolver_worker(cmd_tx_for_cover, Arc::clone(&cover_gen));

            let mut cfg = initial_cfg;
            let mut client = DiscordIpcClient::new();
            let mut last_err: Option<String> = None;
            let mut current_cover_key: Option<CoverLookupKey> = None;
            let mut current_resolved_image: Option<String> = None;
            let mut last_activity: Option<DiscordActivity> = None;
            let mut last_cover_query: Option<DiscordCoverQuery> = None;

            while let Ok(cmd) = rx.recv() {
                match cmd {
                    DiscordCmd::UpdateConfig(new_cfg) => {
                        let was_enabled = cfg.enabled;
                        let id_changed = cfg.effective_client_id() != new_cfg.effective_client_id();
                        let cover_mode_changed =
                            cfg.effective_imgbb_api_key() != new_cfg.effective_imgbb_api_key();
                        cfg = new_cfg;
                        if !cfg.enabled {
                            cover_gen.fetch_add(1, Ordering::SeqCst);
                            current_cover_key = None;
                            current_resolved_image = None;
                            last_activity = None;
                            if was_enabled
                                && client.is_connected()
                                && let Ok(cid) = cfg.validated_client_id()
                                && let Err(e) = client.set_activity(cid, None)
                            {
                                debug!("Discord RPC clear on disable failed: {e}");
                            }
                            client.disconnect();
                            last_err = None;
                        } else {
                            if id_changed {
                                client.disconnect();
                                last_err = None;
                            }
                            if cover_mode_changed {
                                current_cover_key = None;
                                current_resolved_image = None;
                                if let Some(ref query) = last_cover_query
                                    && let Some(ref mut act) = last_activity
                                {
                                    act.large_image = None;
                                    let res = cfg
                                        .validated_client_id()
                                        .and_then(|cid| client.set_activity(cid, Some(act)));
                                    record_rpc_res(&mut last_err, res, "set_activity");

                                    let imgbb_key = cfg.effective_imgbb_api_key().to_string();
                                    let generation = cover_gen.fetch_add(1, Ordering::SeqCst) + 1;
                                    current_cover_key = Some(CoverLookupKey {
                                        query: query.clone(),
                                        imgbb_key: imgbb_key.clone(),
                                    });
                                    let _ = cover_tx.send(CoverLookupJob {
                                        generation,
                                        query: query.clone(),
                                        imgbb_api_key: imgbb_key,
                                    });
                                }
                            }
                        }
                    }
                    DiscordCmd::SetTrackActivity {
                        activity,
                        cover_query,
                    } => {
                        if !cfg.enabled {
                            continue;
                        }
                        let Some(mut act) = activity else {
                            cover_gen.fetch_add(1, Ordering::SeqCst);
                            current_cover_key = None;
                            current_resolved_image = None;
                            last_activity = None;
                            last_cover_query = None;
                            let res = cfg
                                .validated_client_id()
                                .and_then(|cid| client.set_activity(cid, None));
                            record_rpc_res(&mut last_err, res, "set_activity");
                            continue;
                        };

                        if act.large_image.is_some() {
                            cover_gen.fetch_add(1, Ordering::SeqCst);
                            current_cover_key = None;
                            current_resolved_image = None;
                            last_cover_query = None;
                        } else if let Some(query) = cover_query {
                            let imgbb_key = cfg.effective_imgbb_api_key().to_string();
                            let key = CoverLookupKey {
                                query: query.clone(),
                                imgbb_key: imgbb_key.clone(),
                            };
                            last_cover_query = Some(query.clone());
                            if current_cover_key.as_ref() == Some(&key) {
                                if let Some(ref url) = current_resolved_image {
                                    act.large_image = Some(url.clone());
                                }
                            } else {
                                let generation = cover_gen.fetch_add(1, Ordering::SeqCst) + 1;
                                current_cover_key = Some(key);
                                current_resolved_image = None;
                                let _ = cover_tx.send(CoverLookupJob {
                                    generation,
                                    query,
                                    imgbb_api_key: imgbb_key,
                                });
                            }
                        } else {
                            cover_gen.fetch_add(1, Ordering::SeqCst);
                            current_cover_key = None;
                            current_resolved_image = None;
                            last_cover_query = None;
                        }

                        last_activity = Some(act.clone());
                        let res = cfg
                            .validated_client_id()
                            .and_then(|cid| client.set_activity(cid, Some(&act)));
                        record_rpc_res(&mut last_err, res, "set_activity");
                    }
                    DiscordCmd::ApplyResolvedCover { generation, url } => {
                        if !cfg.enabled || cover_gen.load(Ordering::SeqCst) != generation {
                            continue;
                        }
                        current_resolved_image = Some(url.clone());
                        if let Some(ref mut act) = last_activity
                            && act.large_image.as_deref() != Some(url.as_str())
                        {
                            act.large_image = Some(url);
                            let res = cfg
                                .validated_client_id()
                                .and_then(|cid| client.set_activity(cid, Some(act)));
                            record_rpc_res(&mut last_err, res, "set_activity");
                        }
                    }
                    DiscordCmd::Shutdown => {
                        cover_gen.fetch_add(1, Ordering::SeqCst);
                        if cfg.enabled
                            && client.is_connected()
                            && let Ok(cid) = cfg.validated_client_id()
                            && let Err(e) = client.set_activity(cid, None)
                        {
                            debug!("Discord RPC clear on shutdown failed: {e}");
                        }
                        break;
                    }
                }
            }
            drop(cover_tx);
            let _ = cover_join.join();
        })
        .expect("failed to spawn Discord RPC worker");
    (tx, join)
}

