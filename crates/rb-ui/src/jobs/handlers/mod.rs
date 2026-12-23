mod artwork;
mod audio_tools;
mod lastfm;
mod library;
mod tagging;

use super::messages::{BgJobMsg, MediaJobMsg, UiCacheJobMsg};
use crate::KassetteApp;
use crate::actions::apply_file_dialog_paths;
use eframe::egui;
use rb_core::TrackId;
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
                BgJobMsg::Media(m) => handle_media(self, m),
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

fn handle_media(app: &mut KassetteApp, msg: MediaJobMsg) {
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

