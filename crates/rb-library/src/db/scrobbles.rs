use super::LibraryDb;
use crate::LibraryError;
use rusqlite::params;

/// Offline-queued Last.fm scrobble entry (never includes `album_artist`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingScrobble {
    pub id: i64,
    pub artist: String,
    pub track: String,
    pub album: Option<String>,
    pub track_number: Option<u32>,
    pub duration_secs: Option<u32>,
    pub mbid: Option<String>,
    pub timestamp_unix: i64,
    pub attempts: u32,
    pub last_error: Option<String>,
    pub last_attempt_unix: Option<i64>,
}

impl LibraryDb {
    fn enqueue_scrobble_in(&self, table: &str, item: &PendingScrobble) -> Result<i64, LibraryError> {
        let sql = format!(
            "INSERT INTO {table} (
                artist, track, album, track_number, duration_secs, mbid, timestamp_unix,
                attempts, last_error, last_attempt_unix
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)"
        );
        self.conn.execute(
            &sql,
            params![
                item.artist,
                item.track,
                item.album,
                item.track_number.map(|n| n as i64),
                item.duration_secs.map(|d| d as i64),
                item.mbid,
                item.timestamp_unix,
                item.attempts as i64,
                item.last_error,
                item.last_attempt_unix,
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    fn load_pending_scrobbles_in(
        &self,
        table: &str,
        limit: usize,
    ) -> Result<Vec<PendingScrobble>, LibraryError> {
        let sql = format!(
            "SELECT id, artist, track, album, track_number, duration_secs, mbid,
                    timestamp_unix, attempts, last_error, last_attempt_unix
             FROM {table}
             ORDER BY timestamp_unix ASC, id ASC
             LIMIT ?1"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![limit.max(1) as i64], |r| {
            Ok(PendingScrobble {
                id: r.get(0)?,
                artist: r.get(1)?,
                track: r.get(2)?,
                album: r.get(3)?,
                track_number: r.get::<_, Option<i64>>(4)?.map(|v| v.max(0) as u32),
                duration_secs: r.get::<_, Option<i64>>(5)?.map(|v| v.max(0) as u32),
                mbid: r.get(6)?,
                timestamp_unix: r.get(7)?,
                attempts: r.get::<_, i64>(8)?.max(0) as u32,
                last_error: r.get(9)?,
                last_attempt_unix: r.get(10)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    fn delete_scrobbles_in(&mut self, table: &str, ids: &[i64]) -> Result<(), LibraryError> {
        if ids.is_empty() {
            return Ok(());
        }
        let sql = format!("DELETE FROM {table} WHERE id = ?1");
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(&sql)?;
            for &id in ids {
                stmt.execute(params![id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    fn mark_scrobbles_failed_in(
        &mut self,
        table: &str,
        ids: &[i64],
        err: &str,
        now_unix: i64,
    ) -> Result<(), LibraryError> {
        if ids.is_empty() {
            return Ok(());
        }
        let sql = format!(
            "UPDATE {table}
             SET attempts = attempts + 1, last_error = ?2, last_attempt_unix = ?3
             WHERE id = ?1"
        );
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(&sql)?;
            for &id in ids {
                stmt.execute(params![id, err, now_unix])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    fn pending_scrobble_count_in(&self, table: &str) -> Result<usize, LibraryError> {
        let sql = format!("SELECT COUNT(*) FROM {table}");
        let count: i64 = self.conn.query_row(&sql, [], |r| r.get(0))?;
        Ok(count.max(0) as usize)
    }

    pub fn enqueue_scrobble(&self, item: &PendingScrobble) -> Result<i64, LibraryError> {
        self.enqueue_scrobble_in("pending_scrobbles", item)
    }

    pub fn load_pending_scrobbles(&self, limit: usize) -> Result<Vec<PendingScrobble>, LibraryError> {
        self.load_pending_scrobbles_in("pending_scrobbles", limit)
    }

    pub fn delete_scrobbles(&mut self, ids: &[i64]) -> Result<(), LibraryError> {
        self.delete_scrobbles_in("pending_scrobbles", ids)
    }

    pub fn mark_scrobbles_failed(
        &mut self,
        ids: &[i64],
        err: &str,
        now_unix: i64,
    ) -> Result<(), LibraryError> {
        self.mark_scrobbles_failed_in("pending_scrobbles", ids, err, now_unix)
    }

    pub fn pending_scrobble_count(&self) -> Result<usize, LibraryError> {
        self.pending_scrobble_count_in("pending_scrobbles")
    }

    pub fn enqueue_lb_scrobble(&self, item: &PendingScrobble) -> Result<i64, LibraryError> {
        self.enqueue_scrobble_in("pending_lb_scrobbles", item)
    }

    pub fn load_pending_lb_scrobbles(
        &self,
        limit: usize,
    ) -> Result<Vec<PendingScrobble>, LibraryError> {
        self.load_pending_scrobbles_in("pending_lb_scrobbles", limit)
    }

    pub fn delete_lb_scrobbles(&mut self, ids: &[i64]) -> Result<(), LibraryError> {
        self.delete_scrobbles_in("pending_lb_scrobbles", ids)
    }

    pub fn mark_lb_scrobbles_failed(
        &mut self,
        ids: &[i64],
        err: &str,
        now_unix: i64,
    ) -> Result<(), LibraryError> {
        self.mark_scrobbles_failed_in("pending_lb_scrobbles", ids, err, now_unix)
    }

    pub fn pending_lb_scrobble_count(&self) -> Result<usize, LibraryError> {
        self.pending_scrobble_count_in("pending_lb_scrobbles")
    }
}

