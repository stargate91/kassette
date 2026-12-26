use rb_core::TrackId;
use rb_services::ytdlp::{YtdlpConfig, YtdlpResolvedStreams, find_cached_video_file};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const YOUTUBE_CACHE_TTL_SECS: u64 = 3600;

/// Owns YouTube stream URL cache, resolution generation tokens, and background clip-caching tracking.
#[derive(Default)]
pub(crate) struct YoutubeSessionState {
    resolved: HashMap<TrackId, (String, Instant, YtdlpResolvedStreams)>,
    pending_play: Option<(TrackId, u64)>,
    pending_download_play: Option<(TrackId, u64)>,
    active_cache_ids: HashSet<String>,
    resolve_gen: u64,
}

impl YoutubeSessionState {
    pub(crate) fn cache_dir(db_path: &Path, ytdlp: &YtdlpConfig) -> PathBuf {
        let default_dir = db_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("yt_cache");
        ytdlp.effective_cache_dir(&default_dir)
    }

    pub(crate) fn cached_streams(
        &self,
        tid: TrackId,
        source_url: &str,
        db_path: &Path,
        ytdlp: &YtdlpConfig,
    ) -> Option<YtdlpResolvedStreams> {
        if let Some((_, ts, streams)) = self
            .resolved
            .get(&tid)
            .filter(|(u, _, _)| u == source_url)
        {
            if streams.is_cached_local {
                if Path::new(&streams.audio_url).is_file() {
                    return Some(streams.clone());
                }
            } else if ts.elapsed() < Duration::from_secs(YOUTUBE_CACHE_TTL_SECS) {
                return Some(streams.clone());
            }
        }
        if !ytdlp.effective_cache_limit().is_enabled() {
            return None;
        }
        let disk = find_cached_video_file(&Self::cache_dir(db_path, ytdlp), source_url)?;
        let s = disk.to_string_lossy().into_owned();
        Some(YtdlpResolvedStreams {
            audio_url: s.clone(),
            video_url: Some(s),
            is_cached_local: true,
        })
    }

    pub(crate) fn cached_video_url(&self, tid: TrackId, source_url: &str) -> Option<String> {
        self.resolved
            .get(&tid)
            .filter(|(u, _, _)| u == source_url)
            .and_then(|(_, _, st)| st.video_url.clone())
    }

    pub(crate) fn has_local_cached_audio(&self, tid: TrackId) -> Option<String> {
        self.resolved
            .get(&tid)
            .filter(|(_, _, st)| st.is_cached_local)
            .map(|(_, _, st)| st.audio_url.clone())
            .filter(|p| Path::new(p).is_file())
    }

    pub(crate) fn insert_resolved(
        &mut self,
        tid: TrackId,
        url: String,
        streams: YtdlpResolvedStreams,
    ) {
        self.resolved.insert(tid, (url, Instant::now(), streams));
    }

    pub(crate) fn remove_resolved(&mut self, tid: TrackId) {
        self.resolved.remove(&tid);
    }

    pub(crate) fn clear_local_cache_entries(&mut self) {
        self.resolved.retain(|_, (_, _, s)| !s.is_cached_local);
    }

    pub(crate) fn begin_resolve_play(&mut self, tid: TrackId) -> u64 {
        self.resolve_gen = self.resolve_gen.wrapping_add(1);
        let gen_id = self.resolve_gen;
        self.pending_play = Some((tid, gen_id));
        gen_id
    }

    pub(crate) fn begin_download_play(&mut self, tid: TrackId) -> (TrackId, u64) {
        self.resolve_gen = self.resolve_gen.wrapping_add(1);
        let req = (tid, self.resolve_gen);
        self.pending_download_play = Some(req);
        req
    }

    pub(crate) fn is_pending_play(&self, tid: TrackId, gen_id: u64) -> bool {
        self.pending_play == Some((tid, gen_id))
    }

    #[cfg(test)]
    pub(crate) fn has_pending_play(&self) -> bool {
        self.pending_play.is_some()
    }

    pub(crate) fn clear_pending_play(&mut self) {
        self.pending_play = None;
    }

    pub(crate) fn clear_pending_play_if(&mut self, tid: TrackId, gen_id: u64) {
        if self.pending_play == Some((tid, gen_id)) {
            self.pending_play = None;
        }
    }

    pub(crate) fn clear_pending_download(&mut self) {
        self.pending_download_play = None;
    }

    pub(crate) fn take_pending_download_if(&mut self, req: (TrackId, u64)) -> bool {
        if self.pending_download_play == Some(req) {
            self.pending_download_play = None;
            true
        } else {
            false
        }
    }

    pub(crate) fn try_start_cache_job(&mut self, video_id: String) -> bool {
        self.active_cache_ids.insert(video_id)
    }

    pub(crate) fn finish_cache_job(&mut self, video_id: &str) {
        self.active_cache_ids.remove(video_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_generation_tokens_gate_pending_play_and_download() {
        let mut yt = YoutubeSessionState::default();
        let g1 = yt.begin_resolve_play(TrackId(10));
        let g2 = yt.begin_resolve_play(TrackId(10));
        assert_ne!(g1, g2);
        assert!(!yt.is_pending_play(TrackId(10), g1));
        assert!(yt.is_pending_play(TrackId(10), g2));

        yt.clear_pending_play_if(TrackId(10), g1);
        assert!(yt.has_pending_play());
        yt.clear_pending_play_if(TrackId(10), g2);
        assert!(!yt.has_pending_play());

        let dl = yt.begin_download_play(TrackId(5));
        assert!(!yt.take_pending_download_if((TrackId(5), dl.1 + 1)));
        assert!(yt.take_pending_download_if(dl));
        assert!(!yt.take_pending_download_if(dl));
    }

    #[test]
    fn cache_job_deduplicates_and_local_entries_clear_selectively() {
        let mut yt = YoutubeSessionState::default();
        assert!(yt.try_start_cache_job("abc123".into()));
        assert!(!yt.try_start_cache_job("abc123".into()));
        yt.finish_cache_job("abc123");
        assert!(yt.try_start_cache_job("abc123".into()));

        yt.insert_resolved(
            TrackId(1),
            "https://youtube.com/watch?v=1".into(),
            YtdlpResolvedStreams {
                audio_url: "https://cdn/audio".into(),
                video_url: Some("https://cdn/video".into()),
                is_cached_local: false,
            },
        );
        yt.insert_resolved(
            TrackId(2),
            "https://youtube.com/watch?v=2".into(),
            YtdlpResolvedStreams {
                audio_url: "/tmp/2.mkv".into(),
                video_url: Some("/tmp/2.mkv".into()),
                is_cached_local: true,
            },
        );
        yt.clear_local_cache_entries();
        assert_eq!(
            yt.cached_video_url(TrackId(1), "https://youtube.com/watch?v=1"),
            Some("https://cdn/video".to_string())
        );
        assert_eq!(
            yt.cached_video_url(TrackId(2), "https://youtube.com/watch?v=2"),
            None
        );
    }
}

