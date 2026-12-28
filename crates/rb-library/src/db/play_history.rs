use super::LibraryDb;
use super::clean_opt;
use super::entity_links::{
    TrackEntityLink, resolve_play_entity_ids, track_entity_link_from_row,
};
use crate::{LibraryError, new_event_uid, now_unix_secs};
use rb_core::TrackId;
use rusqlite::{OptionalExtension, params};

/// Sync status values for `play_history.sync_state`.
pub const PLAY_SYNC_PENDING: i32 = 0;
pub const PLAY_SYNC_SYNCED: i32 = 1;

/// Outcome classifications stored in `play_history.outcome`.
pub const PLAY_OUTCOME_COMPLETED: &str = "completed";
pub const PLAY_OUTCOME_PARTIAL: &str = "partial";
pub const PLAY_OUTCOME_SKIPPED: &str = "skipped";

/// Event payload recorded into the persistent `play_history` table (and optionally `tracks.play_count`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayHistoryRecord {
    pub event_uid: Option<String>,
    pub track_id: Option<TrackId>,
    pub artist: String,
    pub album_artist: Option<String>,
    pub title: String,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub recording_mbid: Option<String>,
    pub release_mbid: Option<String>,
    pub artist_mbids: Option<String>,
    pub isrc: Option<String>,
    pub duration_ms: u64,
    pub listened_ms: u64,
    pub track_duration_ms: u64,
    pub outcome: String,
    pub codec: Option<String>,
    pub sample_rate: Option<u32>,
    pub bit_depth: Option<u8>,
    pub played_at_unix: i64,
    pub source: String,
    pub increment_track: bool,
}

impl Default for PlayHistoryRecord {
    fn default() -> Self {
        Self {
            event_uid: None,
            track_id: None,
            artist: String::new(),
            album_artist: None,
            title: String::new(),
            album: None,
            genre: None,
            recording_mbid: None,
            release_mbid: None,
            artist_mbids: None,
            isrc: None,
            duration_ms: 0,
            listened_ms: 0,
            track_duration_ms: 0,
            outcome: PLAY_OUTCOME_COMPLETED.to_string(),
            codec: None,
            sample_rate: None,
            bit_depth: None,
            played_at_unix: 0,
            source: String::new(),
            increment_track: false,
        }
    }
}

/// Persisted row returned from `play_history`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayHistoryEntry {
    pub id: i64,
    pub event_uid: String,
    pub track_id: Option<TrackId>,
    pub artist: String,
    pub album_artist: Option<String>,
    pub title: String,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub recording_mbid: Option<String>,
    pub release_mbid: Option<String>,
    pub artist_mbids: Option<String>,
    pub isrc: Option<String>,
    pub duration_ms: u64,
    pub listened_ms: u64,
    pub track_duration_ms: u64,
    pub outcome: String,
    pub codec: Option<String>,
    pub sample_rate: Option<u32>,
    pub bit_depth: Option<u8>,
    pub played_at_unix: i64,
    pub source: String,
    pub sync_state: i32,
    pub updated_at_unix: Option<i64>,
    pub deleted_at_unix: Option<i64>,
}

