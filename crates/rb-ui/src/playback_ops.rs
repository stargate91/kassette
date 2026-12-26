use crate::KassetteApp;
use crate::jobs::{
    DiscordCmd, LbCmd, ScrobbleCmd, send_discord_cmd, send_lb_cmd, send_lb_transition,
    send_scrobble_cmd, spawn_ytdlp_resolve_streams,
};
use crate::playback_order::mix_seed;
use rb_audio::AudioCommand;
use rb_core::{PlaybackState, Track, TrackId};
use rb_services::discord_rpc::activity_from_track;
use rb_services::scrobble::ScrobbleRules;
use rb_services::ytdlp::{
    YTDLP_CACHE_MAX_DURATION_MS, YtdlpResolvedStreams, is_youtube_url,
};
use std::path::PathBuf;

impl KassetteApp {
    pub(crate) fn toggle_play_pause(&mut self) {
        if self.mpv.is_active() {
            self.mpv.toggle_pause();
            return;
        }
        match self.audio.metrics.state() {
            rb_core::PlaybackState::Playing => self.audio.send(AudioCommand::Pause),
            rb_core::PlaybackState::Paused => self.audio.send(AudioCommand::Resume),
            rb_core::PlaybackState::Stopped => {
                let row = self.playlist.primary_row.unwrap_or(0);
                self.play_visible_row(row);
            }
        }
    }

    pub(crate) fn pause_playback(&mut self) {
        if self.mpv.is_active() {
            if self.mpv.state() == rb_core::PlaybackState::Playing {
                self.mpv.toggle_pause();
            }
            return;
        }
        if self.audio.metrics.state() == rb_core::PlaybackState::Playing {
            self.audio.send(AudioCommand::Pause);
        }
    }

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

    pub(crate) fn seek_to_ms(&mut self, new_ms: u64) {
        if self.mpv.is_active() {
            self.mpv.seek_ms(new_ms);
            self.sync_discord_presence(self.active_playback_state(), new_ms, true);
            return;
        }
        self.audio.send(AudioCommand::SeekMs(new_ms));
        self.video_player.on_seek(new_ms);
        self.sync_discord_presence(self.active_playback_state(), new_ms, true);
    }

    pub(crate) fn handle_seekbar_interaction(&mut self, new_ms: u64, committed: bool) {
        if committed {
            self.seek_to_ms(new_ms);
            self.last_live_seek_ms = new_ms;
            self.last_live_seek = std::time::Instant::now();
            self.seeking_ms = None;
        } else {
            self.seeking_ms = Some(new_ms);
            let (min_interval_ms, min_delta_ms) =
                if self.mpv.is_active() || self.audio.metrics.is_ffmpeg_active() {
                    (280, 400)
                } else {
                    (65, 150)
                };
            if self.last_live_seek.elapsed() >= std::time::Duration::from_millis(min_interval_ms)
                && new_ms.abs_diff(self.last_live_seek_ms) >= min_delta_ms
            {
                self.seek_to_ms(new_ms);
                self.last_live_seek_ms = new_ms;
                self.last_live_seek = std::time::Instant::now();
            }
        }
    }

    pub(crate) fn stop_playback(&mut self) {
        if let Some(item) = self.scrobble_tracker.on_stop_or_clear(&self.lastfm) {
            send_scrobble_cmd(self.scrobble_tx.as_ref(), ScrobbleCmd::EnqueueAndFlush(item));
        }
        if let Some(item) = self
            .lb_tracker
            .on_stop_or_clear_enabled(self.listenbrainz.enabled)
        {
            send_lb_cmd(self.lb_tx.as_ref(), LbCmd::EnqueueAndFlush(item));
        }
        self.sync_discord_presence(PlaybackState::Stopped, 0, true);
        if let Some(done) = self.playback.play_tracker.on_stop_or_clear() {
            self.record_completed_play(done);
        }
        self.yt_session.clear_pending_play();
        self.mpv.stop();
        self.video_player.stop();
        self.playback.clear_playing();
        self.audio.send(AudioCommand::Stop);
        self.refresh_active_autoplaylist_if_stale();
    }

    pub(crate) fn toggle_mute(&mut self) {
        let effective = self.playback.toggle_mute();
        self.audio.send(AudioCommand::SetVolume(effective));
        self.mpv.set_volume(
            (self.playback.volume * self.playback.sleep_attenuation).clamp(0.0, 1.0),
            self.playback.muted,
        );
    }

