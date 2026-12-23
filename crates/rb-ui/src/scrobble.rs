use crate::jobs::ScrobbleCmd;
use rb_services::lastfm::{LastfmConfig, ScrobblePayload, extract_scrobble_meta};
use crossbeam_channel::Sender;
use rb_core::{PlaybackState, Track};
use rb_library::PendingScrobble;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tracing::warn;

const MIN_SCROBBLE_DURATION_MS: u64 = 30_000;
const MAX_SCROBBLE_WAIT_MS: u64 = 240_000;
const MIN_RADIO_SEGMENT_MS: u64 = 30_000;

#[derive(Debug, Clone)]
pub(crate) struct ActiveScrobbleSession {
    pub(crate) payload: ScrobblePayload,
    pub(crate) started_unix: i64,
    pub(crate) listened_ms: u64,
    pub(crate) duration_ms: u64,
    pub(crate) threshold_ms: u64,
    pub(crate) is_stream: bool,
    pub(crate) scrobbled: bool,
}

#[derive(Default)]
pub(crate) struct ScrobbleTracker {
    active: Option<ActiveScrobbleSession>,
    last_tick: Option<Instant>,
}

fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub(crate) fn compute_threshold_ms(duration_ms: u64, threshold_pct: u8, is_stream: bool) -> Option<u64> {
    if is_stream {
        return Some(MIN_RADIO_SEGMENT_MS);
    }
    if duration_ms < MIN_SCROBBLE_DURATION_MS {
        return None;
    }
    let pct = (threshold_pct.clamp(50, 90)) as u64;
    let raw = (duration_ms.saturating_mul(pct)) / 100;
    Some(raw.clamp(MIN_RADIO_SEGMENT_MS, MAX_SCROBBLE_WAIT_MS))
}

impl ScrobbleTracker {
    pub(crate) fn active_summary(&self) -> Option<(&ScrobblePayload, u64, u64, bool)> {
        self.active.as_ref().map(|s| {
            (
                &s.payload,
                s.listened_ms,
                s.threshold_ms,
                s.scrobbled,
            )
        })
    }

    pub(crate) fn on_track_started(
        &mut self,
        track: &Track,
        cfg: &LastfmConfig,
        tx: Option<&Sender<ScrobbleCmd>>,
    ) {
        self.finalize_pending_stream(cfg, tx);
        self.last_tick = Some(Instant::now());

        if !cfg.enabled || cfg.is_path_ignored(&track.path) {
            self.active = None;
            return;
        }
        let is_stream = track.is_stream();
        if is_stream && !cfg.scrobble_radio {
            self.active = None;
            return;
        }
        let Some(payload) = extract_scrobble_meta(track) else {
            self.active = None;
            return;
        };

        let dur_ms = track.effective_duration_ms();
        let threshold_ms = match compute_threshold_ms(dur_ms, cfg.threshold_pct, is_stream) {
            Some(t) => t,
            None => {
                // Short track (<30s): send NowPlaying if configured, but never scrobble.
                if cfg.send_now_playing {
                    send_cmd(tx, ScrobbleCmd::NowPlaying(payload));
                }
                self.active = None;
                return;
            }
        };

        if cfg.send_now_playing {
            send_cmd(tx, ScrobbleCmd::NowPlaying(payload.clone()));
        }

        self.active = Some(ActiveScrobbleSession {
            payload,
            started_unix: now_unix_secs(),
            listened_ms: 0,
            duration_ms: dur_ms,
            threshold_ms,
            is_stream,
            scrobbled: false,
        });
    }

