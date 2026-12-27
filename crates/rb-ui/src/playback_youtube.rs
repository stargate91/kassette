use crate::KassetteApp;
use crate::jobs::spawn_ytdlp_resolve_streams;
use crate::playback_order::mix_seed;
use rb_audio::AudioCommand;
use rb_core::{Track, TrackId};
use rb_services::ytdlp::{YtdlpMediaMode, YtdlpResolvedStreams, is_youtube_url};
use std::path::PathBuf;

impl KassetteApp {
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

    /// Handles MPV/YouTube routing for `play_track_id`; returns `true` if handled or queued asynchronously.
    pub(crate) fn try_play_mpv_or_youtube(
        &mut self,
        tid: TrackId,
        row_idx: Option<usize>,
        record_history: bool,
        track: &Track,
    ) -> bool {
        let url_str = track.path.to_string_lossy().into_owned();
        let mpv_ok = self.mpv.is_available();
        if mpv_ok && !track.is_stream() && rb_library::metadata::is_video_file(&track.path) {
            self.start_mpv_track(tid, row_idx, record_history, track, &url_str, None);
            return true;
        }

        if is_youtube_url(&url_str) {
            if mpv_ok && self.ytdlp.effective_media_mode(true) == YtdlpMediaMode::VideoAndAudio {
                self.start_mpv_track(tid, row_idx, record_history, track, &url_str, None);
                return true;
            }

            self.mpv.stop();
            if let Some(streams) = self.yt_session.resolved_streams(tid, &url_str) {
                self.play_resolved_youtube_track(tid, row_idx, record_history, track, &streams);
                return true;
            }
            let gen_id = self.yt_session.begin_resolve_play(tid);
            self.playback.playing_track_id = Some(tid);
            self.playback.playing_row_idx = self.resolve_playing_row_idx(tid, row_idx);
            self.log("Resolving YouTube audio stream...");
            spawn_ytdlp_resolve_streams(
                self.ytdlp.clone(),
                mpv_ok,
                tid,
                gen_id,
                url_str,
                self.bg_tx.clone(),
            );
            return true;
        }

        self.mpv.stop();
        false
    }

    /// Rewrites `track.path` if it is a resolved YouTube audio stream ready for `rb-audio` gapless preloading;
    /// returns `false` when the track requires deferred `play_next` handoff (MPV video or unresolved YouTube).
    pub(crate) fn prepare_next_track_for_audio_queue(&self, track: &mut Track) -> bool {
        let url_str = track.path.to_string_lossy().into_owned();
        let is_yt = is_youtube_url(&url_str);
        let is_vid = !track.is_stream() && rb_library::metadata::is_video_file(&track.path);
        let mpv_ok = self.mpv.is_available();
        if mpv_ok
            && (is_vid
                || (is_yt
                    && self.ytdlp.effective_media_mode(true) == YtdlpMediaMode::VideoAndAudio))
        {
            return false;
        }
        if is_yt {
            if let Some(streams) = self.yt_session.resolved_streams(track.id, &url_str) {
                track.path = PathBuf::from(streams.audio_url);
            } else {
                return false;
            }
        }
        true
    }
}
