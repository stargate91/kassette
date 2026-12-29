pub mod queue;

pub use queue::{
    FOURTEEN_DAYS_SECS, ScrobbleStore, ScrobbleWorkerState, backoff_secs, flush_pending_scrobbles,
    flush_pending_scrobbles_with, flush_pending_scrobbles_with_store,
};

use crate::lastfm::LastfmConfig;
use rb_core::{PlaybackState, TagMap, Track};
use rb_library::PendingScrobble;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const MIN_SCROBBLE_DURATION_MS: u64 = 30_000;
const MAX_SCROBBLE_WAIT_MS: u64 = 240_000;
const MIN_RADIO_SEGMENT_MS: u64 = 30_000;
const MAX_TICK_DELTA_MS: u64 = 5_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScrobblePayload {
    pub artist: String,
    pub track: String,
    pub album: Option<String>,
    pub track_number: Option<u32>,
    pub duration_secs: Option<u32>,
    pub mbid: Option<String>,
}

impl ScrobblePayload {
    pub fn into_pending(self, timestamp_unix: i64) -> PendingScrobble {
        PendingScrobble {
            id: 0,
            artist: self.artist,
            track: self.track,
            album: self.album,
            track_number: self.track_number,
            duration_secs: self.duration_secs,
            mbid: self.mbid,
            timestamp_unix,
            attempts: 0,
            last_error: None,
            last_attempt_unix: None,
        }
    }
}

/// Extracts strictly the **first** `ARTIST` value (never falls back to `ALBUM ARTIST`,
/// never joins multiple artists, and preserves commas within a single artist name).
pub fn extract_primary_artist(track: &Track) -> Option<String> {
    for raw in track.tags.get_all("ARTIST") {
        for part in TagMap::split_multi_value_iter(raw) {
            if !part.is_empty() {
                return Some(part.to_string());
            }
        }
    }
    None
}

/// Builds scrobble metadata for a track. Never emits or falls back to `ALBUM ARTIST`.
pub fn extract_scrobble_meta(track: &Track) -> Option<ScrobblePayload> {
    let artist = extract_primary_artist(track)?;
    let title = track
        .tags
        .get_first("TITLE")
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();

    let album = if track.is_stream() {
        None
    } else {
        track
            .tags
            .get_first("ALBUM")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };

    let track_number = track.tags.get_first("TRACKNUMBER").and_then(|raw| {
        let head = raw.split('/').next().unwrap_or(raw).trim();
        head.parse::<u32>().ok().filter(|&n| n > 0)
    });

    let dur_ms = track.effective_duration_ms();
    let duration_secs = (dur_ms >= 1000).then_some((dur_ms / 1000) as u32);

    let mbid = track
        .tags
        .get_first("MUSICBRAINZ_TRACKID")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    Some(ScrobblePayload {
        artist,
        track: title,
        album,
        track_number,
        duration_secs,
        mbid,
    })
}

