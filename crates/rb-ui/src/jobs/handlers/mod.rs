mod artwork;
mod audio_tools;
mod lastfm;
mod library;
mod media;
mod tagging;
mod ytdlp;

use super::messages::{BgJobMsg, UiCacheJobMsg};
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

fn handle_ui_cache(app: &mut KassetteApp, msg: UiCacheJobMsg) {
    match msg {
        UiCacheJobMsg::AlbumTree { gen_id, nodes } => {
            app.views.on_album_tree_ready(gen_id, nodes);
        }
        UiCacheJobMsg::AlbumTreeFailed { gen_id, err } => {
            if app.views.album_tree.gen_id == gen_id {
                app.views.album_tree.building = false;
            }
            error!("Album tree rebuild failed: {err}");
            app.log(format!("Library tree rebuild failed: {err}"));
        }
        UiCacheJobMsg::AlbumCards {
            gen_id,
            cards,
            track_artists,
        } => {
            app.views.on_album_cards_ready(gen_id, cards, track_artists);
        }
        UiCacheJobMsg::AlbumCardsFailed { gen_id, err } => {
            if app.views.album_cards.gen_id == gen_id {
                app.views.album_cards.building = false;
            }
            error!("Album grid rebuild failed: {err}");
            app.log(format!("Library grid rebuild failed: {err}"));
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
        UiCacheJobMsg::FacetsFailed { gen_id, err } => {
            if app.facets.facets_gen == gen_id {
                app.facets.building = false;
            }
            error!("Facets rebuild failed: {err}");
            app.log(format!("Facets rebuild failed: {err}"));
        }
    }
}
