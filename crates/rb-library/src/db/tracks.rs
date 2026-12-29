use super::{LibraryDb, decode_db_path, encode_db_path};
use crate::{LibraryError, now_unix_secs};
use rb_core::{AudioProperties, ReplayGainInfo, TagInterner, TagMap, Track, TrackId};
use rusqlite::{OptionalExtension, params};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

impl LibraryDb {
    pub fn add_root(&self, root: &Path) -> Result<(), LibraryError> {
        let stored = encode_db_path(self.portable_root.as_deref(), root);
        self.conn.execute(
            "INSERT OR IGNORE INTO library_roots (path) VALUES (?1)",
            params![stored],
        )?;
        Ok(())
    }

    pub fn remove_root(&self, root: &Path) -> Result<(), LibraryError> {
        let encoded = encode_db_path(self.portable_root.as_deref(), root);
        self.conn.execute(
            "DELETE FROM library_roots WHERE path = ?1",
            params![encoded],
        )?;
        Ok(())
    }

    pub fn roots(&self) -> Result<Vec<PathBuf>, LibraryError> {
        let mut stmt = self
            .conn
            .prepare("SELECT path FROM library_roots ORDER BY path")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(decode_db_path(self.portable_root.as_deref(), &r?)?);
        }
        Ok(out)
    }

    /// Loads all tracks and their tags into memory for instant UI filtering and sorting.
    pub fn load_all_tracks(&self) -> Result<Vec<Track>, LibraryError> {
        let mut tracks: Vec<Track> = Vec::new();
        let mut id_to_idx: HashMap<i64, usize> = HashMap::new();

        {
            let mut stmt = self.conn.prepare(
                "SELECT id, path, subsong_index, start_ms, end_ms, file_size, modified_unix,
                        sample_rate, channels, bit_depth, bitrate_kbps, duration_ms, codec,
                        rg_track_gain, rg_track_peak, rg_album_gain, rg_album_peak, rating, play_count,
                        added_unix, last_played_unix, in_library, youtube_url
                 FROM tracks ORDER BY path, subsong_index",
            )?;
            let portable = self.portable_root.as_deref();
            let rows = stmt.query_map([], |row| {
                let mut t = track_from_row(row, portable)?;
                let yt_url: Option<String> = row.get(22)?;
                if let Some(u) = yt_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    t.tags.set_single("YOUTUBE_URL", u);
                }
                Ok(t)
            })?;
            for r in rows {
                let t = r?;
                let idx = tracks.len();
                id_to_idx.insert(t.id.0, idx);
                tracks.push(t);
            }
        }

        {
            let mut interner = TagInterner::with_capacity(tracks.len().min(65_536));
            let mut stmt = self
                .conn
                .prepare("SELECT track_id, key, value FROM track_tags")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let tid: i64 = row.get(0)?;
                if let Some(&idx) = id_to_idx.get(&tid) {
                    let key = row.get_ref(1)?.as_str().map_err(rusqlite::Error::from)?;
                    let val = row.get_ref(2)?.as_str().map_err(rusqlite::Error::from)?;
                    if key.eq_ignore_ascii_case("YOUTUBE_URL")
                        && tracks[idx].tags.get_first("YOUTUBE_URL").is_some()
                    {
                        continue;
                    }
                    tracks[idx].tags.add_multi_interned(key, val, &mut interner);
                }
            }
        }

        for t in &mut tracks {
            t.tags.compact();
        }

        Ok(tracks)
    }

    /// Loads only the requested track IDs and their tags without rescanning the full library.
    pub fn load_tracks_by_ids(&self, ids: &[TrackId]) -> Result<Vec<Track>, LibraryError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut tracks: Vec<Track> = Vec::with_capacity(ids.len());
        let mut id_to_idx: HashMap<i64, usize> = HashMap::with_capacity(ids.len());

        for chunk in ids.chunks(500) {
            let placeholders = vec!["?"; chunk.len()].join(",");
            let track_sql = format!(
                "SELECT id, path, subsong_index, start_ms, end_ms, file_size, modified_unix,
                        sample_rate, channels, bit_depth, bitrate_kbps, duration_ms, codec,
                        rg_track_gain, rg_track_peak, rg_album_gain, rg_album_peak, rating, play_count,
                        added_unix, last_played_unix, in_library, youtube_url
                 FROM tracks WHERE id IN ({placeholders})"
            );
            let mut stmt = self.conn.prepare(&track_sql)?;
            let portable = self.portable_root.as_deref();
            let rows = stmt.query_map(
                rusqlite::params_from_iter(chunk.iter().map(|t| t.0)),
                |row| {
                    let mut t = track_from_row(row, portable)?;
                    let yt_url: Option<String> = row.get(22)?;
                    if let Some(u) = yt_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        t.tags.set_single("YOUTUBE_URL", u);
                    }
                    Ok(t)
                },
            )?;
            for r in rows {
                let t = r?;
                let idx = tracks.len();
                id_to_idx.insert(t.id.0, idx);
                tracks.push(t);
            }

            let mut interner = TagInterner::with_capacity(chunk.len() * 4);
            let tag_sql = format!(
                "SELECT track_id, key, value FROM track_tags WHERE track_id IN ({placeholders})"
            );
            let mut tag_stmt = self.conn.prepare(&tag_sql)?;
            let mut tag_rows =
                tag_stmt.query(rusqlite::params_from_iter(chunk.iter().map(|t| t.0)))?;
            while let Some(row) = tag_rows.next()? {
                let tid: i64 = row.get(0)?;
                if let Some(&idx) = id_to_idx.get(&tid) {
                    let key = row.get_ref(1)?.as_str().map_err(rusqlite::Error::from)?;
                    let val = row.get_ref(2)?.as_str().map_err(rusqlite::Error::from)?;
                    if key.eq_ignore_ascii_case("YOUTUBE_URL")
                        && tracks[idx].tags.get_first("YOUTUBE_URL").is_some()
                    {
                        continue;
                    }
                    tracks[idx].tags.add_multi_interned(key, val, &mut interner);
                }
            }
        }

        for t in &mut tracks {
            t.tags.compact();
        }

        Ok(tracks)
    }

    pub fn upsert_single_track(&mut self, track: &Track) -> Result<TrackId, LibraryError> {
        let portable = self.portable_root.clone();
        let tx = self.conn.transaction()?;
        let id = upsert_track_tx(&tx, track, portable.as_deref())?;
        tx.commit()?;
        Ok(id)
    }

    pub fn upsert_tracks_batch(&mut self, tracks: &[Track]) -> Result<Vec<TrackId>, LibraryError> {
        if tracks.is_empty() {
            return Ok(Vec::new());
        }
        let portable = self.portable_root.clone();
        let tx = self.conn.transaction()?;
        let mut ids = Vec::with_capacity(tracks.len());
        for track in tracks {
            ids.push(upsert_track_tx(&tx, track, portable.as_deref())?);
        }
        tx.commit()?;
        Ok(ids)
    }

    pub fn increment_play_count(&self, track_id: TrackId) -> Result<i64, LibraryError> {
        let now = now_unix_secs();
        self.increment_play_count_at(track_id, now)?;
        Ok(now)
    }

    pub fn increment_play_count_at(
        &self,
        track_id: TrackId,
        played_at_unix: i64,
    ) -> Result<(), LibraryError> {
        let changed = self.conn.execute(
            "UPDATE tracks SET play_count = play_count + 1, last_played_unix = ?2 WHERE id = ?1",
            params![track_id.0, played_at_unix],
        )?;
        if changed == 0 {
            return Err(LibraryError::Validation(format!(
                "increment_play_count_at matched 0 rows for track_id={}",
                track_id.0
            )));
        }
        Ok(())
    }

    pub fn set_track_rating(&self, track_id: TrackId, rating: Option<u8>) -> Result<(), LibraryError> {
        let now = now_unix_secs();
        let changed = self.conn.execute(
            "UPDATE tracks SET rating = ?2, rating_updated_unix = ?3 WHERE id = ?1",
            params![track_id.0, rating.map(|r| r as i64), now],
        )?;
        if changed == 0 {
            return Err(LibraryError::Validation(format!(
                "set_track_rating matched 0 rows for track_id={}",
                track_id.0
            )));
        }
        Ok(())
    }

    /// Applies a rating update only when `updated_at_unix` is newer than or equal to the local timestamp.
    pub fn set_track_rating_if_newer(
        &self,
        track_id: TrackId,
        rating: Option<u8>,
        updated_at_unix: i64,
    ) -> Result<bool, LibraryError> {
        let changed = self.conn.execute(
            "UPDATE tracks
             SET rating = ?2, rating_updated_unix = ?3
             WHERE id = ?1 AND (rating_updated_unix IS NULL OR rating_updated_unix <= ?3)",
            params![track_id.0, rating.map(|r| r as i64), updated_at_unix],
        )?;
        Ok(changed > 0)
    }

    /// Returns the last modification timestamp (`rating_updated_unix`) of a track's rating, if known.
    pub fn load_track_rating_updated_unix(
        &self,
        track_id: TrackId,
    ) -> Result<Option<i64>, LibraryError> {
        self.conn
            .query_row(
                "SELECT rating_updated_unix FROM tracks WHERE id = ?1",
                params![track_id.0],
                |r| r.get(0),
            )
            .optional()
            .map(Option::flatten)
            .map_err(Into::into)
    }

    pub fn set_tracks_rating_batch(
        &mut self,
        ids: &[TrackId],
        rating: Option<u8>,
    ) -> Result<(), LibraryError> {
        if ids.is_empty() {
            return Ok(());
        }
        let now = now_unix_secs();
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "UPDATE tracks SET rating = ?2, rating_updated_unix = ?3 WHERE id = ?1",
            )?;
            let mut del_tag =
                tx.prepare_cached("DELETE FROM track_tags WHERE track_id = ?1 AND key = 'RATING'")?;
            let mut ins_tag = tx.prepare_cached(
                "INSERT INTO track_tags (track_id, key, value) VALUES (?1, 'RATING', ?2)",
            )?;
            let val = rating.map(|r| r as i64);
            let tag_str = rating.map(|r| r.to_string());
            let mut missing = 0_usize;
            for &tid in ids {
                if stmt.execute(params![tid.0, val, now])? == 0 {
                    missing += 1;
                }
                del_tag.execute(params![tid.0])?;
                if let Some(ref s) = tag_str {
                    ins_tag.execute(params![tid.0, s])?;
                }
            }
            if missing > 0 {
                return Err(LibraryError::Validation(format!(
                    "set_tracks_rating_batch could not find {missing}/{} track row(s)",
                    ids.len()
                )));
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn update_track_file_stats_batch(
        &mut self,
        updates: &[(TrackId, u64, i64)],
    ) -> Result<(), LibraryError> {
        if updates.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "UPDATE tracks SET file_size = ?2, modified_unix = ?3 WHERE id = ?1",
            )?;
            for &(tid, size, mtime) in updates {
                stmt.execute(params![tid.0, size as i64, mtime])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Reads the stored acoustic fingerprint (e.g. Chromaprint) for a track, if computed.
    pub fn load_track_fingerprint(&self, track_id: TrackId) -> Result<Option<String>, LibraryError> {
        self.conn
            .query_row(
                "SELECT fingerprint FROM tracks WHERE id = ?1",
                params![track_id.0],
                |r| r.get(0),
            )
            .optional()
            .map(Option::flatten)
            .map_err(Into::into)
    }

    /// Persists (or clears) the acoustic fingerprint stored on a `tracks` row.
    pub fn save_track_fingerprint(
        &self,
        track_id: TrackId,
        fingerprint: Option<&str>,
    ) -> Result<(), LibraryError> {
        let cleaned = fingerprint.map(str::trim).filter(|s| !s.is_empty());
        let changed = self.conn.execute(
            "UPDATE tracks SET fingerprint = ?2 WHERE id = ?1",
            params![track_id.0, cleaned],
        )?;
        if changed == 0 {
            return Err(LibraryError::Validation(format!(
                "save_track_fingerprint matched 0 rows for track_id={}",
                track_id.0
            )));
        }
        Ok(())
    }

    pub fn update_track_path(&self, track_id: TrackId, new_path: &Path) -> Result<(), LibraryError> {
        let stored = encode_db_path(self.portable_root.as_deref(), new_path);
        let changed = self.conn.execute(
            "UPDATE tracks SET path = ?1 WHERE id = ?2",
            params![stored, track_id.0],
        )?;
        if changed == 0 {
            return Err(LibraryError::Validation(format!(
                "update_track_path matched 0 rows for track_id={} (new_path={})",
                track_id.0,
                new_path.display()
            )));
        }
        Ok(())
    }

    /// Promotes a saved clip on disk to a permanent library row while preserving `track_id`,
    /// `youtube_url`, user tags, rating, play_count, and playlists.
    pub fn promote_saved_clip(&mut self, track: &Track) -> Result<(), LibraryError> {
        let stored = encode_db_path(self.portable_root.as_deref(), &track.path);
        let youtube_url = track
            .tags
            .get_first("YOUTUBE_URL")
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let tx = self.conn.transaction()?;
        let changed = tx.execute(
            "UPDATE tracks SET
                path = ?2,
                file_size = ?3,
                modified_unix = ?4,
                codec = ?5,
                duration_ms = CASE WHEN ?6 > 0 THEN ?6 ELSE duration_ms END,
                in_library = ?7,
                youtube_url = COALESCE(?8, youtube_url)
             WHERE id = ?1",
            params![
                track.id.0,
                stored,
                track.file_size as i64,
                track.modified_unix_secs,
                track.audio.codec,
                track.audio.duration_ms as i64,
                i32::from(track.in_library),
                youtube_url,
            ],
        )?;
        if changed == 0 {
            return Err(LibraryError::Validation(format!(
                "promote_saved_clip matched 0 rows for track_id={} ({})",
                track.id.0,
                track.path.display()
            )));
        }
        if let Some(url) = youtube_url {
            tx.execute(
                "DELETE FROM track_tags WHERE track_id = ?1 AND UPPER(key) = 'YOUTUBE_URL'",
                params![track.id.0],
            )?;
            tx.execute(
                "INSERT INTO track_tags (track_id, key, value) VALUES (?1, 'YOUTUBE_URL', ?2)",
                params![track.id.0, url],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Demotes library tracks outside `remaining_roots` to `in_library = 0`, preserving stats and playlists.
    pub fn demote_tracks_outside_roots(
        &mut self,
        remaining_roots: &[PathBuf],
    ) -> Result<usize, LibraryError> {
        let mut to_demote: Vec<i64> = Vec::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT id, path FROM tracks WHERE in_library = 1")?;
            let rows =
                stmt.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))?;
            for r in rows {
                let (id, path_str) = r?;
                let p = decode_db_path(self.portable_root.as_deref(), &path_str)?;
                if !remaining_roots.iter().any(|root| p.starts_with(root)) {
                    to_demote.push(id);
                }
            }
        }
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare("UPDATE tracks SET in_library = 0 WHERE id = ?1")?;
            for id in &to_demote {
                stmt.execute(params![id])?;
            }
        }
        tx.commit()?;
        if !to_demote.is_empty() {
            tracing::info!("Demoted {} track(s) outside configured library roots", to_demote.len());
        }
        Ok(to_demote.len())
    }

    /// Demotes `in_library = 1` tracks matching deleted/renamed-away `removed_paths`
    /// (exact file path or subtree prefix) when those paths no longer exist on disk.
    pub fn demote_removed_paths(
        &mut self,
        removed_paths: &[PathBuf],
    ) -> Result<Vec<TrackId>, LibraryError> {
        let missing: Vec<&PathBuf> = removed_paths.iter().filter(|p| !p.exists()).collect();
        if missing.is_empty() {
            return Ok(Vec::new());
        }
        let mut to_demote: Vec<TrackId> = Vec::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT id, path FROM tracks WHERE in_library = 1")?;
            let rows =
                stmt.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))?;
            for r in rows {
                let (id, path_str) = r?;
                let decoded = decode_db_path(self.portable_root.as_deref(), &path_str)?;
                if missing.iter().any(|rp| path_starts_with_ci(&decoded, rp)) {
                    to_demote.push(TrackId(id));
                }
            }
        }
        if to_demote.is_empty() {
            return Ok(to_demote);
        }
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare_cached("UPDATE tracks SET in_library = 0 WHERE id = ?1")?;
            for tid in &to_demote {
                stmt.execute(params![tid.0])?;
            }
        }
        tx.commit()?;
        Ok(to_demote)
    }
}