    pub(crate) fn on_stream_metadata(
        &mut self,
        track: &Track,
        cfg: &LastfmConfig,
        tx: Option<&Sender<ScrobbleCmd>>,
    ) {
        self.finalize_pending_stream(cfg, tx);
        self.last_tick = Some(Instant::now());

        if !cfg.enabled || !cfg.scrobble_radio || cfg.is_path_ignored(&track.path) {
            self.active = None;
            return;
        }
        let Some(payload) = extract_scrobble_meta(track) else {
            self.active = None;
            return;
        };

        if cfg.send_now_playing {
            send_cmd(tx, ScrobbleCmd::NowPlaying(payload.clone()));
        }

        self.active = Some(ActiveScrobbleSession {
            payload,
            started_unix: now_unix_secs(),
            listened_ms: 0,
            duration_ms: 0,
            threshold_ms: MIN_RADIO_SEGMENT_MS,
            is_stream: true,
            scrobbled: false,
        });
    }

    pub(crate) fn tick(
        &mut self,
        state: PlaybackState,
        abx_active: bool,
        cfg: &LastfmConfig,
        tx: Option<&Sender<ScrobbleCmd>>,
    ) -> Option<PendingScrobble> {
        let now = Instant::now();
        let dt_ms = self
            .last_tick
            .replace(now)
            .map(|prev| now.saturating_duration_since(prev).as_millis() as u64)
            .unwrap_or(0)
            .min(1000);

        if state != PlaybackState::Playing || abx_active || !cfg.enabled {
            return None;
        }
        let sess = self.active.as_mut()?;

        sess.listened_ms = sess.listened_ms.saturating_add(dt_ms);
        if sess.scrobbled || sess.listened_ms < sess.threshold_ms {
            return None;
        }

        // For live ICY streams we enqueue when the next track/stop arrives (or after duration)
        // unless duration is known; however, once threshold is reached we can also mark ready
        // and submit immediately on non-stream tracks (and submit on stream switch for radio).
        if !sess.is_stream {
            sess.scrobbled = true;
            let mut p = sess.payload.clone().into_pending(sess.started_unix);
            if p.duration_secs.is_none() && sess.duration_ms >= 1000 {
                p.duration_secs = Some((sess.duration_ms / 1000) as u32);
            }
            send_cmd(tx, ScrobbleCmd::EnqueueAndFlush(p.clone()));
            return Some(p);
        }
        None
    }

    pub(crate) fn on_stop_or_clear(&mut self, cfg: &LastfmConfig, tx: Option<&Sender<ScrobbleCmd>>) {
        self.finalize_pending_stream(cfg, tx);
        self.active = None;
        self.last_tick = None;
    }

    fn finalize_pending_stream(&mut self, cfg: &LastfmConfig, tx: Option<&Sender<ScrobbleCmd>>) {
        let Some(sess) = self.active.take() else {
            return;
        };
        if !cfg.enabled || sess.scrobbled {
            return;
        }
        if sess.listened_ms >= sess.threshold_ms {
            let mut p = sess.payload.into_pending(sess.started_unix);
            if sess.is_stream {
                p.duration_secs = Some((sess.listened_ms / 1000).max(30) as u32);
            }
            send_cmd(tx, ScrobbleCmd::EnqueueAndFlush(p));
        }
    }
}

