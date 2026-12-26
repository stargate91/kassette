use super::runtime::send_bg;
use super::{BgJobMsg, MediaJobMsg};
use crossbeam_channel::Sender;
use std::path::PathBuf;

pub(crate) fn spawn_install_external_tools(
    tools_dir: PathBuf,
    need_ffmpeg: bool,
    need_ytdlp: bool,
    need_mpv: bool,
    tx: Sender<BgJobMsg>,
) {
    super::runtime::spawn_worker(
        "rb-tools-install",
        tx,
        |err| MediaJobMsg::ToolsInstallDone(Err(err)).into(),
        move |tx| {
            let res = rb_services::tools_install::install_external_tools(
                &tools_dir,
                need_ffmpeg,
                need_ytdlp,
                need_mpv,
                |msg| {
                    send_bg(tx, MediaJobMsg::ToolsInstallProgress(msg.to_string()));
                },
            );
            send_bg(tx, MediaJobMsg::ToolsInstallDone(res));
        },
    );
}

