use crossbeam_channel::{Sender, unbounded};
use rb_services::discord_rpc::{DiscordActivity, DiscordIpcClient, DiscordRpcConfig};
use std::thread::JoinHandle;
use tracing::{debug, warn};

pub(crate) enum DiscordCmd {
    UpdateConfig(DiscordRpcConfig),
    SetActivity(Option<DiscordActivity>),
    Shutdown,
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

pub(crate) fn spawn_discord_worker(
    initial_cfg: DiscordRpcConfig,
) -> (Sender<DiscordCmd>, JoinHandle<()>) {
    let (tx, rx) = unbounded::<DiscordCmd>();
    let join = std::thread::Builder::new()
        .name("rb-discord-rpc".into())
        .spawn(move || {
            let mut cfg = initial_cfg;
            let mut client = DiscordIpcClient::new();
            let mut last_err: Option<String> = None;

            while let Ok(cmd) = rx.recv() {
                match cmd {
                    DiscordCmd::UpdateConfig(new_cfg) => {
                        let was_enabled = cfg.enabled;
                        let id_changed = cfg.effective_client_id() != new_cfg.effective_client_id();
                        cfg = new_cfg;
                        if !cfg.enabled {
                            if was_enabled
                                && client.is_connected()
                                && let Ok(cid) = cfg.validated_client_id()
                                && let Err(e) = client.set_activity(cid, None)
                            {
                                debug!("Discord RPC clear on disable failed: {e}");
                            }
                            client.disconnect();
                            last_err = None;
                        } else if id_changed {
                            client.disconnect();
                            last_err = None;
                        }
                    }
                    DiscordCmd::SetActivity(act) => {
                        if cfg.enabled {
                            let res = cfg
                                .validated_client_id()
                                .and_then(|cid| client.set_activity(cid, act.as_ref()));
                            record_rpc_res(&mut last_err, res, "set_activity");
                        }
                    }
                    DiscordCmd::Shutdown => {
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
        })
        .expect("failed to spawn Discord RPC worker");
    (tx, join)
}

