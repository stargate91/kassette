use crate::KassetteApp;
use crate::jobs::messages::MediaJobMsg;
use eframe::egui;
use rb_core::TrackId;
use tracing::warn;

pub(super) fn handle(app: &mut KassetteApp, ctx: &egui::Context, msg: MediaJobMsg) {
    match msg {
        MediaJobMsg::LyricsFetched { track_id, result } => {
            handle_lyrics_fetched(app, track_id, result);
        }
        MediaJobMsg::LocalLyricsLoaded {
            track_id,
            lines,
            is_synced,
        } => {
            app.lyrics.on_local_loaded(track_id, lines, is_synced);
        }
        MediaJobMsg::RadioSearchDone(res) => {
            app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
            match app.radio.on_search_done(res) {
                Ok(count) => app.log(format!("Radio Browser returned {count} station(s).")),
                Err(e) => {
                    warn!("Radio Browser search failed: {e}");
                    app.log(format!("Radio Browser search failed: {e}"));
                }
            }
        }
        MediaJobMsg::ToolsInstallProgress(status) => {
            app.modals.prefs.tools_install_status = Some(status);
        }
        MediaJobMsg::ToolsInstallDone(res) => {
            app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
            app.modals.prefs.tools_installing = false;
            app.modals.prefs.cached_tools_status = None;
            match res {
                Ok(installed) => {
                    let summary = if installed.is_empty() {
                        "External tools are up to date.".to_string()
                    } else {
                        format!("Installed: {}", installed.join(", "))
                    };
                    app.modals.prefs.tools_install_status = Some(summary.clone());
                    app.log(summary);
                    if !app.mpv.is_available() {
                        app.mpv = crate::mpv::MpvPlayer::try_new(
                            ctx.clone(),
                            app.gl_get_proc_address.clone(),
                            &app.ytdlp.ytdlp_path,
                        );
                        if app.mpv.is_available() {
                            app.log("libmpv video engine initialized.");
                        }
                    }
                }
                Err(e) => {
                    warn!("External tool installation failed: {e}");
                    app.modals.prefs.tools_install_status = Some(format!("Error: {e}"));
                    app.log(format!("External tool install failed: {e}"));
                }
            }
        }
    }
}

fn handle_lyrics_fetched(
    app: &mut KassetteApp,
    track_id: TrackId,
    result: Result<Option<String>, String>,
) {
    app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
    match app.lyrics.on_fetched(track_id, result) {
        Ok(true) => app.log("Fetched lyrics from LRCLIB."),
        Ok(false) => app.log("No matching lyrics found on LRCLIB."),
        Err(e) => {
            warn!("LRCLIB lookup failed: {e}");
            app.log(format!("Lyrics fetch failed: {e}"));
        }
    }
}
