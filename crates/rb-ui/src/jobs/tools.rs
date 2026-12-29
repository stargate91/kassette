use super::runtime::send_bg;
use super::{BgJobMsg, MediaJobMsg, TaskProgressTracker};
use crossbeam_channel::Sender;
use rb_services::tools_install::{ToolsInstallOutcome, install_external_tools_resilient};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_install_external_tools(
    tools_dir: PathBuf,
    need_ffmpeg: bool,
    need_ytdlp: bool,
    need_mpv: bool,
    cancel: Arc<AtomicBool>,
    progress: Arc<TaskProgressTracker>,
    tx: Sender<BgJobMsg>,
) {
    super::runtime::spawn_worker(
        "rb-tools-install",
        tx,
        |err| {
            MediaJobMsg::ToolsInstallDone(ToolsInstallOutcome {
                installed: Vec::new(),
                errors: vec![err],
            })
            .into()
        },
        move |tx| {
            let pg = progress.start(4, "Media Tools", "Preparing...");
            let outcome = install_external_tools_resilient(
                &tools_dir,
                need_ffmpeg,
                need_ytdlp,
                need_mpv,
                Some(&cancel),
                |frac, msg| {
                    let badge = frac.map(|f| format!("{:.0}%", f * 100.0));
                    pg.update(msg, frac, badge);
                    send_bg(tx, MediaJobMsg::ToolsInstallProgress(msg.to_string()));
                },
            );
            send_bg(tx, MediaJobMsg::ToolsInstallDone(outcome));
        },
    );
}