impl LibraryDb {
    pub fn record_play_event(&mut self, event: &PlayHistoryRecord) -> Result<(), LibraryError> {
        fn normalize_outcome(raw: &str) -> Result<&'static str, LibraryError> {
            match raw.trim().to_ascii_lowercase().as_str() {
                PLAY_OUTCOME_PARTIAL => Ok(PLAY_OUTCOME_PARTIAL),
                PLAY_OUTCOME_SKIPPED => Ok(PLAY_OUTCOME_SKIPPED),
                PLAY_OUTCOME_COMPLETED => Ok(PLAY_OUTCOME_COMPLETED),
                other => Err(LibraryError::Validation(format!(
                    "Unsupported play history outcome '{other}'"
                ))),
            }
        }
        let outcome = normalize_outcome(&event.outcome)?;
        let tx = self.conn.transaction()?;
        let linked: Option<TrackEntityLink> = if let Some(tid) = event.track_id {
            tx.query_row(
                "SELECT track_id, canonical_recording_id, canonical_artist_ids,
                        canonical_release_id, matched_by, verified_at_unix
                 FROM track_entity_links WHERE track_id = ?1",
                params![tid.0],
                track_entity_link_from_row,
            )
            .optional()?
        } else {
            None
        };
        let (resolved_rec_mbid, resolved_rel_mbid, resolved_artist_mbids) =
            resolve_play_entity_ids(
                clean_opt(&event.recording_mbid),
                clean_opt(&event.release_mbid),
                clean_opt(&event.artist_mbids),
                linked.as_ref(),
            );
        let explicit_uid = clean_opt(&event.event_uid).map(str::to_string);
        let event_uid = explicit_uid.clone().unwrap_or_else(new_event_uid);
        let updated_at = now_unix_secs().max(event.played_at_unix);
        let listened_ms = if event.listened_ms > 0 {
            event.listened_ms
        } else {
            event.duration_ms
        };
        let track_duration_ms = if event.track_duration_ms > 0 {
            event.track_duration_ms
        } else if event.source.trim().eq_ignore_ascii_case("radio") {
            0
        } else {
            event.duration_ms
        };
        let summary_duration_ms = if event.duration_ms > 0 {
            event.duration_ms
        } else {
            listened_ms
        };
        let inserted = tx.execute(
            "INSERT OR IGNORE INTO play_history (
                event_uid, track_id, artist, album_artist, title, album, genre,
                recording_mbid, release_mbid, artist_mbids, isrc,
                duration_ms, listened_ms, track_duration_ms, outcome, codec, sample_rate, bit_depth,
                played_at_unix, source, sync_state, updated_at_unix, deleted_at_unix
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, NULL)",
            params![
                event_uid,
                event.track_id.map(|t| t.0),
                event.artist.trim(),
                clean_opt(&event.album_artist),
                event.title.trim(),
                clean_opt(&event.album),
                clean_opt(&event.genre),
                resolved_rec_mbid,
                resolved_rel_mbid,
                resolved_artist_mbids,
                clean_opt(&event.isrc),
                summary_duration_ms as i64,
                listened_ms as i64,
                track_duration_ms as i64,
                outcome,
                clean_opt(&event.codec),
                event.sample_rate.map(|v| v as i64),
                event.bit_depth.map(|v| v as i64),
                event.played_at_unix,
                event.source.trim(),
                PLAY_SYNC_PENDING,
                updated_at,
            ],
        )?;
        // When finalizing an active session cleanly (e.g. upgrading initial 'partial' at 50%
        // threshold to final 'completed' with total listened_ms), update the existing event_uid row.
        let mut updated = 0_usize;
        if inserted == 0 {
            if let Some(ref uid) = explicit_uid {
                updated = tx.execute(
                    "UPDATE play_history
                     SET listened_ms = MAX(listened_ms, ?2),
                         outcome = ?3,
                         sync_state = ?4,
                         updated_at_unix = ?5
                     WHERE event_uid = ?1 AND deleted_at_unix IS NULL",
                    params![uid, listened_ms as i64, outcome, PLAY_SYNC_PENDING, updated_at],
                )?;
            }
            if updated == 0 {
                tracing::warn!(
                    "Play history row skipped due to timestamp/identity collision (played_at={}, artist={:?}, title={:?}, uid={:?})",
                    event.played_at_unix,
                    event.artist.trim(),
                    event.title.trim(),
                    explicit_uid
                );
            }
        }
        if event.increment_track
            && inserted > 0
            && let Some(track_id) = event.track_id
        {
            let changed = tx.execute(
                "UPDATE tracks SET play_count = play_count + 1, last_played_unix = ?2 WHERE id = ?1",
                params![track_id.0, event.played_at_unix],
            )?;
            if changed == 0 {
                tracing::warn!(
                    "record_play_event play_count increment matched 0 tracks for track_id={}",
                    track_id.0
                );
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Streams active (non-deleted) `play_history` rows since `since_unix` (inclusive), newest-first.
    pub fn visit_play_history_since(
        &self,
        since_unix: Option<i64>,
        mut visitor: impl FnMut(PlayHistoryEntry),
    ) -> Result<(), LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, event_uid, track_id, artist, album_artist, title, album, genre,
                    recording_mbid, release_mbid, artist_mbids, isrc,
                    duration_ms, listened_ms, track_duration_ms, outcome, codec, sample_rate, bit_depth,
                    played_at_unix, source, sync_state, updated_at_unix, deleted_at_unix
             FROM play_history
             WHERE deleted_at_unix IS NULL AND (?1 IS NULL OR played_at_unix >= ?1)
             ORDER BY played_at_unix DESC, id DESC",
        )?;
        let rows = stmt.query_map(params![since_unix], play_history_entry_from_row)?;
        for row in rows {
            visitor(row?);
        }
        Ok(())
    }

    /// Loads active (non-deleted) `play_history` rows since `since_unix` (inclusive), newest-first.
    pub fn load_active_play_history(
        &self,
        since_unix: Option<i64>,
    ) -> Result<Vec<PlayHistoryEntry>, LibraryError> {
        let mut out = Vec::new();
        self.visit_play_history_since(since_unix, |entry| out.push(entry))?;
        Ok(out)
    }

    /// Soft-deletes (tombstones) a play history entry by `event_uid` and marks it pending sync.
    pub fn soft_delete_play_event(
        &mut self,
        event_uid: &str,
        deleted_at_unix: i64,
    ) -> Result<bool, LibraryError> {
        let changed = self.conn.execute(
            "UPDATE play_history
             SET deleted_at_unix = ?2, updated_at_unix = ?2, sync_state = ?3
             WHERE event_uid = ?1 AND deleted_at_unix IS NULL",
            params![event_uid, deleted_at_unix, PLAY_SYNC_PENDING],
        )?;
        Ok(changed > 0)
    }

    /// Loads unsynchronized `play_history` rows (including soft-deleted tombstones) ordered oldest-first.
    pub fn load_pending_play_history_sync(
        &self,
        limit: usize,
    ) -> Result<Vec<PlayHistoryEntry>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, event_uid, track_id, artist, album_artist, title, album, genre,
                    recording_mbid, release_mbid, artist_mbids, isrc,
                    duration_ms, listened_ms, track_duration_ms, outcome, codec, sample_rate, bit_depth,
                    played_at_unix, source, sync_state, updated_at_unix, deleted_at_unix
             FROM play_history
             WHERE sync_state = ?1
             ORDER BY played_at_unix ASC, id ASC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(
            params![PLAY_SYNC_PENDING, limit.max(1) as i64],
            play_history_entry_from_row,
        )?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Marks the specified `event_uid`s as synchronized (`sync_state = PLAY_SYNC_SYNCED`).
    pub fn mark_play_history_synced(&mut self, event_uids: &[String]) -> Result<usize, LibraryError> {
        if event_uids.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.transaction()?;
        let mut total = 0usize;
        {
            let mut stmt = tx.prepare_cached(
                "UPDATE play_history SET sync_state = ?2 WHERE event_uid = ?1",
            )?;
            for uid in event_uids {
                total += stmt.execute(params![uid, PLAY_SYNC_SYNCED])?;
            }
        }
        tx.commit()?;
        Ok(total)
    }

    pub fn reset_tracks_play_count_batch(&mut self, ids: &[TrackId]) -> Result<(), LibraryError> {
        if ids.is_empty() {
            return Ok(());
        }
        let now = now_unix_secs();
        let tx = self.conn.transaction()?;
        {
            let mut reset_stmt = tx.prepare_cached(
                "UPDATE tracks SET play_count = 0, last_played_unix = NULL WHERE id = ?1",
            )?;
            let mut del_hist_stmt = tx.prepare_cached(
                "UPDATE play_history
                 SET deleted_at_unix = ?2, updated_at_unix = ?2, sync_state = ?3
                 WHERE track_id = ?1 AND deleted_at_unix IS NULL",
            )?;
            for &tid in ids {
                reset_stmt.execute(params![tid.0])?;
                del_hist_stmt.execute(params![tid.0, now, PLAY_SYNC_PENDING])?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}

fn row_u64(r: &rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<u64> {
    let v: i64 = r.get(idx)?;
    u64::try_from(v).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Integer, Box::new(e))
    })
}