fn send_cmd(tx: Option<&Sender<ScrobbleCmd>>, cmd: ScrobbleCmd) {
    if let Some(tx) = tx
        && let Err(e) = tx.send(cmd)
    {
        warn!("Last.fm worker command channel closed: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossbeam_channel::unbounded;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap, TrackId};
    use std::path::PathBuf;

    fn make_test_track(id: i64, dur_ms: u64, artist: &str, title: &str, is_http: bool) -> Track {
        let mut tags = TagMap::new();
        if !artist.is_empty() {
            tags.set_multi("ARTIST", artist);
        }
        tags.set_single("ALBUM ARTIST", "Wrong Album Artist");
        if !title.is_empty() {
            tags.set_single("TITLE", title);
        }
        Track {
            id: TrackId(id),
            path: PathBuf::from(if is_http {
                "http://example.com/radio"
            } else {
                "/music/song.flac"
            }),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 100,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties {
                duration_ms: dur_ms,
                ..Default::default()
            },
            replay_gain: ReplayGainInfo::default(),
            tags,
            rating: None,
            play_count: 0,
            in_library: !is_http,
        }
    }

    #[test]
    fn compute_threshold_enforces_30s_min_and_4min_cap() {
        assert_eq!(compute_threshold_ms(29_999, 50, false), None);
        assert_eq!(compute_threshold_ms(40_000, 50, false), Some(30_000));
        assert_eq!(compute_threshold_ms(200_000, 50, false), Some(100_000));
        assert_eq!(compute_threshold_ms(600_000, 50, false), Some(240_000));
        assert_eq!(compute_threshold_ms(200_000, 80, false), Some(160_000));
        assert_eq!(compute_threshold_ms(0, 50, true), Some(30_000));
    }

    #[test]
    fn tracker_ignores_paused_and_abx_and_only_scrobbles_once() {
        let mut tracker = ScrobbleTracker::default();
        let cfg = LastfmConfig::default();
        let (tx, rx) = unbounded();

        let t = make_test_track(1, 200_000, "Burial; Four Tet", "Moth", false);
        tracker.on_track_started(&t, &cfg, Some(&tx));

        // NowPlaying emitted with only first ARTIST
        match rx.try_recv().unwrap() {
            ScrobbleCmd::NowPlaying(p) => {
                assert_eq!(p.artist, "Burial");
                assert_eq!(p.track, "Moth");
            }
            _ => panic!("expected NowPlaying"),
        }

        // Simulate active listening accumulation directly across paused/ABX/playing ticks
        tracker.active.as_mut().unwrap().listened_ms = 99_500;
        assert!(tracker.tick(PlaybackState::Paused, false, &cfg, Some(&tx)).is_none());
        assert!(tracker.tick(PlaybackState::Playing, true, &cfg, Some(&tx)).is_none());

        tracker.active.as_mut().unwrap().listened_ms = 100_000;
        let scrobbled = tracker.tick(PlaybackState::Playing, false, &cfg, Some(&tx));
        assert!(scrobbled.is_some());
        match rx.try_recv().unwrap() {
            ScrobbleCmd::EnqueueAndFlush(p) => {
                assert_eq!(p.artist, "Burial");
                assert_eq!(p.track, "Moth");
            }
            _ => panic!("expected EnqueueAndFlush"),
        }

        // Second tick does NOT duplicate scrobble
        assert!(tracker.tick(PlaybackState::Playing, false, &cfg, Some(&tx)).is_none());
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn tracker_finalizes_radio_icy_segment_on_next_metadata() {
        let mut tracker = ScrobbleTracker::default();
        let cfg = LastfmConfig::default();
        let (tx, rx) = unbounded();

        let mut stream = make_test_track(9, 0, "Artist A", "Track One", true);
        tracker.on_stream_metadata(&stream, &cfg, Some(&tx));
        assert!(matches!(rx.try_recv().unwrap(), ScrobbleCmd::NowPlaying(_)));

        // Listen 35s -> triggers enqueue when metadata changes
        tracker.active.as_mut().unwrap().listened_ms = 35_000;
        stream.tags.set_single("ARTIST", "Artist B");
        stream.tags.set_single("TITLE", "Track Two");
        tracker.on_stream_metadata(&stream, &cfg, Some(&tx));

        match rx.try_recv().unwrap() {
            ScrobbleCmd::EnqueueAndFlush(p) => {
                assert_eq!(p.artist, "Artist A");
                assert_eq!(p.track, "Track One");
                assert_eq!(p.duration_secs, Some(35));
            }
            _ => panic!("expected radio EnqueueAndFlush"),
        }
        match rx.try_recv().unwrap() {
            ScrobbleCmd::NowPlaying(p) => {
                assert_eq!(p.artist, "Artist B");
                assert_eq!(p.track, "Track Two");
            }
            _ => panic!("expected second radio NowPlaying"),
        }
    }
}
