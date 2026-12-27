use crossbeam_channel::{Sender, unbounded};
use rb_services::discord_rpc::{DiscordActivity, DiscordIpcClient, DiscordRpcConfig};
use std::thread::JoinHandle;
use tracing::warn;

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

