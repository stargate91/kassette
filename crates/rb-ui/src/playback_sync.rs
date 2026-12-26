use crate::KassetteApp;
use rb_core::{PlaybackState, Track};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrackServiceSyncMode {
    TrackStarted,
    StreamMetadata,
}

impl KassetteApp {
    pub(crate) fn sync_discord_presence(
        &mut self,
        state: PlaybackState,
        pos_ms: u64,
        force: bool,
    ) {
        let track = self
            .playback
            .playing_track_id
            .and_then(|tid| self.catalog.get(tid).map(|t| (tid, t)));
        self.services.sync_discord_presence(
            track,
            state,
            pos_ms,
            self.playback.abx_playback_active,
            force,
        );
    }

    pub(crate) fn finalize_active_play_session(&mut self) {
        self.services.finalize_scrobble_sessions();
        if let Some(done) = self.playback.play_tracker.on_stop_or_clear() {
            self.record_completed_play(done);
        }
    }

    pub(crate) fn sync_artist_art_and_window_title(
        &mut self,
        track: &Track,
        ctx: Option<&eframe::egui::Context>,
        allow_art_fetch: bool,
    ) {
        if allow_art_fetch
            && self.appearance.theme.auto_fetch_artist_art
            && let Some(artist) = rb_library::artist_art::primary_artist_for_art(track)
            && self.artist_art.resolve(&artist, Some(track)).is_empty()
        {
            self.trigger_fetch_artist_art(artist, true);
        }
        let title_win = self.window_title_pattern.evaluate(track);
        self.current_window_title = title_win.clone();
        if let Some(egui_ctx) = ctx {
            egui_ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Title(title_win));
        }
    }

    pub(crate) fn sync_track_external_services(
        &mut self,
        track: &Track,
        mode: TrackServiceSyncMode,
        ctx: Option<&eframe::egui::Context>,
    ) {
        let abx_active = self.playback.abx_playback_active;
        match mode {
            TrackServiceSyncMode::TrackStarted => {
                if let Some(done) = self.playback.play_tracker.on_track_started(track) {
                    self.record_completed_play(done);
                }
                self.services.on_track_started(track);
            }
            TrackServiceSyncMode::StreamMetadata => {
                if !abx_active {
                    if let Some(done) = self.playback.play_tracker.on_stream_metadata(track) {
                        self.record_completed_play(done);
                    }
                    self.services.on_stream_metadata(track);
                }
            }
        }

        let (discord_state, allow_art_fetch) = match mode {
            TrackServiceSyncMode::TrackStarted => (PlaybackState::Playing, true),
            TrackServiceSyncMode::StreamMetadata => (self.active_playback_state(), !abx_active),
        };
        self.sync_discord_presence(discord_state, 0, true);
        self.sync_artist_art_and_window_title(track, ctx, allow_art_fetch);

        let title = rb_titlefmt::resolve_field("title", track).text;
        let artist = rb_titlefmt::resolve_field("artist", track).text;
        let album = rb_titlefmt::resolve_field("album", track).text;
        let album_opt = (!album.is_empty()).then_some(album.as_str());
        match mode {
            TrackServiceSyncMode::TrackStarted => {
                self.os_media.notify_track_started(
                    Some(&title),
                    Some(&artist),
                    album_opt,
                    track.effective_duration_ms(),
                );
            }
            TrackServiceSyncMode::StreamMetadata => {
                self.os_media.set_metadata(
                    Some(&title),
                    Some(&artist),
                    album_opt,
                    track.effective_duration_ms(),
                );
            }
        }
    }
}

