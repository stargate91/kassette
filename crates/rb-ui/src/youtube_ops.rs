use crate::SondeApp;
use crate::jobs::{
    spawn_ytdlp_metadata, spawn_ytdlp_metadata_batch, spawn_ytdlp_resolve_streams,
};
use crate::playback_order::mix_seed;
use rb_audio::AudioCommand;
use rb_core::{Track, TrackId};
use rb_services::ytdlp::{YtdlpMediaMode, YtdlpResolvedStreams, YtdlpTrackEntry, is_youtube_url};
use std::path::PathBuf;
use tracing::error;

impl SondeApp {
    pub(crate) fn open_youtube_url_action(
        &mut self,
        url: &str,
        action: crate::modals::OpenLocationAction,
    ) {
        self.open_youtube_urls_action(vec![url.to_string()], action);
    }

    pub(crate) fn open_youtube_urls_action(
        &mut self,
        urls: Vec<String>,
        action: crate::modals::OpenLocationAction,
    ) {
        if urls.is_empty() {
            return;
        }
        if action.is_download() {
            if let Some(dest_dir) = self.ytdlp.effective_download_dir() {
                self.add_youtube_urls_to_playlist_at(urls, action, Some(dest_dir), None, None);
            } else {
                self.modals.pending_url_download = Some((urls, action));
                self.log("Select a YouTube download folder...");
                crate::file_dialogs::spawn_pick_folder(
                    crate::file_dialogs::FileDialogTarget::PickYoutubeDownloadDir,
                    self.bg_tx.clone(),
                );
            }
        } else {
            self.add_youtube_urls_to_playlist_at(urls, action, None, None, None);
        }
    }

    pub(crate) fn add_youtube_url_to_playlist_at(
        &mut self,
        url: &str,
        action: crate::modals::OpenLocationAction,
        download_dir: Option<PathBuf>,
        target_playlist_idx: Option<Option<usize>>,
        insert_at: Option<usize>,
    ) {
        self.active_bg_jobs += 1;
        self.log(format!("Looking up YouTube metadata for {url}..."));
        spawn_ytdlp_metadata(
            self.ytdlp.clone(),
            url.to_string(),
            action,
            download_dir,
            target_playlist_idx,
            insert_at,
            std::sync::Arc::clone(&self.job_progress),
            self.bg_tx.clone(),
        );
    }

    pub(crate) fn add_youtube_urls_to_playlist_at(
        &mut self,
        urls: Vec<String>,
        action: crate::modals::OpenLocationAction,
        download_dir: Option<PathBuf>,
        target_playlist_idx: Option<Option<usize>>,
        insert_at: Option<usize>,
    ) {
        if urls.len() == 1 {
            self.add_youtube_url_to_playlist_at(
                &urls[0],
                action,
                download_dir,
                target_playlist_idx,
                insert_at,
            );
            return;
        }
        self.active_bg_jobs += 1;
        self.log(format!(
            "Looking up YouTube metadata sequentially for {} URL(s)...",
            urls.len()
        ));
        spawn_ytdlp_metadata_batch(
            self.ytdlp.clone(),
            urls,
            action,
            download_dir,
            target_playlist_idx,
            insert_at,
            std::sync::Arc::clone(&self.shutdown_flag),
            std::sync::Arc::clone(&self.job_progress),
            self.bg_tx.clone(),
        );
    }

    pub(crate) fn start_youtube_clip_downloads(
        &mut self,
        tids: &[TrackId],
        dest_dir: PathBuf,
        in_library: bool,
        want_play_first: bool,
    ) {
        let tracks: Vec<Track> = tids
            .iter()
            .filter_map(|tid| self.get_track(*tid).cloned())
            .filter(|t| {
                !self.yt_session.is_downloading(t.id)
                    && is_youtube_url(&t.path.to_string_lossy())
            })
            .collect();
        if want_play_first
            && let Some(target) = tracks
                .first()
                .map(|t| t.id)
                .or_else(|| tids.first().copied().filter(|id| self.yt_session.is_downloading(*id)))
        {
            self.yt_session.begin_download_play(target);
        }
        if tracks.is_empty() {
            return;
        }
        let Some(writer) = self.db.clone_writer() else {
            tracing::warn!("Skipping YouTube clip download: DB writer unavailable");
            self.log("Download skipped: DB writer unavailable.");
            return;
        };
        self.yt_session
            .mark_downloading(tracks.iter().map(|t| t.id));
        self.active_bg_jobs += 1;
        self.log(format!(
            "Downloading {} YouTube clip(s) to {}...",
            tracks.len(),
            dest_dir.display()
        ));
        crate::jobs::spawn_save_youtube_clips(
            self.ytdlp.clone(),
            self.mpv.is_available(),
            writer,
            tracks,
            dest_dir,
            in_library,
            std::sync::Arc::clone(&self.shutdown_flag),
            std::sync::Arc::clone(&self.job_progress),
            self.bg_tx.clone(),
        );
    }

    pub(crate) fn upsert_ytdlp_entry(&mut self, entry: &YtdlpTrackEntry) -> Result<TrackId, String> {
        let path = PathBuf::from(&entry.url);
        if let Some(&tid) = self.catalog.path_index.get(&path) {
            return Ok(tid);
        }
        let mut track = Track::new_stream(path, Some(&entry.title));
        track.tags.set_single("YOUTUBE_URL", &entry.url);
        if !entry.artist.trim().is_empty() {
            track.tags.set_single("ARTIST", entry.artist.trim());
        }
        track.audio.duration_ms = entry.duration_ms;
        track.audio.codec = "YOUTUBE".to_string();
        let trk_clone = track.clone();
        match self.write_db_sync(move |db| db.upsert_single_track(&trk_clone)) {
            Ok(tid) => {
                track.id = tid;
                self.catalog.upsert_track(track, true);
                Ok(tid)
            }
            Err(e) => {
                let msg = format!("Failed saving YouTube entry '{}': {e}", entry.url);
                error!("{msg}");
                Err(msg)
            }
        }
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
            error!("libmpv play failed: {e}");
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