    pub(crate) fn apply_volume_change(&mut self, new_vol: f32) {
        let effective = self.playback.set_volume(new_vol);
        self.audio.send(AudioCommand::SetVolume(effective));
        self.mpv.set_volume(
            (self.playback.volume * self.playback.sleep_attenuation).clamp(0.0, 1.0),
            self.playback.muted,
        );
    }

    fn try_fill_auto_dj(&mut self) -> bool {
        if !self.playback.auto_dj.enabled || self.playback.stop_after_current {
            return false;
        }
        let target = self.playback.auto_dj.target_buffer_tracks.max(1);
        if self.playback.queue.len() >= target {
            return false;
        }
        let seed_track = self
            .playback
            .playing_track_id
            .or_else(|| self.playback.play_history.last().copied())
            .and_then(|id| self.get_track(id));
        let mut excluded: std::collections::HashSet<TrackId> =
            self.playback.queue.iter().copied().collect();
        if let Some(tid) = self.playback.playing_track_id {
            excluded.insert(tid);
        }
        let need = target - self.playback.queue.len();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(1);
        let salt = self.playback.random_seed ^ nanos;
        let picks = crate::auto_dj::pick_auto_dj_candidates(
            seed_track,
            &self.catalog.tracks,
            &self.playback.play_history,
            &excluded,
            &self.playback.auto_dj,
            salt,
            |t| self.playback.should_skip_track(t),
            need,
        );
        if picks.is_empty() {
            return false;
        }
        self.playback.enqueue(&picks, false);
        true
    }

    pub(crate) fn sync_playing_row_idx(&mut self) {
        self.playback.sync_playing_row(&self.playlist.visible_track_ids);
    }

    pub(crate) fn rebuild_shuffle_deck(&mut self) {
        self.playback.rebuild_shuffle_deck(
            &self.playlist.visible_track_ids,
            &self.catalog.track_index,
            &self.catalog.tracks,
        );
    }

    pub(crate) fn play_visible_row(&mut self, row_idx: usize) {
        let Some(&tid) = self.playlist.visible_track_ids.get(row_idx) else {
            return;
        };
        self.playback.library_play_tracks.clear();
        self.playback.active_from_queue = false;
        self.playback.queue_resume_row = None;
        self.play_track_id(tid, Some(row_idx), true);
    }

    pub(crate) fn play_library_tracks(&mut self, ids: &[TrackId], start_tid: Option<TrackId>) {
        if ids.is_empty() {
            return;
        }
        let target = start_tid.unwrap_or(ids[0]);
        self.playback.library_play_tracks = ids.to_vec();
        self.playback.active_from_queue = false;
        self.playback.queue_resume_row = None;
        self.play_track_id(target, None, true);
    }

    pub(crate) fn yt_cache_dir(&self) -> PathBuf {
        crate::youtube_session::YoutubeSessionState::cache_dir(&self.db_path, &self.ytdlp)
    }

    pub(crate) fn cached_youtube_streams(
        &self,
        tid: TrackId,
        source_url: &str,
    ) -> Option<YtdlpResolvedStreams> {
        self.yt_session
            .cached_streams(tid, source_url, &self.db_path, &self.ytdlp)
    }

    fn resolve_playing_row_idx(&self, tid: TrackId, row_idx: Option<usize>) -> Option<usize> {
        row_idx.or_else(|| {
            self.playback
                .library_play_tracks
                .is_empty()
                .then(|| {
                    self.playlist
                        .visible_track_ids
                        .iter()
                        .position(|&id| id == tid)
                })
                .flatten()
        })
    }

    pub(crate) fn play_resolved_youtube_track(
        &mut self,
        tid: TrackId,
        row_idx: Option<usize>,
        record_history: bool,
        orig_track: &Track,
        streams: &YtdlpResolvedStreams,
    ) {
        self.yt_session.clear_pending_play();
        self.playback.abx_playback_active = false;
        self.playback.queued_next_from_queue = None;
        if !self.playback.active_from_queue {
            self.playback.queue_resume_row = None;
        }
        self.playback.random_seed = mix_seed(self.playback.random_seed ^ (tid.0 as u64));
        if record_history {
            self.playback.record_history(tid);
        }
        let rg = self.playback.linear_gain_for(orig_track);
        let mut play_track = orig_track.clone();
        play_track.path = PathBuf::from(&streams.audio_url);
        self.audio.send(AudioCommand::PlayTrack {
            track: play_track,
            replay_gain_linear: rg,
        });
        self.video_player.stop();
        self.playback.playing_track_id = Some(tid);
        self.playback.playing_row_idx = self.resolve_playing_row_idx(tid, row_idx);
        self.queue_next_track();
    }

