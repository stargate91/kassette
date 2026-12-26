use crate::KassetteApp;
use crate::jobs::spawn_ytdlp_resolve_streams;
use crate::playback_order::mix_seed;
use rb_audio::AudioCommand;
use rb_core::{Track, TrackId};
use rb_services::ytdlp::{
    YTDLP_CACHE_MAX_DURATION_MS, YtdlpResolvedStreams, is_youtube_url,
};
use std::path::PathBuf;

impl KassetteApp {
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

    /// Handles MPV/YouTube routing for `play_track_id`; returns `true` if handled or queued asynchronously.
    pub(crate) fn try_play_mpv_or_youtube(
        &mut self,
        tid: TrackId,
        row_idx: Option<usize>,
        record_history: bool,
        track: &Track,
    ) -> bool {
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
                    self.start_mpv_track(tid, row_idx, record_history, track, source, None);
                    return true;
                }
                self.start_mpv_track(tid, row_idx, record_history, track, &url_str, None);
                if self.ytdlp.effective_cache_limit().is_enabled()
                    && track.audio.duration_ms > 0
                    && let Some(video_id) = rb_services::ytdlp::extract_youtube_video_id(&url_str)
                    && self.yt_session.try_start_cache_job(video_id.clone())
                {
                    let disp_title = rb_titlefmt::resolve_field("title", track).text;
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
                return true;
            }
            if !track.is_stream() && rb_library::metadata::is_video_file(&track.path) {
                self.start_mpv_track(tid, row_idx, record_history, track, &url_str, None);
                return true;
            }
        }

        self.mpv.stop();
        if is_youtube_url(&url_str) {
            if let Some(streams) = self.cached_youtube_streams(tid, &url_str) {
                self.yt_session
                    .insert_resolved(tid, url_str, streams.clone());
                self.play_resolved_youtube_track(tid, row_idx, record_history, track, &streams);
                return true;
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
            return true;
        }
        false
    }

    /// Rewrites `track.path` if it is a cached YouTube stream ready for `rb-audio` gapless preloading;
    /// returns `false` when the track requires deferred `play_next` handoff (MPV video or unresolved YouTube).
    pub(crate) fn prepare_next_track_for_audio_queue(&self, track: &mut Track) -> bool {
        let url_str = track.path.to_string_lossy().into_owned();
        let is_yt = is_youtube_url(&url_str);
        let is_vid = !track.is_stream() && rb_library::metadata::is_video_file(&track.path);
        if self.mpv.is_available() && (is_yt || is_vid) {
            return false;
        }
        if is_yt {
            if let Some(streams) = self.cached_youtube_streams(track.id, &url_str) {
                track.path = PathBuf::from(streams.audio_url);
            } else {
                return false;
            }
        }
        true
    }
}

