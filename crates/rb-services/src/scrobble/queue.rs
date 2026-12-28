use super::now_unix_secs;
use crate::lastfm::{
    BatchScrobbleReport, LastfmConfig, LastfmCredentials, LastfmError, scrobble_batch,
};
use rb_library::{LibraryDb, LibraryError, PendingScrobble};
use std::time::Duration;
use tracing::{debug, info, warn};

pub const FOURTEEN_DAYS_SECS: i64 = 14 * 24 * 60 * 60;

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
    let Some(creds) = cfg.resolve_session() else {
        warn!("Last.fm scrobbling enabled without complete API/session credentials; skipping flush");
        return None;
    };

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
    let mut expired_labels = Vec::new();
    let mut ready_rows = Vec::new();
    let mut min_backoff_secs: Option<u64> = None;
    for item in rows {
        if now_unix.saturating_sub(item.timestamp_unix) > FOURTEEN_DAYS_SECS {
            expired_ids.push(item.id);
            if expired_labels.len() < 5 {
                expired_labels.push(format!("{} - {}", item.artist, item.track));
            }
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
    if !expired_ids.is_empty() {
        warn!(
            "Pruning {} expired pending scrobble(s) older than 14 days (e.g. {:?})",
            expired_ids.len(),
            expired_labels
        );
        if let Err(e) = db.delete_scrobbles(&expired_ids) {
            warn!("Failed to delete expired scrobbles: {e}");
        }
    }
    if ready_rows.is_empty() {
        if let Some(secs) = min_backoff_secs {
            debug!("All pending scrobbles deferred by retry backoff (next attempt in {}s)", secs.max(1));
        }
        return min_backoff_secs.map(|s| Duration::from_secs(s.max(1)));
    }

    let ids: Vec<i64> = ready_rows.iter().map(|r| r.id).collect();
    let batch_labels: Vec<String> = ready_rows
        .iter()
        .take(5)
        .map(|r| format!("{} - {}", r.artist, r.track))
        .collect();
    let max_attempts = ready_rows.iter().map(|r| r.attempts).max().unwrap_or(0);

    match send_batch(&creds, &ready_rows) {
        Ok(report) => {
            if let Some(last_lbl) = report.accepted_labels.last() {
                state.last_scrobbled = Some(last_lbl.clone());
            }
            state.last_error = None;
            let accepted_n = report.accepted_ids.len();
            let ignored_n = report.ignored_ids.len();
            let mut to_delete = report.accepted_ids;
            to_delete.extend(report.ignored_ids);
            if !to_delete.is_empty()
                && let Err(e) = db.delete_scrobbles(&to_delete)
            {
                let msg = format!(
                    "Scrobbles were sent to Last.fm but failed deleting from local queue (stopping retry to avoid duplicate scrobbles): {e}"
                );
                warn!("{msg}");
                state.last_error = Some(msg);
                return None;
            }
            let remaining = match db.pending_scrobble_count() {
                Ok(n) => n,
                Err(e) => {
                    let msg = format!("Failed to count remaining pending scrobbles: {e}");
                    warn!("{msg}");
                    state.last_error = Some(msg);
                    return None;
                }
            };
            info!(
                "Last.fm scrobble batch sent: accepted={accepted_n}, ignored={ignored_n}, remaining={remaining}"
            );
            (remaining > 0).then(|| Duration::from_secs(1))
        }
        Err(LastfmError::AuthInvalid(msg)) => {
            warn!("Last.fm auth invalid during scrobble batch: {msg}");
            state.auth_invalid = true;
            state.last_error = Some(msg);
            None
        }
        Err(LastfmError::Rejected(msg)) => {
            warn!(
                "Last.fm permanently rejected scrobble batch ({} item(s), sample={:?}): {msg}",
                ids.len(),
                batch_labels
            );
            state.last_error = Some(msg);
            if let Err(e) = db.delete_scrobbles(&ids) {
                warn!("Failed to delete rejected scrobbles: {e}");
            }
            None
        }
        Err(LastfmError::Transient(msg)) => {
            let next_delay = backoff_secs(max_attempts + 1);
            warn!(
                "Last.fm temporary scrobble failure ({} item(s), attempt={}, retry in {next_delay}s): {msg}",
                ids.len(),
                max_attempts + 1
            );
            state.last_error = Some(msg.clone());
            if let Err(e) = db.mark_scrobbles_failed(&ids, &msg, now_unix) {
                warn!("Failed to update scrobble retry count: {e}");
            }
            Some(Duration::from_secs(next_delay))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

