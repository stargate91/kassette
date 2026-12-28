use crate::SondeApp;
use crate::theme::DEFAULT_WINDOW_TITLE_FORMAT;
use rb_core::{PlaybackState, Track};
use rb_titlefmt::TitleFormat;
use tracing::warn;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrackServiceSyncMode {
    TrackStarted,
    StreamMetadata,
}

pub(crate) fn compile_window_title_pattern(raw: &str) -> TitleFormat {
    let trimmed = raw.trim();
    if !trimmed.is_empty() {
        match TitleFormat::compile(trimmed) {
            Ok(tf) => return tf,
            Err(e) => warn!("Invalid window title pattern '{trimmed}': {e}; using default"),
        }
    }
    TitleFormat::compile(DEFAULT_WINDOW_TITLE_FORMAT)
        .expect("default window title format must compile")
}

pub(crate) fn format_window_title(raw: &str, active: bool) -> String {
    let trimmed = raw.trim();
    if !active || trimmed.is_empty() {
        "Sonde".to_string()
    } else if trimmed.ends_with("[Sonde]") {
        trimmed.to_string()
    } else {
        format!("{trimmed} [Sonde]")
    }
}

impl SondeApp {
    pub(crate) fn apply_window_title_text(
        &mut self,
        title_win: String,
        ctx: Option<&eframe::egui::Context>,
    ) {
        let is_active = self.active_playback_state() != PlaybackState::Stopped;
        let effective = format_window_title(&title_win, is_active);
        self.current_window_title = if is_active && !title_win.trim().is_empty() {
            effective.clone()
        } else {
            String::new()
        };
        if let Some(egui_ctx) = ctx {
            egui_ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Title(effective.clone()));
        }
        self.tray.set_tooltip(&effective);
    }

    pub(crate) fn clear_window_and_tray_title(&mut self, ctx: Option<&eframe::egui::Context>) {
        self.current_window_title.clear();
        if let Some(egui_ctx) = ctx {
            egui_ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Title("Sonde".into()));
        }
        self.tray.set_tooltip("Sonde");
    }

    pub(crate) fn refresh_window_and_tray_title(&mut self, ctx: Option<&eframe::egui::Context>) {
        self.window_title_pattern =
            compile_window_title_pattern(&self.appearance.theme.window_title_format);
        if self.active_playback_state() == PlaybackState::Stopped {
            self.clear_window_and_tray_title(ctx);
            return;
        }
        if let Some(track) = self
            .playback
            .playing_track_id
            .and_then(|tid| self.catalog.get(tid))
            .cloned()
        {
            let title_win = self.window_title_pattern.evaluate(&track);
            self.apply_window_title_text(title_win, ctx);
        } else {
            self.clear_window_and_tray_title(ctx);
        }
    }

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
        self.services
            .sync_discord_presence(track, state, pos_ms, force);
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
            && !self.artist_art.resolve_any_for_track(track)
        {
            self.trigger_fetch_artist_art(artist, true);
        }
        let title_win = self.window_title_pattern.evaluate(track);
        self.apply_window_title_text(title_win, ctx);
    }

    pub(crate) fn sync_track_external_services(
        &mut self,
        track: &Track,
        mode: TrackServiceSyncMode,
        ctx: Option<&eframe::egui::Context>,
    ) {
        match mode {
            TrackServiceSyncMode::TrackStarted => {
                if let Some(done) = self.playback.play_tracker.on_track_started(track) {
                    self.record_completed_play(done);
                }
                self.services.on_track_started(track);
            }
            TrackServiceSyncMode::StreamMetadata => {
                if let Some(done) = self.playback.play_tracker.on_stream_metadata(track) {
                    self.record_completed_play(done);
                }
                self.services.on_stream_metadata(track);
            }
        }

        let (discord_state, allow_art_fetch) = match mode {
            TrackServiceSyncMode::TrackStarted => (PlaybackState::Playing, true),
            TrackServiceSyncMode::StreamMetadata => (self.active_playback_state(), true),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_window_title_format_evaluates_arbitrary_tags_and_separators() {
        let mut tags = rb_core::TagMap::new();
        tags.set_single("ARTIST", "Ay Yola");
        tags.set_single("TITLE", "Homay");
        tags.set_single("ALBUM", "Ural Batyr");
        tags.set_single("DATE", "2025");
        let track = Track {
            id: rb_core::TrackId(1),
            path: std::path::PathBuf::from("homay.flac"),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 100,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: rb_core::AudioProperties {
                codec: "FLAC".into(),
                ..Default::default()
            },
            replay_gain: rb_core::ReplayGainInfo::default(),
            tags,
            rating: None,
            play_count: 0,
            in_library: true,
        };

        let tf = compile_window_title_pattern("%artist% :: %title% [%album% (%date%)] | %codec%");
        assert_eq!(tf.evaluate(&track), "Ay Yola :: Homay Ural Batyr (2025) | FLAC");

        // Invalid syntax falls back to the default pattern cleanly without panicking.
        let fallback = compile_window_title_pattern("$broken(");
        assert_eq!(fallback.evaluate(&track), "Ay Yola - Homay");

        assert_eq!(
            format_window_title("Ay Yola - Homay", true),
            "Ay Yola - Homay [Sonde]"
        );
        assert_eq!(format_window_title("Ay Yola - Homay", false), "Sonde");
        assert_eq!(format_window_title("  ", true), "Sonde");
    }
}

