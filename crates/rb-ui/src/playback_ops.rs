use crate::SondeApp;
use crate::playback_order::mix_seed;
use crate::playback_sync::TrackServiceSyncMode;
use rb_audio::AudioCommand;
use rb_core::{PlaybackState, Track, TrackId};

impl SondeApp {
    pub(crate) fn toggle_play_pause(&mut self) {
        if self.mpv.is_active() {
            self.mpv.toggle_pause();
            return;
        }
        match self.audio.metrics.state() {
            PlaybackState::Playing => self.audio.send(AudioCommand::Pause),
            PlaybackState::Paused => self.audio.send(AudioCommand::Resume),
            PlaybackState::Stopped => {
                if let Some((tid, pos_ms)) = self.playback.pending_resume.take()
                    && self.playback.playing_track_id == Some(tid)
                    && self.catalog.contains(tid)
                {
                    let row = self.resolve_playing_row_idx(tid, self.playback.playing_row_idx);
                    self.play_track_id(tid, row, true);
                    if pos_ms > 0 && !self.mpv.is_active() {
                        self.audio.send(AudioCommand::SeekMs(pos_ms));
                    }
                } else {
                    let row = self.playlist.primary_row.unwrap_or(0);
                    self.play_visible_row(row);
                }
            }
        }
    }

    pub(crate) fn pause_playback(&mut self) {
        if self.mpv.is_active() {
            if self.mpv.state() == PlaybackState::Playing {
                self.mpv.toggle_pause();
            }
            return;
        }
        if self.audio.metrics.state() == PlaybackState::Playing {
            self.audio.send(AudioCommand::Pause);
        }
    }

    pub(crate) fn seek_to_ms(&mut self, new_ms: u64) {
        if self.mpv.is_active() {
            self.mpv.seek_ms(new_ms);
            self.sync_discord_presence(self.active_playback_state(), new_ms, true);
            return;
        }
        self.audio.send(AudioCommand::SeekMs(new_ms));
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
        self.finalize_active_play_session();
        self.sync_discord_presence(PlaybackState::Stopped, 0, true);
        self.yt_session.clear_pending_play();
        self.mpv.stop();
        self.playback.clear_playing();
        self.clear_window_and_tray_title(None);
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
        self.play_track_id(tid, Some(row_idx), true);
    }

    pub(crate) fn play_library_tracks(&mut self, ids: &[TrackId], start_tid: Option<TrackId>) {
        if ids.is_empty() {
            return;
        }
        let target = start_tid.unwrap_or(ids[0]);
        self.playback.library_play_tracks = ids.to_vec();
        self.play_track_id(target, None, true);
    }

    pub(crate) fn resolve_playing_row_idx(
        &self,
        tid: TrackId,
        row_idx: Option<usize>,
    ) -> Option<usize> {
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
            self.sync_track_external_services(t, TrackServiceSyncMode::TrackStarted, ctx);
        }
        self.queue_next_track();
    }

    pub(crate) fn play_track_id(
        &mut self,
        tid: TrackId,
        row_idx: Option<usize>,
        record_history: bool,
    ) {
        if self.yt_session.is_downloading(tid) {
            self.yt_session.begin_download_play(tid);
            let title = self
                .get_track(tid)
                .map(|t| rb_titlefmt::resolve_field("title", t).text)
                .unwrap_or_else(|| "YouTube clip".to_string());
            self.log(format!(
                "'{title}' is downloading — playback will start automatically once saved."
            ));
            return;
        }
        self.yt_session.clear_pending_download();
        self.playback.pending_resume = None;
        let Some(track) = self.get_track(tid).cloned() else {
            return;
        };
        if self.try_play_mpv_or_youtube(tid, row_idx, record_history, &track) {
            return;
        }

        self.yt_session.clear_pending_play();
        self.playback.random_seed = mix_seed(self.playback.random_seed ^ (tid.0 as u64));
        if record_history {
            self.playback.record_history(tid);
        }
        let rg = self.playback.linear_gain_for(&track);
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
            self.audio.send(AudioCommand::QueueNext(None));
            return;
        }
        let cand = self.playback.resolve_next_track_candidate(
            &self.playlist.visible_track_ids,
            self.playlist.primary_row,
            &self.catalog.track_index,
        );
        let Some((tid, _)) = cand else {
            self.audio.send(AudioCommand::QueueNext(None));
            return;
        };
        let Some((mut track_clone, rg)) = self
            .get_track(tid)
            .map(|t| (t.clone(), self.playback.linear_gain_for(t)))
        else {
            self.audio.send(AudioCommand::QueueNext(None));
            return;
        };
        if !self.prepare_next_track_for_audio_queue(&mut track_clone) {
            self.playback.queued_next_unresolved_youtube = true;
            self.audio.send(AudioCommand::QueueNext(None));
            return;
        }
        self.audio
            .send(AudioCommand::QueueNext(Some((track_clone, rg))));
    }

    pub(crate) fn play_next(&mut self) {
        let next_target = self
            .playback
            .resolve_next_play_target(&self.playlist.visible_track_ids, self.playlist.primary_row);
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
}
