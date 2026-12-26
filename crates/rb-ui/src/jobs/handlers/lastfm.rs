use crate::KassetteApp;
use crate::jobs::ScrobbleCmd;
use crate::jobs::messages::LastfmJobMsg;
use eframe::egui;
use tracing::warn;

pub(super) fn handle(app: &mut KassetteApp, ctx: &egui::Context, msg: LastfmJobMsg) {
    match msg {
        LastfmJobMsg::AuthStarted { auth_url } => {
            app.lastfm_status.on_auth_started(auth_url.clone());
            ctx.open_url(egui::OpenUrl::new_tab(auth_url));
        }
        LastfmJobMsg::AuthCompleted {
            username,
            session_key,
        } => {
            app.lastfm.username = Some(username.clone());
            app.lastfm.session_key = Some(session_key);
            app.lastfm_status.on_auth_completed();
            if let Some(ref tx) = app.scrobble_tx
                && let Err(e) = tx.send(ScrobbleCmd::UpdateConfig(app.lastfm.clone()))
            {
                warn!("Failed to forward updated Last.fm config to scrobble worker: {e}");
            }
            app.log(format!("Connected Last.fm as '{username}'."));
        }
        LastfmJobMsg::AuthFailed(err) => {
            app.lastfm_status.on_auth_failed(err.clone());
            warn!("Last.fm auth failed: {err}");
            app.log(format!("Last.fm auth failed: {err}"));
        }
        LastfmJobMsg::LoveDone {
            track_id,
            loved,
            label,
        } => {
            let entry = app.lastfm_status.on_love_done(track_id, loved, &label);
            app.log(format!("Last.fm {entry}"));
        }
        LastfmJobMsg::Status {
            pending_count,
            last_scrobbled,
            last_error,
            auth_invalid,
        } => {
            app.lastfm_status.on_status_update(
                pending_count,
                last_scrobbled,
                last_error,
                auth_invalid,
            );
        }
    }
}