fn path_starts_with_ci(path: &Path, prefix: &Path) -> bool {
    #[cfg(windows)]
    {
        let mut p_it = path.components();
        for pre in prefix.components() {
            let Some(cur) = p_it.next() else {
                return false;
            };
            if !cur
                .as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&pre.as_os_str().to_string_lossy())
            {
                return false;
            }
        }
        true
    }
    #[cfg(not(windows))]
    {
        path.starts_with(prefix)
    }
}

pub(crate) fn upsert_track_tx(
    tx: &rusqlite::Transaction<'_>,
    track: &Track,
    portable_root: Option<&Path>,
) -> Result<TrackId, LibraryError> {
    let path_str = encode_db_path(portable_root, &track.path);
    let subsong = track.subsong_index.unwrap_or(0) as i64;
    let added = if track.added_unix_secs > 0 {
        track.added_unix_secs
    } else {
        now_unix_secs()
    };
    let fingerprint = track
        .tags
        .get_first("ACOUSTID_FINGERPRINT")
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let youtube_url = track
        .tags
        .get_first("YOUTUBE_URL")
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let rating_updated = track.rating.map(|_| now_unix_secs());
    let mut upsert_stmt = tx.prepare_cached(
        "INSERT INTO tracks (
            path, subsong_index, start_ms, end_ms, file_size, modified_unix,
            sample_rate, channels, bit_depth, bitrate_kbps, duration_ms, codec,
            rg_track_gain, rg_track_peak, rg_album_gain, rg_album_peak, rating, play_count,
            added_unix, last_played_unix, in_library, fingerprint, rating_updated_unix, youtube_url
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24)
        ON CONFLICT(path, subsong_index) DO UPDATE SET
            start_ms = excluded.start_ms,
            end_ms = excluded.end_ms,
            file_size = excluded.file_size,
            modified_unix = excluded.modified_unix,
            sample_rate = excluded.sample_rate,
            channels = excluded.channels,
            bit_depth = excluded.bit_depth,
            bitrate_kbps = excluded.bitrate_kbps,
            duration_ms = excluded.duration_ms,
            codec = excluded.codec,
            rg_track_gain = excluded.rg_track_gain,
            rg_track_peak = excluded.rg_track_peak,
            rg_album_gain = excluded.rg_album_gain,
            rg_album_peak = excluded.rg_album_peak,
            rating = COALESCE(excluded.rating, tracks.rating),
            rating_updated_unix = CASE WHEN excluded.rating IS NOT NULL THEN excluded.rating_updated_unix ELSE tracks.rating_updated_unix END,
            added_unix = CASE WHEN tracks.added_unix > 0 THEN tracks.added_unix ELSE excluded.added_unix END,
            last_played_unix = COALESCE(tracks.last_played_unix, excluded.last_played_unix),
            in_library = CASE WHEN tracks.in_library = 1 OR excluded.in_library = 1 THEN 1 ELSE 0 END,
            fingerprint = COALESCE(excluded.fingerprint, tracks.fingerprint),
            youtube_url = COALESCE(excluded.youtube_url, tracks.youtube_url)
        RETURNING id",
    )?;
    let id: i64 = upsert_stmt.query_row(
        params![
            path_str.as_str(),
            subsong,
            track.start_ms.map(|v| v as i64),
            track.end_ms.map(|v| v as i64),
            track.file_size as i64,
            track.modified_unix_secs,
            track.audio.sample_rate as i64,
            track.audio.channels as i64,
            track.audio.bit_depth.map(|v| v as i64),
            track.audio.bitrate_kbps.map(|v| v as i64),
            track.audio.duration_ms as i64,
            track.audio.codec,
            track.replay_gain.track_gain_db.map(|v| v as f64),
            track.replay_gain.track_peak.map(|v| v as f64),
            track.replay_gain.album_gain_db.map(|v| v as f64),
            track.replay_gain.album_peak.map(|v| v as f64),
            track.rating.map(|v| v as i64),
            track.play_count as i64,
            added,
            track.last_played_unix_secs,
            if track.in_library { 1_i64 } else { 0_i64 },
            fingerprint,
            rating_updated,
            youtube_url,
        ],
        |r| r.get(0),
    )?;

    let mut del_stmt = tx.prepare_cached("DELETE FROM track_tags WHERE track_id = ?1")?;
    del_stmt.execute(params![id])?;
    {
        let mut ins_stmt =
            tx.prepare_cached("INSERT INTO track_tags (track_id, key, value) VALUES (?1, ?2, ?3)")?;
        for (k, vals) in track.tags.iter() {
            for v in vals {
                ins_stmt.execute(params![id, k, v.as_str()])?;
            }
        }
    }
    Ok(TrackId(id))
}

