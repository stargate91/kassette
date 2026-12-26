use crate::KassetteApp;
use crate::jobs::{
    DiscordCmd, LbCmd, ScrobbleCmd, send_discord_cmd, send_lb_cmd, send_lb_transition,
    send_scrobble_cmd, send_scrobble_transition,
};
use rb_core::{PlaybackState, Track};
use rb_services::discord_rpc::activity_from_track;
use rb_services::scrobble::ScrobbleRules;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrackServiceSyncMode {
    TrackStarted,
    StreamMetadata,
}

impl KassetteApp {
    pub(crate) fn lb_scrobble_rules(&self) -> ScrobbleRules {
        ScrobbleRules {
            enabled: self.listenbrainz.enabled,
            send_now_playing: self.listenbrainz.send_now_playing,
            scrobble_radio: self.listenbrainz.scrobble_radio,
            threshold_pct: self.listenbrainz.threshold_pct,
        }
    }

    pub(crate) fn sync_discord_presence(
        &mut self,
        state: PlaybackState,
        pos_ms: u64,
        force: bool,
    ) {
        if !self.discord_rpc.enabled || self.playback.abx_playback_active {
            if self.last_discord_sig.take().is_some() {
                send_discord_cmd(self.discord_tx.as_ref(), DiscordCmd::SetActivity(None));
            }
            return;
        }
        if state == PlaybackState::Stopped {
            if self.last_discord_sig.take().is_some() {
                send_discord_cmd(self.discord_tx.as_ref(), DiscordCmd::SetActivity(None));
            }
            return;
        }
        let Some(tid) = self.playback.playing_track_id else {
            return;
        };
        let Some(t) = self.get_track(tid) else {
            return;
        };
        let title_key = t.tags.get_first("TITLE").map(str::to_string);
        let pos_bucket = pos_ms / 1000;
        let changed = match &self.last_discord_sig {
            Some((p_tid, p_st, p_title, p_pos)) => {
                force
                    || *p_tid != Some(tid)
                    || *p_st != state
                    || *p_title != title_key
                    || pos_bucket.abs_diff(*p_pos) >= 4
            }
            None => true,
        };
        if !changed {
            return;
        }
        let act = activity_from_track(t, pos_ms, state, &self.discord_rpc);
        self.last_discord_sig = Some((Some(tid), state, title_key, pos_bucket));
        send_discord_cmd(self.discord_tx.as_ref(), DiscordCmd::SetActivity(act));
    }

    pub(crate) fn finalize_active_play_session(&mut self) {
        if let Some(item) = self.scrobble_tracker.on_stop_or_clear(&self.lastfm) {
            send_scrobble_cmd(self.scrobble_tx.as_ref(), ScrobbleCmd::EnqueueAndFlush(item));
        }
        if let Some(item) = self
            .lb_tracker
            .on_stop_or_clear_enabled(self.listenbrainz.enabled)
        {
            send_lb_cmd(self.lb_tx.as_ref(), LbCmd::EnqueueAndFlush(item));
        }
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
            && self.theme.auto_fetch_artist_art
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
        let lb_rules = self.lb_scrobble_rules();
        match mode {
            TrackServiceSyncMode::TrackStarted => {
                if let Some(done) = self.playback.play_tracker.on_track_started(track) {
                    self.record_completed_play(done);
                }
                let tr = self.scrobble_tracker.on_track_started(track, &self.lastfm);
                send_scrobble_transition(self.scrobble_tx.as_ref(), tr);
                let lb_tr = self
                    .lb_tracker
                    .on_track_started_rules(track, lb_rules, false);
                send_lb_transition(self.lb_tx.as_ref(), lb_tr);
            }
            TrackServiceSyncMode::StreamMetadata => {
                if !abx_active {
                    if let Some(done) = self.playback.play_tracker.on_stream_metadata(track) {
                        self.record_completed_play(done);
                    }
                    let tr = self.scrobble_tracker.on_stream_metadata(track, &self.lastfm);
                    send_scrobble_transition(self.scrobble_tx.as_ref(), tr);
                    let lb_tr = self
                        .lb_tracker
                        .on_stream_metadata_rules(track, lb_rules, false);
                    send_lb_transition(self.lb_tx.as_ref(), lb_tr);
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