    pub(crate) fn start_mpv_track(
        &mut self,
        tid: TrackId,
        row_idx: Option<usize>,
        record_history: bool,
        track: &Track,
        source: &str,
        external_audio: Option<&str>,
    ) {
        self.yt_session.clear_pending_play();
        self.playback.abx_playback_active = false;
        self.playback.queued_next_from_queue = None;
        if !self.playback.active_from_queue {
            self.playback.queue_resume_row = None;
        }
        self.playback.random_seed = mix_seed(self.playback.random_seed ^ (tid.0 as u64));
        if record_history {
            self.playback.record_history(tid);
        }
        self.audio.send(AudioCommand::QueueNext(None));
        self.audio.send(AudioCommand::Stop);
        self.video_player.stop();

        let (max_w, max_h) = self.ytdlp.preferred_quality.max_bounds();
        let fmt = crate::mpv::player::mpv_ytdl_format_for_bounds(max_w, max_h);
        if let Err(e) = self.mpv.play(
            tid,
            source,
            external_audio,
            track.effective_duration_ms(),
            self.playback.volume,
            self.playback.muted,
            &fmt,
            &self.ytdlp.cookies_from_browser,
        ) {
            tracing::error!("libmpv play failed: {e}");
            self.log(format!("libmpv playback failed: {e}"));
            return;
        }

        self.on_active_track_started(tid, Some(track), Some(row_idx), None);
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

    pub(crate) fn on_active_track_started(
        &mut self,
        tid: TrackId,
        track: Option<&Track>,
        explicit_row: Option<Option<usize>>,
        ctx: Option<&eframe::egui::Context>,
    ) {
        self.refresh_active_autoplaylist_if_stale();
        self.playback
            .on_track_started(tid, &self.playlist.visible_track_ids);
        if let Some(row_idx) = explicit_row {
            self.playback.playing_row_idx = self.resolve_playing_row_idx(tid, row_idx);
        }
        if self.playback.cursor_follows_playback
            && self.playback.library_play_tracks.is_empty()
            && let Some(row) = self.playback.playing_row_idx
        {
            self.playlist.scroll_to_row = Some((row, None));
        }
        self.lyrics.last_scrolled = None;
        self.ensure_dock_artwork(tid);

        if let Some(t) = track {
            if let Some(done) = self.playback.play_tracker.on_track_started(t) {
                self.record_completed_play(done);
            }
            let tr = self.scrobble_tracker.on_track_started(t, &self.lastfm);
            crate::jobs::send_scrobble_transition(self.scrobble_tx.as_ref(), tr);
            let lb_rules = self.lb_scrobble_rules();
            let lb_tr = self.lb_tracker.on_track_started_rules(t, lb_rules, false);
            send_lb_transition(self.lb_tx.as_ref(), lb_tr);
            self.sync_discord_presence(PlaybackState::Playing, 0, true);
            self.sync_artist_art_and_window_title(t, ctx, true);
            let title = rb_titlefmt::resolve_field("title", t).text;
            let artist = rb_titlefmt::resolve_field("artist", t).text;
            let album = rb_titlefmt::resolve_field("album", t).text;
            self.os_media.notify_track_started(
                Some(&title),
                Some(&artist),
                (!album.is_empty()).then_some(album.as_str()),
                t.effective_duration_ms(),
            );
        }
        self.queue_next_track();
    }

    pub(crate) fn play_track_id(
        &mut self,
        tid: TrackId,
        row_idx: Option<usize>,
        record_history: bool,
    ) {
        self.yt_session.clear_pending_download();
        let Some(track) = self.get_track(tid).cloned() else {
            return;
        };
        let url_str = track.path.to_string_lossy().into_owned();
        let cache_dir_opt = self
            .ytdlp
            .effective_cache_limit()
            .is_enabled()
            .then(|| self.yt_cache_dir());
        if self.mpv.is_available() {
            if is_youtube_url(&url_str) {
                if let Some(streams) = self.cached_youtube_streams(tid, &url_str)
                    && streams.is_cached_local
                {
                    let source = streams.video_url.as_deref().unwrap_or(&streams.audio_url);
                    self.start_mpv_track(tid, row_idx, record_history, &track, source, None);
                    return;
                }
                self.start_mpv_track(tid, row_idx, record_history, &track, &url_str, None);
                if self.ytdlp.effective_cache_limit().is_enabled()
                    && track.audio.duration_ms > 0
                    && let Some(video_id) = rb_services::ytdlp::extract_youtube_video_id(&url_str)
                    && self.yt_session.try_start_cache_job(video_id.clone())
                {
                    let disp_title = rb_titlefmt::resolve_field("title", &track).text;
                    crate::jobs::spawn_ytdlp_cache_clip(
                        self.ytdlp.clone(),
                        self.yt_cache_dir(),
                        url_str,
                        video_id,
                        disp_title,
                        std::sync::Arc::clone(&self.job_progress),
                        self.bg_tx.clone(),
                    );
                }
                return;
            }
            if !track.is_stream() && rb_library::metadata::is_video_file(&track.path) {
                self.start_mpv_track(tid, row_idx, record_history, &track, &url_str, None);
                return;
            }
        }

        self.mpv.stop();
        if is_youtube_url(&url_str) {
            if let Some(streams) = self.cached_youtube_streams(tid, &url_str) {
                self.yt_session
                    .insert_resolved(tid, url_str, streams.clone());
                self.play_resolved_youtube_track(tid, row_idx, record_history, &track, &streams);
                return;
            }
            self.video_player.stop();
            let gen_id = self.yt_session.begin_resolve_play(tid);
            self.playback.playing_track_id = Some(tid);
            self.playback.playing_row_idx = self.resolve_playing_row_idx(tid, row_idx);
            if cache_dir_opt.is_some()
                && track.audio.duration_ms > 0
                && track.audio.duration_ms <= YTDLP_CACHE_MAX_DURATION_MS
            {
                self.log("Caching & resolving YouTube clip...");
            } else {
                self.log("Resolving YouTube stream...");
            }
            spawn_ytdlp_resolve_streams(
                self.ytdlp.clone(),
                cache_dir_opt,
                tid,
                gen_id,
                url_str,
                track.audio.duration_ms,
                false,
                self.bg_tx.clone(),
            );
            return;
        }

        self.yt_session.clear_pending_play();
        self.playback.abx_playback_active = false;
        self.playback.queued_next_from_queue = None;
        if !self.playback.active_from_queue {
            self.playback.queue_resume_row = None;
        }
        self.playback.random_seed = mix_seed(self.playback.random_seed ^ (tid.0 as u64));
        if record_history {
            self.playback.record_history(tid);
        }
        let rg = self.playback.linear_gain_for(&track);
        self.video_player.stop();
        self.audio.send(AudioCommand::PlayTrack {
            track,
            replay_gain_linear: rg,
        });
        self.playback.playing_track_id = Some(tid);
        self.playback.playing_row_idx = self.resolve_playing_row_idx(tid, row_idx);
        self.queue_next_track();
    }

    pub(crate) fn queue_next_track(&mut self) {
        self.playback.queued_next_unresolved_youtube = false;
        if self.mpv.is_active() {
            self.playback.queued_next_from_queue = None;
            self.audio.send(AudioCommand::QueueNext(None));
            return;
        }
        let cand = self
            .playback
            .resolve_next_track_candidate_filtered(
                &self.playlist.visible_track_ids,
                self.playlist.primary_row,
                &self.catalog.track_index,
                |cand| {
                    self.catalog
                        .get(cand)
                        .is_some_and(|t| self.playback.should_skip_track(t))
                },
            )
            .or_else(|| {
                if self.try_fill_auto_dj() {
                    self.playback.resolve_next_track_candidate_filtered(
                        &self.playlist.visible_track_ids,
                        self.playlist.primary_row,
                        &self.catalog.track_index,
                        |cand| {
                            self.catalog
                                .get(cand)
                                .is_some_and(|t| self.playback.should_skip_track(t))
                        },
                    )
                } else {
                    None
                }
            });
        let Some((tid, from_queue)) = cand else {
            self.playback.queued_next_from_queue = None;
            self.audio.send(AudioCommand::QueueNext(None));
            return;
        };
        let Some((mut track_clone, rg)) = self
            .get_track(tid)
            .map(|t| (t.clone(), self.playback.linear_gain_for(t)))
        else {
            self.playback.queued_next_from_queue = None;
            self.audio.send(AudioCommand::QueueNext(None));
            return;
        };
        let url_str = track_clone.path.to_string_lossy().into_owned();
        let is_yt = is_youtube_url(&url_str);
        let is_vid = !track_clone.is_stream() && rb_library::metadata::is_video_file(&track_clone.path);
        if self.mpv.is_available() && (is_yt || is_vid) {
            self.playback.queued_next_from_queue = None;
            self.playback.queued_next_unresolved_youtube = true;
            self.audio.send(AudioCommand::QueueNext(None));
            return;
        }
        if is_yt {
            if let Some(streams) = self.cached_youtube_streams(tid, &url_str) {
                track_clone.path = PathBuf::from(streams.audio_url);
            } else {
                self.playback.queued_next_from_queue = None;
                self.playback.queued_next_unresolved_youtube = true;
                self.audio.send(AudioCommand::QueueNext(None));
                return;
            }
        }
        self.playback.queued_next_from_queue = from_queue.then_some(tid);
        self.audio
            .send(AudioCommand::QueueNext(Some((track_clone, rg))));
    }

    pub(crate) fn enqueue_tracks(&mut self, tids: &[TrackId], front: bool) {
        if tids.is_empty() {
            return;
        }
        self.playback.enqueue(tids, front);
        self.queue_next_track();
    }

    pub(crate) fn remove_tracks_from_queue(&mut self, tids: &[TrackId]) {
        if self.playback.remove_from_queue(tids) {
            self.queue_next_track();
        }
    }

    pub(crate) fn flush_queue(&mut self) {
        self.playback.clear_queue();
        self.queue_next_track();
    }

    pub(crate) fn play_next(&mut self) {
        let next_target = {
            let catalog = &self.catalog;
            let skip_expr = self
                .playback
                .skip_query_enabled
                .then(|| self.playback.compiled_skip_query.clone())
                .flatten();
            self.playback.resolve_next_play_target_filtered(
                &self.playlist.visible_track_ids,
                self.playlist.primary_row,
                |cand| {
                    skip_expr
                        .as_ref()
                        .is_some_and(|q| catalog.get(cand).is_some_and(|t| q.matches(t)))
                },
            )
        }
        .or_else(|| {
            if self.try_fill_auto_dj() {
                let catalog = &self.catalog;
                let skip_expr = self
                    .playback
                    .skip_query_enabled
                    .then(|| self.playback.compiled_skip_query.clone())
                    .flatten();
                self.playback.resolve_next_play_target_filtered(
                    &self.playlist.visible_track_ids,
                    self.playlist.primary_row,
                    |cand| {
                        skip_expr
                            .as_ref()
                            .is_some_and(|q| catalog.get(cand).is_some_and(|t| q.matches(t)))
                    },
                )
            } else {
                None
            }
        });
        if let Some((tid, row_opt)) = next_target {
            if row_opt.is_some() {
                self.playback.library_play_tracks.clear();
            }
            self.play_track_id(tid, row_opt, true);
        }
    }

    pub(crate) fn play_prev(&mut self) {
        if let Some((tid, row_opt)) = self
            .playback
            .resolve_prev_play_target(&self.playlist.visible_track_ids)
        {
            if row_opt.is_some() {
                self.playback.library_play_tracks.clear();
            }
            self.playback.active_from_queue = false;
            self.playback.queue_resume_row = None;
            self.play_track_id(tid, row_opt, false);
        }
    }

    pub(crate) fn play_random(&mut self) {
        let len = self.playlist.visible_track_ids.len();
        if len == 0 {
            return;
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos() as u64)
            .unwrap_or(1);
        self.playback.random_seed = mix_seed(self.playback.random_seed ^ nanos);
        let mut idx = (self.playback.random_seed as usize) % len;
        if len > 1 && Some(idx) == self.playback.playing_row_idx {
            idx = (idx + 1) % len;
        }
        self.play_visible_row(idx);
    }

    pub(crate) fn set_always_on_top(&mut self, ctx: &eframe::egui::Context, on_top: bool) {
        self.always_on_top = on_top;
        let effective = on_top || self.mini_deck.active;
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::WindowLevel(if effective {
            eframe::egui::WindowLevel::AlwaysOnTop
        } else {
            eframe::egui::WindowLevel::Normal
        }));
    }
}