#[derive(Debug, Clone)]
pub struct ActiveScrobbleSession {
    pub payload: ScrobblePayload,
    pub started_unix: i64,
    pub listened_ms: u64,
    pub duration_ms: u64,
    pub threshold_ms: u64,
    pub threshold_pct: u8,
    pub is_stream: bool,
    pub scrobbled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScrobbleTransition {
    pub finalized: Option<PendingScrobble>,
    pub now_playing: Option<ScrobblePayload>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ScrobbleRules {
    pub enabled: bool,
    pub send_now_playing: bool,
    pub scrobble_radio: bool,
    pub threshold_pct: u8,
}

#[derive(Default)]
pub struct ScrobbleTracker {
    active: Option<ActiveScrobbleSession>,
    last_tick: Option<Instant>,
}

pub fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn compute_threshold_ms(duration_ms: u64, threshold_pct: u8, is_stream: bool) -> Option<u64> {
    if is_stream {
        return Some(MIN_RADIO_SEGMENT_MS);
    }
    if duration_ms == 0 {
        // Discrete track without duration metadata upfront: fall back to the 4-minute cap
        // until live playback reports the real duration.
        return Some(MAX_SCROBBLE_WAIT_MS);
    }
    if duration_ms < MIN_SCROBBLE_DURATION_MS {
        return None;
    }
    let pct = (threshold_pct.clamp(50, 90)) as u64;
    let raw = (duration_ms.saturating_mul(pct)) / 100;
    Some(raw.clamp(MIN_RADIO_SEGMENT_MS, MAX_SCROBBLE_WAIT_MS))
}

impl ScrobbleTracker {
    pub fn active_summary(&self) -> Option<(&ScrobblePayload, u64, u64, bool)> {
        self.active
            .as_ref()
            .map(|s| (&s.payload, s.listened_ms, s.threshold_ms, s.scrobbled))
    }

    pub fn on_track_started(&mut self, track: &Track, cfg: &LastfmConfig) -> ScrobbleTransition {
        self.on_track_started_rules(
            track,
            ScrobbleRules {
                enabled: cfg.enabled,
                send_now_playing: cfg.send_now_playing,
                scrobble_radio: cfg.scrobble_radio,
                threshold_pct: cfg.threshold_pct,
            },
            cfg.is_path_ignored(&track.path),
        )
    }

    pub fn on_track_started_rules(
        &mut self,
        track: &Track,
        rules: ScrobbleRules,
        path_ignored: bool,
    ) -> ScrobbleTransition {
        let finalized = self.finalize_pending_stream_rules(rules.enabled);
        self.last_tick = Some(Instant::now());

        if !rules.enabled {
            self.active = None;
            return ScrobbleTransition {
                finalized,
                now_playing: None,
            };
        }
        if path_ignored {
            tracing::debug!("Scrobble skipped due to ignored path: {}", track.path.display());
            self.active = None;
            return ScrobbleTransition {
                finalized,
                now_playing: None,
            };
        }
        let dur_ms = track.effective_duration_ms();
        // Finite-duration online clips (e.g. YouTube mixes/videos) act as discrete tracks
        // rather than continuous live radio streams with rotating ICY segments.
        let is_live_radio = track.is_stream() && dur_ms == 0;
        if is_live_radio && !rules.scrobble_radio {
            tracing::debug!("Scrobble skipped for radio stream (scrobble_radio disabled): {}", track.path.display());
            self.active = None;
            return ScrobbleTransition {
                finalized,
                now_playing: None,
            };
        }
        let Some(payload) = extract_scrobble_meta(track) else {
            tracing::debug!(
                "Scrobble skipped due to missing ARTIST/TITLE metadata: {}",
                track.path.display()
            );
            self.active = None;
            return ScrobbleTransition {
                finalized,
                now_playing: None,
            };
        };

        let now_playing = rules.send_now_playing.then(|| payload.clone());
        let Some(threshold_ms) = compute_threshold_ms(dur_ms, rules.threshold_pct, is_live_radio) else {
            tracing::debug!(
                "Scrobble skipped for short track ({dur_ms} ms < {MIN_SCROBBLE_DURATION_MS} ms): {} - {}",
                payload.artist,
                payload.track
            );
            self.active = None;
            return ScrobbleTransition {
                finalized,
                now_playing,
            };
        };

        self.active = Some(ActiveScrobbleSession {
            payload,
            started_unix: now_unix_secs(),
            listened_ms: 0,
            duration_ms: dur_ms,
            threshold_ms,
            threshold_pct: rules.threshold_pct,
            is_stream: is_live_radio,
            scrobbled: false,
        });
        ScrobbleTransition {
            finalized,
            now_playing,
        }
    }

    pub fn on_stream_metadata(&mut self, track: &Track, cfg: &LastfmConfig) -> ScrobbleTransition {
        self.on_stream_metadata_rules(
            track,
            ScrobbleRules {
                enabled: cfg.enabled,
                send_now_playing: cfg.send_now_playing,
                scrobble_radio: cfg.scrobble_radio,
                threshold_pct: cfg.threshold_pct,
            },
            cfg.is_path_ignored(&track.path),
        )
    }

    pub fn on_stream_metadata_rules(
        &mut self,
        track: &Track,
        rules: ScrobbleRules,
        path_ignored: bool,
    ) -> ScrobbleTransition {
        let finalized = self.finalize_pending_stream_rules(rules.enabled);
        self.last_tick = Some(Instant::now());

        if !rules.enabled || !rules.scrobble_radio {
            self.active = None;
            return ScrobbleTransition {
                finalized,
                now_playing: None,
            };
        }
        if path_ignored {
            tracing::debug!("Stream metadata scrobble skipped due to ignored path: {}", track.path.display());
            self.active = None;
            return ScrobbleTransition {
                finalized,
                now_playing: None,
            };
        }
        let Some(payload) = extract_scrobble_meta(track) else {
            tracing::debug!("Stream metadata scrobble skipped (missing ARTIST/TITLE): {}", track.path.display());
            self.active = None;
            return ScrobbleTransition {
                finalized,
                now_playing: None,
            };
        };

        let now_playing = rules.send_now_playing.then(|| payload.clone());
        self.active = Some(ActiveScrobbleSession {
            payload,
            started_unix: now_unix_secs(),
            listened_ms: 0,
            duration_ms: 0,
            threshold_ms: MIN_RADIO_SEGMENT_MS,
            threshold_pct: rules.threshold_pct,
            is_stream: true,
            scrobbled: false,
        });
        ScrobbleTransition {
            finalized,
            now_playing,
        }
    }

    pub fn tick(&mut self, state: PlaybackState, cfg: &LastfmConfig) -> Option<PendingScrobble> {
        self.tick_with_duration(state, cfg, 0)
    }

    pub fn tick_with_duration(
        &mut self,
        state: PlaybackState,
        cfg: &LastfmConfig,
        live_duration_ms: u64,
    ) -> Option<PendingScrobble> {
        self.tick_enabled_with_duration(state, cfg.enabled, live_duration_ms)
    }

    pub fn tick_enabled(
        &mut self,
        state: PlaybackState,
        enabled: bool,
    ) -> Option<PendingScrobble> {
        self.tick_enabled_with_duration(state, enabled, 0)
    }

    pub fn tick_enabled_with_duration(
        &mut self,
        state: PlaybackState,
        enabled: bool,
        live_duration_ms: u64,
    ) -> Option<PendingScrobble> {
        let now = Instant::now();
        let dt_ms = self
            .last_tick
            .replace(now)
            .map(|prev| now.saturating_duration_since(prev).as_millis() as u64)
            .unwrap_or(0)
            .min(MAX_TICK_DELTA_MS);

        if state != PlaybackState::Playing || !enabled {
            return None;
        }
        let Some(sess) = self.active.as_mut() else {
            return None;
        };

        if !sess.is_stream && !sess.scrobbled && sess.duration_ms == 0 && live_duration_ms > 0 {
            if let Some(refined_threshold) =
                compute_threshold_ms(live_duration_ms, sess.threshold_pct, false)
            {
                sess.duration_ms = live_duration_ms;
                sess.threshold_ms = refined_threshold;
                if sess.payload.duration_secs.is_none() && live_duration_ms >= 1000 {
                    sess.payload.duration_secs = Some((live_duration_ms / 1000) as u32);
                }
            } else {
                // Live decoder discovered this track is actually shorter than 30s.
                self.active = None;
                return None;
            }
        }

        sess.listened_ms = sess.listened_ms.saturating_add(dt_ms);
        if sess.scrobbled || sess.listened_ms < sess.threshold_ms {
            return None;
        }

        if !sess.is_stream {
            sess.scrobbled = true;
            let mut p = sess.payload.clone().into_pending(sess.started_unix);
            if p.duration_secs.is_none() && sess.duration_ms >= 1000 {
                p.duration_secs = Some((sess.duration_ms / 1000) as u32);
            }
            return Some(p);
        }
        None
    }

    pub fn on_stop_or_clear(&mut self, cfg: &LastfmConfig) -> Option<PendingScrobble> {
        self.on_stop_or_clear_enabled(cfg.enabled)
    }

    pub fn on_stop_or_clear_enabled(&mut self, enabled: bool) -> Option<PendingScrobble> {
        let finalized = self.finalize_pending_stream_rules(enabled);
        self.active = None;
        self.last_tick = None;
        finalized
    }

    fn finalize_pending_stream_rules(&mut self, enabled: bool) -> Option<PendingScrobble> {
        let sess = self.active.take()?;
        if !enabled || sess.scrobbled {
            return None;
        }
        if sess.listened_ms >= sess.threshold_ms {
            let mut p = sess.payload.into_pending(sess.started_unix);
            if sess.is_stream {
                p.duration_secs = Some((sess.listened_ms / 1000).max(30) as u32);
            }
            return Some(p);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn extract_scrobble_meta_uses_only_first_artist_and_never_album_artist() {
        let mut t = make_test_track(1, 215_000, "Four Tet; Burial; Thom Yorke", "Nova", false);
        t.tags.set_single("ALBUM", "Compilation Vol. 1");
        t.tags.set_single("TRACKNUMBER", "02/10");

        let meta = extract_scrobble_meta(&t).expect("valid scrobble meta");
        assert_eq!(meta.artist, "Four Tet");
        assert_eq!(meta.track, "Nova");
        assert_eq!(meta.album.as_deref(), Some("Compilation Vol. 1"));
        assert_eq!(meta.track_number, Some(2));
        assert_eq!(meta.duration_secs, Some(215));

        let mut t_comma = make_test_track(2, 215_000, "", "See You Again", false);
        t_comma.tags.add("ARTIST", "Tyler, The Creator");
        t_comma.tags.add("ARTIST", "Kali Uchis");
        let meta_comma = extract_scrobble_meta(&t_comma).unwrap();
        assert_eq!(meta_comma.artist, "Tyler, The Creator");

        let t_no_artist = make_test_track(3, 215_000, "", "Orphan Track", false);
        assert!(extract_scrobble_meta(&t_no_artist).is_none());
    }

    #[test]
    fn compute_threshold_enforces_30s_min_and_4min_cap() {
        assert_eq!(compute_threshold_ms(29_999, 50, false), None);
        assert_eq!(compute_threshold_ms(40_000, 50, false), Some(30_000));
        assert_eq!(compute_threshold_ms(200_000, 50, false), Some(100_000));
        assert_eq!(compute_threshold_ms(600_000, 50, false), Some(240_000));
        assert_eq!(compute_threshold_ms(3_600_000, 90, false), Some(240_000));
        assert_eq!(compute_threshold_ms(200_000, 80, false), Some(160_000));
        assert_eq!(compute_threshold_ms(0, 50, false), Some(240_000));
        assert_eq!(compute_threshold_ms(0, 50, true), Some(30_000));
    }

    #[test]
    fn long_finite_youtube_mix_and_unknown_duration_local_scrobble_properly() {
        let mut tracker = ScrobbleTracker::default();
        let cfg = LastfmConfig {
            scrobble_radio: false,
            ..Default::default()
        };

        // 1-hour YouTube DJ mix (http path, finite duration): must scrobble after 4m even with
        // scrobble_radio=false, preserve full duration_secs, and never double-scrobble.
        let yt_mix = make_test_track(10, 3_600_000, "DJ Mix", "60m Session", true);
        let tr = tracker.on_track_started(&yt_mix, &cfg);
        assert!(tr.now_playing.is_some());
        let (_, _, threshold, _) = tracker.active_summary().unwrap();
        assert_eq!(threshold, 240_000);
        assert!(!tracker.active.as_ref().unwrap().is_stream);

        tracker.active.as_mut().unwrap().listened_ms = 240_000;
        let scrob = tracker
            .tick_with_duration(PlaybackState::Playing, &cfg, 3_600_000)
            .expect("long YouTube mix scrobbles live at 4m");
        assert_eq!(scrob.duration_secs, Some(3600));
        assert!(
            tracker
                .tick_with_duration(PlaybackState::Playing, &cfg, 3_600_000)
                .is_none()
        );
        assert!(tracker.on_stop_or_clear(&cfg).is_none());

        // Local track with missing metadata duration (0 ms) defaults to 4m, then refines when
        // live playback reports true duration (e.g., 120s -> 60s threshold).
        let unprobed = make_test_track(11, 0, "Artist", "Unknown Header", false);
        let _ = tracker.on_track_started(&unprobed, &cfg);
        assert_eq!(tracker.active_summary().unwrap().2, 240_000);
        tracker.active.as_mut().unwrap().listened_ms = 60_000;
        let refined = tracker
            .tick_with_duration(PlaybackState::Playing, &cfg, 120_000)
            .expect("refined 120s track scrobbles at 60s");
        assert_eq!(refined.duration_secs, Some(120));

        // If live playback reveals track is actually <30s, session cancels without scrobbling.
        let unprobed_short = make_test_track(12, 0, "Artist", "Short Jingle", false);
        let _ = tracker.on_track_started(&unprobed_short, &cfg);
        assert!(
            tracker
                .tick_with_duration(PlaybackState::Playing, &cfg, 18_000)
                .is_none()
        );
        assert!(tracker.active_summary().is_none());
    }

    #[test]
    fn tracker_ignores_paused_and_only_scrobbles_once() {
        let mut tracker = ScrobbleTracker::default();
        let cfg = LastfmConfig::default();

        let t = make_test_track(1, 200_000, "Burial; Four Tet", "Moth", false);
        let tr = tracker.on_track_started(&t, &cfg);
        let np = tr.now_playing.expect("NowPlaying emitted");
        assert_eq!(np.artist, "Burial");
        assert_eq!(np.track, "Moth");
        assert!(tr.finalized.is_none());

        tracker.active.as_mut().unwrap().listened_ms = 99_500;
        assert!(tracker.tick(PlaybackState::Paused, &cfg).is_none());

        tracker.active.as_mut().unwrap().listened_ms = 100_000;
        let scrobbled = tracker.tick(PlaybackState::Playing, &cfg).expect("scrobbled");
        assert_eq!(scrobbled.artist, "Burial");
        assert_eq!(scrobbled.track, "Moth");

        assert!(tracker.tick(PlaybackState::Playing, &cfg).is_none());
    }

    #[test]
    fn tracker_finalizes_radio_icy_segment_on_next_metadata() {
        let mut tracker = ScrobbleTracker::default();
        let cfg = LastfmConfig::default();

        let mut stream = make_test_track(9, 0, "Artist A", "Track One", true);
        let t1 = tracker.on_stream_metadata(&stream, &cfg);
        assert!(t1.now_playing.is_some());
        assert!(t1.finalized.is_none());

        tracker.active.as_mut().unwrap().listened_ms = 35_000;
        stream.tags.set_single("ARTIST", "Artist B");
        stream.tags.set_single("TITLE", "Track Two");
        let t2 = tracker.on_stream_metadata(&stream, &cfg);

        let fin = t2.finalized.expect("radio finalized");
        assert_eq!(fin.artist, "Artist A");
        assert_eq!(fin.track, "Track One");
        assert_eq!(fin.duration_secs, Some(35));

        let np2 = t2.now_playing.expect("second radio NowPlaying");
        assert_eq!(np2.artist, "Artist B");
        assert_eq!(np2.track, "Track Two");
    }
}

