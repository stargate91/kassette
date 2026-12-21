use super::BgJobMsg;
use crossbeam_channel::Sender;
use tracing::{debug, error};

pub(super) fn send_bg(tx: &Sender<BgJobMsg>, msg: BgJobMsg) {
    if let Err(e) = tx.send(msg) {
        debug!("Background job message dropped (UI receiver closed): {e}");
    }
}

fn panic_payload_msg(payload: &(dyn std::any::Any + Send)) -> &str {
    if let Some(s) = payload.downcast_ref::<&str>() {
        s
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.as_str()
    } else {
        "unknown panic"
    }
}

pub(super) fn spawn_worker<F>(
    name: &'static str,
    tx: Sender<BgJobMsg>,
    on_fail: impl FnOnce(String) -> BgJobMsg + Send + 'static,
    f: F,
) where
    F: FnOnce(&Sender<BgJobMsg>) + Send + 'static,
{
    let tx_spawn = tx.clone();
    if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(move || {
        let tx_inner = tx.clone();
        if let Err(payload) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            f(&tx_inner);
        })) {
            let detail = panic_payload_msg(&*payload);
            error!("{name} worker panicked: {detail}");
            send_bg(&tx, on_fail(format!("{name} worker panicked: {detail}")));
        }
    }) {
        error!("Failed to spawn {name} worker thread: {e}");
        send_bg(
            &tx_spawn,
            BgJobMsg::Error(format!("Failed to start {name} worker: {e}")),
        );
    }
}

