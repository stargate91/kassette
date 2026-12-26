use crate::lastfm::{
    LastfmConfig, LastfmCredentials, LastfmError, ScrobblePayload, BatchScrobbleReport,
    extract_scrobble_meta, scrobble_batch,
};
use rb_core::{PlaybackState, Track};
use rb_library::{LibraryDb, LibraryError, PendingScrobble};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tracing::warn;

const MIN_SCROBBLE_DURATION_MS: u64 = 30_000;
const MAX_SCROBBLE_WAIT_MS: u64 = 240_000;
const MIN_RADIO_SEGMENT_MS: u64 = 30_000;
pub const FOURTEEN_DAYS_SECS: i64 = 14 * 24 * 60 * 60;

#[derive(Debug, Clone)]
pub struct ActiveScrobbleSession {
    pub payload: ScrobblePayload,
    pub started_unix: i64,
    pub listened_ms: u64,
    pub duration_ms: u64,
    pub threshold_ms: u64,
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

        if !rules.enabled || path_ignored {
            self.active = None;
            return ScrobbleTransition {
                finalized,
                now_playing: None,
            };
        }
        let is_stream = track.is_stream();
        if is_stream && !rules.scrobble_radio {
            self.active = None;
            return ScrobbleTransition {
                finalized,
                now_playing: None,
            };
        }
        let Some(payload) = extract_scrobble_meta(track) else {
            self.active = None;
            return ScrobbleTransition {
                finalized,
                now_playing: None,
            };
        };