fn row_int<T: TryFrom<i64>>(row: &rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<T>
where
    T::Error: std::error::Error + Send + Sync + 'static,
{
    let v: i64 = row.get(idx)?;
    T::try_from(v).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Integer, Box::new(e))
    })
}

fn row_opt_int<T: TryFrom<i64>>(
    row: &rusqlite::Row<'_>,
    idx: usize,
) -> rusqlite::Result<Option<T>>
where
    T::Error: std::error::Error + Send + Sync + 'static,
{
    row.get::<_, Option<i64>>(idx)?
        .map(|v| {
            T::try_from(v).map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(
                    idx,
                    rusqlite::types::Type::Integer,
                    Box::new(e),
                )
            })
        })
        .transpose()
}

fn track_from_row(row: &rusqlite::Row<'_>, portable_root: Option<&Path>) -> rusqlite::Result<Track> {
    let id: i64 = row.get(0)?;
    let sub_idx = row_int::<u32>(row, 2)?;
    let decoded_path = decode_db_path(portable_root, row.get_ref(1)?.as_str()?).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(Track {
        id: TrackId(id),
        path: decoded_path,
        subsong_index: (sub_idx > 0).then_some(sub_idx),
        start_ms: row_opt_int(row, 3)?,
        end_ms: row_opt_int(row, 4)?,
        file_size: row_int(row, 5)?,
        modified_unix_secs: row.get(6)?,
        added_unix_secs: row.get(19)?,
        last_played_unix_secs: row.get(20)?,
        in_library: row.get::<_, i64>(21)? != 0,
        audio: AudioProperties {
            sample_rate: row_int(row, 7)?,
            channels: row_int(row, 8)?,
            bit_depth: row_opt_int(row, 9)?,
            bitrate_kbps: row_opt_int(row, 10)?,
            duration_ms: row_int(row, 11)?,
            codec: row.get(12)?,
        },
        replay_gain: ReplayGainInfo {
            track_gain_db: row.get::<_, Option<f64>>(13)?.map(|v| v as f32),
            track_peak: row.get::<_, Option<f64>>(14)?.map(|v| v as f32),
            album_gain_db: row.get::<_, Option<f64>>(15)?.map(|v| v as f32),
            album_peak: row.get::<_, Option<f64>>(16)?.map(|v| v as f32),
        },
        tags: TagMap::new(),
        rating: row_opt_int(row, 17)?,
        play_count: row_int(row, 18)?,
    })
}