fn row_opt_u32(r: &rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<Option<u32>> {
    r.get::<_, Option<i64>>(idx)?
        .map(|v| {
            u32::try_from(v).map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(
                    idx,
                    rusqlite::types::Type::Integer,
                    Box::new(e),
                )
            })
        })
        .transpose()
}

fn row_opt_u8(r: &rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<Option<u8>> {
    r.get::<_, Option<i64>>(idx)?
        .map(|v| {
            u8::try_from(v).map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(
                    idx,
                    rusqlite::types::Type::Integer,
                    Box::new(e),
                )
            })
        })
        .transpose()
}

fn play_history_entry_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<PlayHistoryEntry> {
    Ok(PlayHistoryEntry {
        id: r.get(0)?,
        event_uid: r.get(1)?,
        track_id: r.get::<_, Option<i64>>(2)?.map(TrackId),
        artist: r.get(3)?,
        album_artist: r.get(4)?,
        title: r.get(5)?,
        album: r.get(6)?,
        genre: r.get(7)?,
        recording_mbid: r.get(8)?,
        release_mbid: r.get(9)?,
        artist_mbids: r.get(10)?,
        isrc: r.get(11)?,
        duration_ms: row_u64(r, 12)?,
        listened_ms: row_u64(r, 13)?,
        track_duration_ms: row_u64(r, 14)?,
        outcome: r.get(15)?,
        codec: r.get(16)?,
        sample_rate: row_opt_u32(r, 17)?,
        bit_depth: row_opt_u8(r, 18)?,
        played_at_unix: r.get(19)?,
        source: r.get(20)?,
        sync_state: r.get(21)?,
        updated_at_unix: r.get(22)?,
        deleted_at_unix: r.get(23)?,
    })
}

