mod artwork;
mod audio_tools;
mod lastfm;
mod library;
mod media;
mod tagging;
mod ytdlp;

use super::messages::{BgJobMsg, PresenceJobMsg, UiCacheJobMsg};
use crate::KassetteApp;
use crate::actions::apply_file_dialog_paths;
use eframe::egui;
use tracing::{error, warn};

impl KassetteApp {
    pub(crate) fn poll_bg_jobs(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.bg_rx.try_recv() {
            match msg {
                BgJobMsg::Library(m) => library::handle(self, m),
                BgJobMsg::Artwork(m) => artwork::handle(self, ctx, m),
                BgJobMsg::Tagging(m) => tagging::handle(self, m),
                BgJobMsg::AudioTools(m) => audio_tools::handle(self, m),
                BgJobMsg::UiCache(m) => handle_ui_cache(self, m),
                BgJobMsg::Lastfm(m) => lastfm::handle(self, ctx, m),
                BgJobMsg::Presence(m) => handle_presence(self, m),
                BgJobMsg::Media(m) => media::handle(self, ctx, m),
                BgJobMsg::Ytdlp(m) => ytdlp::handle(self, ctx, m),
                BgJobMsg::FileDialogPaths { target, paths } => {
                    apply_file_dialog_paths(self, ctx, target, paths);
                }
                BgJobMsg::Info(msg) => self.log(msg),
                BgJobMsg::Warning(msg) => {
                    warn!("{msg}");
                    self.log(format!("Warning: {msg}"));
                }
                BgJobMsg::TrackedJobError(e) => {
                    self.active_bg_jobs = self.active_bg_jobs.saturating_sub(1);
                    self.converter_progress = None;
                    error!("Background job error: {e}");
                    self.log(format!("Background job error: {e}"));
                }
                BgJobMsg::Error(e) => {
                    error!("Background task error: {e}");
                    self.log(format!("Background task error: {e}"));
                }
            }
        }
    }
}

fn handle_presence(app: &mut KassetteApp, msg: PresenceJobMsg) {
    match msg {
        PresenceJobMsg::LbStatus {
            pending_count,
            last_scrobbled,
            last_error,
            auth_invalid,
        } => {
            app.services.lb_status.pending_count = pending_count;
            app.services.lb_status.auth_invalid = auth_invalid;
            if let Some(item) = last_scrobbled {
                app.services.lb_status.last_scrobbled = Some(item);
            }
            app.services.lb_status.last_error = last_error;
        }
        PresenceJobMsg::LbTokenCheck(res) => {
            app.services.lb_status.validating = false;
            match res {
                Ok(user) => {
                    app.services.lb_status.auth_invalid = false;
                    app.services.lb_status.last_error = None;
                    app.services.lb_status.validated_user = Some(user.clone());
                    app.log(format!("ListenBrainz token verified for '{user}'."));
                }
                Err(err) => {
                    app.services.lb_status.validated_user = None;
                    app.services.lb_status.last_error = Some(err.clone());
                    app.log(format!("ListenBrainz token check failed: {err}"));
                }
            }
        }
    }
}

fn handle_ui_cache(app: &mut KassetteApp, msg: UiCacheJobMsg) {
    match msg {
        UiCacheJobMsg::AlbumTree { gen_id, nodes } => {
            app.views.on_album_tree_ready(gen_id, nodes);
        }
        UiCacheJobMsg::AlbumCards {
            gen_id,
            cards,
            track_artists,
        } => {
            app.views.on_album_cards_ready(gen_id, cards, track_artists);
        }
        UiCacheJobMsg::Insights { gen_id, insights } => {
            app.views.on_insights_ready(gen_id, insights);
        }
        UiCacheJobMsg::InsightsFailed { gen_id, error } => {
            app.views.on_insights_failed(gen_id);
            error!("{error}");
            app.log(error);
        }
        UiCacheJobMsg::Facets {
            gen_id,
            cols,
            matching_ids,
        } => {
            if app.facets.on_ready(gen_id, cols, matching_ids) {
                app.views.facets_dirty = false;
                if app.facets.has_active_filter() || app.has_library_browse_filter() {
                    app.rebuild_visible_rows();
                }
            }
        }
    }
}
