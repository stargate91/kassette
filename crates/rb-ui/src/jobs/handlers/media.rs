use crate::SondeApp;
use crate::jobs::messages::MediaJobMsg;
use eframe::egui;
use rb_core::TrackId;
use tracing::warn;

pub(super) fn handle(app: &mut SondeApp, ctx: &egui::Context, msg: MediaJobMsg) {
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
            crate::panes::lyrics::maybe_auto_fetch_lyrics(app, track_id);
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
        MediaJobMsg::ToolsInstallDone(outcome) => {
            app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
            app.modals.prefs.tools_installing = false;
            app.modals.prefs.cached_tools_status = None;
            app.modals.open_location.cached_ytdlp_ready = None;
            if !outcome.installed.is_empty() && !app.mpv.is_available() {
                app.mpv = crate::mpv::MpvPlayer::try_new(
                    ctx.clone(),
                    app.gl_get_proc_address.clone(),
                    &app.ytdlp.ytdlp_path,
                );
                if app.mpv.is_available() {
                    app.log("libmpv video engine initialized.");
                }
            }
            match (outcome.installed.is_empty(), outcome.errors.is_empty()) {
                (true, true) => {
                    app.modals.prefs.tools_install_status =
                        Some("External tools are up to date.".to_string());
                }
                (false, true) => {
                    let msg = format!("Installed: {}", outcome.installed.join(", "));
                    app.modals.prefs.tools_install_status = Some(msg.clone());
                    app.log(msg);
                }
                (false, false) => {
                    let msg = format!(
                        "Installed: {} (failed: {})",
                        outcome.installed.join(", "),
                        outcome.errors.join("; ")
                    );
                    warn!("External tool installation partial failure: {msg}");
                    app.modals.prefs.tools_install_status = Some(msg.clone());
                    app.log(msg);
                }
                (true, false) => {
                    let err_str = outcome.errors.join("; ");
                    warn!("External tool installation failed: {err_str}");
                    app.modals.prefs.tools_install_status = Some(format!("Error: {err_str}"));
                    app.log(format!("External tool install failed: {err_str}"));
                }
            }
        }
    }
}

fn handle_lyrics_fetched(
    app: &mut SondeApp,
    track_id: TrackId,
    result: Result<Option<String>, String>,
) {
    app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
    match app.lyrics.on_fetched(track_id, result) {
        Ok(true) => app.log("Fetched lyrics from LRCLIB."),
        Ok(false) => {}
        Err(e) => {
            warn!("LRCLIB lookup failed: {e}");
        }
    }
}
