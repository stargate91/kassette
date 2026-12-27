use rb_core::TrackId;
use rb_services::ytdlp::YtdlpResolvedStreams;
use std::collections::HashMap;
use std::time::{Duration, Instant};

const YOUTUBE_CACHE_TTL_SECS: u64 = 3600;

/// Owns in-memory YouTube stream URL cache (TTL-bounded) and resolution generation tokens.
#[derive(Default)]
pub(crate) struct YoutubeSessionState {
    resolved: HashMap<TrackId, (String, Instant, YtdlpResolvedStreams)>,
    pending_play: Option<(TrackId, u64)>,
    pending_download_play: Option<(TrackId, u64)>,
    resolve_gen: u64,
}

impl YoutubeSessionState {
    pub(crate) fn resolved_streams(
        &self,
        tid: TrackId,
        source_url: &str,
    ) -> Option<YtdlpResolvedStreams> {
        self.resolved
            .get(&tid)
            .filter(|(u, ts, _)| u == source_url && ts.elapsed() < Duration::from_secs(YOUTUBE_CACHE_TTL_SECS))
            .map(|(_, _, streams)| streams.clone())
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
    fn session_stream_cache_stores_and_removes_entries() {
        let mut yt = YoutubeSessionState::default();
        let url = "https://youtube.com/watch?v=1";
        yt.insert_resolved(
            TrackId(1),
            url.into(),
            YtdlpResolvedStreams {
                audio_url: "https://cdn/audio".into(),
                video_url: Some("https://cdn/video".into()),
            },
        );
        assert!(yt.resolved_streams(TrackId(1), url).is_some());
        yt.remove_resolved(TrackId(1));
        assert!(yt.resolved_streams(TrackId(1), url).is_none());
    }
}