        let dur_ms = track.effective_duration_ms();
        let now_playing = rules.send_now_playing.then(|| payload.clone());
        let Some(threshold_ms) = compute_threshold_ms(dur_ms, rules.threshold_pct, is_stream) else {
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
            is_stream,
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

        if !rules.enabled || !rules.scrobble_radio || path_ignored {
            self.active = None;
            return ScrobbleTransition {
                finalized,
                now_playing: None,
            };
        }
        let Some(payload) = extract_scrobble_meta(track) else {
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
            is_stream: true,
            scrobbled: false,
        });
        ScrobbleTransition {
            finalized,
            now_playing,
        }
    }

    pub fn tick(
        &mut self,
        state: PlaybackState,
        abx_active: bool,
        cfg: &LastfmConfig,
    ) -> Option<PendingScrobble> {
        self.tick_enabled(state, abx_active, cfg.enabled)
    }

    pub fn tick_enabled(
        &mut self,
        state: PlaybackState,
        abx_active: bool,
        enabled: bool,
    ) -> Option<PendingScrobble> {
        let now = Instant::now();
        let dt_ms = self
            .last_tick
            .replace(now)
            .map(|prev| now.saturating_duration_since(prev).as_millis() as u64)
            .unwrap_or(0)
            .min(1000);

        if state != PlaybackState::Playing || abx_active || !enabled {
            return None;
        }
        let sess = self.active.as_mut()?;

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

pub fn backoff_secs(attempts: u32) -> u64 {
    match attempts {
        0 => 0,
        1 => 15,
        2 => 30,
        3 => 60,
        4 => 180,
        5 => 300,
        _ => 900,
    }
}

#[derive(Debug, Clone, Default)]
pub struct ScrobbleWorkerState {
    pub auth_invalid: bool,
    pub last_scrobbled: Option<String>,
    pub last_error: Option<String>,
}

/// Abstraction over scrobble queue persistence so callers can route writes through a FIFO writer.
pub trait ScrobbleStore {
    fn load_pending_scrobbles(&self, limit: usize) -> Result<Vec<PendingScrobble>, LibraryError>;
    fn pending_scrobble_count(&self) -> Result<usize, LibraryError>;
    fn delete_scrobbles(&mut self, ids: &[i64]) -> Result<(), LibraryError>;
    fn mark_scrobbles_failed(
        &mut self,
        ids: &[i64],
        err: &str,
        now_unix: i64,
    ) -> Result<(), LibraryError>;
}

impl ScrobbleStore for LibraryDb {
    fn load_pending_scrobbles(&self, limit: usize) -> Result<Vec<PendingScrobble>, LibraryError> {
        LibraryDb::load_pending_scrobbles(self, limit)
    }

    fn pending_scrobble_count(&self) -> Result<usize, LibraryError> {
        LibraryDb::pending_scrobble_count(self)
    }

    fn delete_scrobbles(&mut self, ids: &[i64]) -> Result<(), LibraryError> {
        LibraryDb::delete_scrobbles(self, ids)
    }

    fn mark_scrobbles_failed(
        &mut self,
        ids: &[i64],
        err: &str,
        now_unix: i64,
    ) -> Result<(), LibraryError> {
        LibraryDb::mark_scrobbles_failed(self, ids, err, now_unix)
    }
}

/// Flushes queued offline scrobbles against Last.fm, pruning items older than 14 days
/// and returning a retry delay when more batches or transient retries remain.
pub fn flush_pending_scrobbles(
    db: &mut LibraryDb,
    cfg: &LastfmConfig,
    state: &mut ScrobbleWorkerState,
) -> Option<Duration> {
    flush_pending_scrobbles_with(db, cfg, now_unix_secs(), state, scrobble_batch)
}

pub fn flush_pending_scrobbles_with_store<S: ScrobbleStore>(
    db: &mut S,
    cfg: &LastfmConfig,
    state: &mut ScrobbleWorkerState,
) -> Option<Duration> {
    flush_pending_scrobbles_with(db, cfg, now_unix_secs(), state, scrobble_batch)
}

pub fn flush_pending_scrobbles_with<S: ScrobbleStore>(
    db: &mut S,
    cfg: &LastfmConfig,
    now_unix: i64,
    state: &mut ScrobbleWorkerState,
    send_batch: impl FnOnce(&LastfmCredentials, &[PendingScrobble]) -> Result<BatchScrobbleReport, LastfmError>,
) -> Option<Duration> {
    if !cfg.enabled || state.auth_invalid {
        return None;
    }
    let creds = cfg.resolve_session()?;

    let rows = match db.load_pending_scrobbles(50) {
        Ok(r) => r,
        Err(e) => {
            warn!("Failed to read pending scrobbles: {e}");
            state.last_error = Some(e.to_string());
            return Some(Duration::from_secs(30));
        }
    };
    if rows.is_empty() {
        return None;
    }

    // Prune items older than Last.fm's 14-day scrobble acceptance window and defer items still in backoff.
    let mut expired_ids = Vec::new();
    let mut ready_rows = Vec::new();
    let mut min_backoff_secs: Option<u64> = None;
    for item in rows {
        if now_unix.saturating_sub(item.timestamp_unix) > FOURTEEN_DAYS_SECS {
            expired_ids.push(item.id);
        } else if item.attempts > 0
            && let Some(last) = item.last_attempt_unix
        {
            let wait_until = last.saturating_add(backoff_secs(item.attempts) as i64);
            if now_unix < wait_until {
                let rem = (wait_until - now_unix) as u64;
                min_backoff_secs = Some(min_backoff_secs.map_or(rem, |m| m.min(rem)));
            } else {
                ready_rows.push(item);
            }
        } else {
            ready_rows.push(item);
        }
    }
    if !expired_ids.is_empty()
        && let Err(e) = db.delete_scrobbles(&expired_ids)
    {
        warn!("Failed to delete expired scrobbles: {e}");
    }
    if ready_rows.is_empty() {
        return min_backoff_secs.map(|s| Duration::from_secs(s.max(1)));
    }

    let ids: Vec<i64> = ready_rows.iter().map(|r| r.id).collect();
    let max_attempts = ready_rows.iter().map(|r| r.attempts).max().unwrap_or(0);

    match send_batch(&creds, &ready_rows) {
        Ok(report) => {
            if let Some(last_lbl) = report.accepted_labels.last() {
                state.last_scrobbled = Some(last_lbl.clone());
            }
            state.last_error = None;
            let mut to_delete = report.accepted_ids;
            to_delete.extend(report.ignored_ids);
            if !to_delete.is_empty()
                && let Err(e) = db.delete_scrobbles(&to_delete)
            {
                warn!("Failed to remove sent scrobbles from DB: {e}");
            }
            let remaining = match db.pending_scrobble_count() {
                Ok(n) => n,
                Err(e) => {
                    warn!("Failed to count remaining pending scrobbles: {e}");
                    0
                }
            };
            (remaining > 0).then(|| Duration::from_secs(1))
        }
        Err(LastfmError::AuthInvalid(msg)) => {
            warn!("Last.fm auth invalid during scrobble batch: {msg}");
            state.auth_invalid = true;
            state.last_error = Some(msg);
            None
        }
        Err(LastfmError::Rejected(msg)) => {
            warn!("Last.fm permanently rejected batch ({}): {msg}", ids.len());
            state.last_error = Some(msg);
            if let Err(e) = db.delete_scrobbles(&ids) {
                warn!("Failed to delete rejected scrobbles: {e}");
            }
            None
        }
        Err(LastfmError::Transient(msg)) => {
            warn!("Last.fm temporary scrobble failure: {msg}");
            state.last_error = Some(msg.clone());
            if let Err(e) = db.mark_scrobbles_failed(&ids, &msg, now_unix) {
                warn!("Failed to update scrobble retry count: {e}");
            }
            Some(Duration::from_secs(backoff_secs(max_attempts + 1)))
        }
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

    fn connected_cfg() -> LastfmConfig {
        LastfmConfig {
            enabled: true,
            username: Some("tester".into()),
            session_key: Some("sess-key".into()),
            custom_api_key: "api-key".into(),
            custom_api_secret: "api-secret".into(),
            ..Default::default()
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

        let t = make_test_track(1, 200_000, "Burial; Four Tet", "Moth", false);
        let tr = tracker.on_track_started(&t, &cfg);
        let np = tr.now_playing.expect("NowPlaying emitted");
        assert_eq!(np.artist, "Burial");
        assert_eq!(np.track, "Moth");
        assert!(tr.finalized.is_none());

        tracker.active.as_mut().unwrap().listened_ms = 99_500;
        assert!(tracker.tick(PlaybackState::Paused, false, &cfg).is_none());
        assert!(tracker.tick(PlaybackState::Playing, true, &cfg).is_none());

        tracker.active.as_mut().unwrap().listened_ms = 100_000;
        let scrobbled = tracker.tick(PlaybackState::Playing, false, &cfg).expect("scrobbled");
        assert_eq!(scrobbled.artist, "Burial");
        assert_eq!(scrobbled.track, "Moth");

        assert!(tracker.tick(PlaybackState::Playing, false, &cfg).is_none());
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

    #[test]
    fn flush_prunes_expired_handles_transient_retry_and_auth_invalid() {
        let mut db = LibraryDb::open_in_memory().unwrap();
        let cfg = connected_cfg();
        let now = 2_000_000_000_i64;

        let expired = PendingScrobble {
            id: 0,
            artist: "Old".into(),
            track: "Expired".into(),
            album: None,
            track_number: None,
            duration_secs: Some(180),
            mbid: None,
            timestamp_unix: now - FOURTEEN_DAYS_SECS - 10,
            attempts: 0,
            last_error: None,
            last_attempt_unix: None,
        };
        let fresh = PendingScrobble {
            timestamp_unix: now - 60,
            artist: "Burial".into(),
            track: "Archangel".into(),
            ..expired.clone()
        };
        db.enqueue_scrobble(&expired).unwrap();
        db.enqueue_scrobble(&fresh).unwrap();

        let mut st = ScrobbleWorkerState::default();
        let retry = flush_pending_scrobbles_with(&mut db, &cfg, now, &mut st, |_, items| {
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].track, "Archangel");
            Err(LastfmError::Transient("HTTP 503".into()))
        });
        assert_eq!(retry, Some(Duration::from_secs(backoff_secs(1))));
        assert_eq!(st.last_error.as_deref(), Some("HTTP 503"));
        assert!(!st.auth_invalid);
        assert_eq!(db.pending_scrobble_count().unwrap(), 1);

        let retry2 = flush_pending_scrobbles_with(
            &mut db,
            &cfg,
            now + backoff_secs(1) as i64,
            &mut st,
            |_, items| {
                assert_eq!(items.len(), 1);
                Ok(BatchScrobbleReport {
                    accepted_ids: vec![items[0].id],
                    accepted_labels: vec!["Burial - Archangel".into()],
                    ..Default::default()
                })
            },
        );
        assert_eq!(retry2, None);
        assert_eq!(st.last_scrobbled.as_deref(), Some("Burial - Archangel"));
        assert_eq!(st.last_error, None);
        assert_eq!(db.pending_scrobble_count().unwrap(), 0);

        db.enqueue_scrobble(&fresh).unwrap();
        let retry3 = flush_pending_scrobbles_with(&mut db, &cfg, now, &mut st, |_, _| {
            Err(LastfmError::AuthInvalid("bad session".into()))
        });
        assert_eq!(retry3, None);
        assert!(st.auth_invalid);
    }
}

