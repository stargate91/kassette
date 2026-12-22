use crate::{LibraryError, now_unix_secs};
use rb_core::{AudioProperties, Playlist, PlaylistId, ReplayGainInfo, TagMap, Track, TrackId};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Cached PNG thumbnail bytes and optional dominant `[r, g, b]` accent color.
pub type CachedArtworkThumb = (Vec<u8>, Option<[u8; 3]>);

/// Event payload recorded into the persistent `play_history` table (and optionally `tracks.play_count`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayHistoryRecord {
    pub track_id: Option<TrackId>,
    pub artist: String,
    pub album_artist: Option<String>,
    pub title: String,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub duration_ms: u64,
    pub played_at_unix: i64,
    pub source: String,
    pub increment_track: bool,
}

/// Persisted row returned from `play_history`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayHistoryEntry {
    pub id: i64,
    pub track_id: Option<TrackId>,
    pub artist: String,
    pub album_artist: Option<String>,
    pub title: String,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub duration_ms: u64,
    pub played_at_unix: i64,
    pub source: String,
}

/// Aggregated statistics computed directly from `play_history` within an optional time window.
#[derive(Debug, Clone, Default)]
pub struct PlayHistorySummary {
    pub total_plays: u64,
    pub total_listened_ms: u64,
    pub top_artists: Vec<(String, u64, Option<TrackId>)>,
    pub top_albums: Vec<(String, String, u64, Option<TrackId>)>,
    pub top_genres: Vec<(String, u64)>,
    pub recent: Vec<PlayHistoryEntry>,
}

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

/// Current SQLite schema version (`PRAGMA user_version`).
///
/// Bump this whenever a new entry is appended to [`MIGRATIONS`].
pub const CURRENT_SCHEMA_VERSION: u32 = 1;

type MigrationFn = fn(&Connection) -> Result<(), LibraryError>;

/// Ordered, sequential schema migrations keyed by their target `user_version`.
const MIGRATIONS: &[(u32, MigrationFn)] = &[(1, migrate_v1)];

/// SQLite-backed music library store (tracks, tags, playlists, cached waveforms and lyrics).
pub struct LibraryDb {
    pub(crate) conn: Connection,
}

impl LibraryDb {
    pub fn open(path: &Path) -> Result<Self, LibraryError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        let mut db = Self { conn };
        db.init_schema()?;
        Ok(db)
    }

    pub fn open_in_memory() -> Result<Self, LibraryError> {
        let conn = Connection::open_in_memory()?;
        let mut db = Self { conn };
        db.init_schema()?;
        Ok(db)
    }

    /// Returns the database's current `PRAGMA user_version`.
    pub fn schema_version(&self) -> Result<u32, LibraryError> {
        self.conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(LibraryError::from)
    }

    fn init_schema(&mut self) -> Result<(), LibraryError> {
        self.conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA busy_timeout = 3000;
            PRAGMA temp_store = MEMORY;
            PRAGMA cache_size = -16384;
            PRAGMA foreign_keys = ON;
            ",
        )?;

        let mut version = self.schema_version()?;
        if version > CURRENT_SCHEMA_VERSION {
            return Err(LibraryError::UnsupportedSchemaVersion {
                found: version,
                supported: CURRENT_SCHEMA_VERSION,
            });
        }

        for &(target_version, migrate) in MIGRATIONS {
            if version >= target_version {
                continue;
            }
            let tx = self.conn.transaction()?;
            migrate(&tx)?;
            tx.pragma_update(None, "user_version", target_version)?;
            tx.commit()?;
            version = target_version;
        }

        Ok(())
    }
}

/// Adds `column` with SQL `definition` to `table` if it does not already exist.
/// Returns `Ok(true)` when the column was added, or `Ok(false)` if already present.
#[allow(dead_code)]
pub(crate) fn add_column_if_missing(
    conn: &Connection,
    table: &str,
    column: &str,
    definition: &str,
) -> Result<bool, LibraryError> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let existing: String = row.get(1)?;
        if existing.eq_ignore_ascii_case(column) {
            return Ok(false);
        }
    }
    drop(rows);
    drop(stmt);
    conn.execute_batch(&format!(
        "ALTER TABLE {table} ADD COLUMN {column} {definition};"
    ))?;
    Ok(true)
}

fn migrate_v1(conn: &Connection) -> Result<(), LibraryError> {
    conn.execute_batch(
        "
            CREATE TABLE IF NOT EXISTS library_roots (
                path TEXT PRIMARY KEY
            );

            CREATE TABLE IF NOT EXISTS tracks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                path TEXT NOT NULL,
                subsong_index INTEGER NOT NULL DEFAULT 0,
                start_ms INTEGER,
                end_ms INTEGER,
                file_size INTEGER NOT NULL,
                modified_unix INTEGER NOT NULL,
                sample_rate INTEGER NOT NULL,
                channels INTEGER NOT NULL,
                bit_depth INTEGER,
                bitrate_kbps INTEGER,
                duration_ms INTEGER NOT NULL,
                codec TEXT NOT NULL,
                rg_track_gain REAL,
                rg_track_peak REAL,
                rg_album_gain REAL,
                rg_album_peak REAL,
                rating INTEGER,
                play_count INTEGER NOT NULL DEFAULT 0,
                added_unix INTEGER NOT NULL DEFAULT 0,
                last_played_unix INTEGER,
                in_library INTEGER NOT NULL DEFAULT 1,
                UNIQUE(path, subsong_index)
            );

            CREATE TABLE IF NOT EXISTS track_tags (
                track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
                key TEXT NOT NULL,
                value TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_track_tags_track_id ON track_tags(track_id);
            CREATE INDEX IF NOT EXISTS idx_tracks_path ON tracks(path);

            CREATE TABLE IF NOT EXISTS playlists (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                auto_query TEXT
            );

            CREATE TABLE IF NOT EXISTS playlist_items (
                playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
                position INTEGER NOT NULL,
                track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
                PRIMARY KEY (playlist_id, position)
            );

            CREATE TABLE IF NOT EXISTS track_waveforms (
                track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
                peaks BLOB NOT NULL
            );

            CREATE TABLE IF NOT EXISTS track_lyrics (
                track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
                raw_lyrics TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS artwork_thumbs (
                art_key TEXT PRIMARY KEY,
                sig INTEGER NOT NULL,
                png_bytes BLOB NOT NULL,
                dom_rgb INTEGER
            );

            CREATE TABLE IF NOT EXISTS pending_scrobbles (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                artist TEXT NOT NULL,
                track TEXT NOT NULL,
                album TEXT,
                track_number INTEGER,
                duration_secs INTEGER,
                mbid TEXT,
                timestamp_unix INTEGER NOT NULL,
                attempts INTEGER NOT NULL DEFAULT 0,
                last_error TEXT,
                last_attempt_unix INTEGER
            );

            CREATE TABLE IF NOT EXISTS play_history (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                track_id INTEGER REFERENCES tracks(id) ON DELETE SET NULL,
                artist TEXT NOT NULL,
                album_artist TEXT,
                title TEXT NOT NULL,
                album TEXT,
                genre TEXT,
                duration_ms INTEGER NOT NULL DEFAULT 0,
                played_at_unix INTEGER NOT NULL,
                source TEXT NOT NULL DEFAULT 'local',
                UNIQUE(played_at_unix, artist, title)
            );
            CREATE INDEX IF NOT EXISTS idx_play_history_played_at ON play_history(played_at_unix DESC);
            CREATE INDEX IF NOT EXISTS idx_play_history_track_id ON play_history(track_id);
            ",
    )?;
    Ok(())
}

impl LibraryDb {

    pub fn add_root(&self, root: &Path) -> Result<(), LibraryError> {
        self.conn.execute(
            "INSERT OR IGNORE INTO library_roots (path) VALUES (?1)",
            params![root.to_string_lossy().as_ref()],
        )?;
        Ok(())
    }

    pub fn remove_root(&self, root: &Path) -> Result<(), LibraryError> {
        self.conn.execute(
            "DELETE FROM library_roots WHERE path = ?1",
            params![root.to_string_lossy().as_ref()],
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
            out.push(PathBuf::from(r?));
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
                        added_unix, last_played_unix, in_library
                 FROM tracks ORDER BY path, subsong_index",
            )?;
            let rows = stmt.query_map([], track_from_row)?;
            for r in rows {
                let t = r?;
                let idx = tracks.len();
                id_to_idx.insert(t.id.0, idx);
                tracks.push(t);
            }
        }

        {
            let mut stmt = self
                .conn
                .prepare("SELECT track_id, key, value FROM track_tags")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let tid: i64 = row.get(0)?;
                if let Some(&idx) = id_to_idx.get(&tid) {
                    let key = row.get_ref(1)?.as_str().map_err(rusqlite::Error::from)?;
                    let val = row.get_ref(2)?.as_str().map_err(rusqlite::Error::from)?;
                    tracks[idx].tags.add_multi(key, val);
                }
            }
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
                        added_unix, last_played_unix, in_library
                 FROM tracks WHERE id IN ({placeholders})"
            );
            let mut stmt = self.conn.prepare(&track_sql)?;
            let rows = stmt.query_map(
                rusqlite::params_from_iter(chunk.iter().map(|t| t.0)),
                track_from_row,
            )?;
            for r in rows {
                let t = r?;
                let idx = tracks.len();
                id_to_idx.insert(t.id.0, idx);
                tracks.push(t);
            }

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
                    tracks[idx].tags.add_multi(key, val);
                }
            }
        }

        Ok(tracks)
    }

    pub fn upsert_single_track(&mut self, track: &Track) -> Result<TrackId, LibraryError> {
        let tx = self.conn.transaction()?;
        let id = upsert_track_tx(&tx, track)?;
        tx.commit()?;
        Ok(id)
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
        self.conn.execute(
            "UPDATE tracks SET play_count = play_count + 1, last_played_unix = ?2 WHERE id = ?1",
            params![track_id.0, played_at_unix],
        )?;
        Ok(())
    }

    pub fn record_play_event(&mut self, event: &PlayHistoryRecord) -> Result<(), LibraryError> {
        let tx = self.conn.transaction()?;
        if event.increment_track
            && let Some(track_id) = event.track_id
        {
            tx.execute(
                "UPDATE tracks SET play_count = play_count + 1, last_played_unix = ?2 WHERE id = ?1",
                params![track_id.0, event.played_at_unix],
            )?;
        }
        fn clean_opt(opt: &Option<String>) -> Option<&str> {
            opt.as_deref().map(str::trim).filter(|s| !s.is_empty())
        }
        tx.execute(
            "INSERT OR IGNORE INTO play_history (
                track_id, artist, album_artist, title, album, genre,
                duration_ms, played_at_unix, source
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                event.track_id.map(|t| t.0),
                event.artist.trim(),
                clean_opt(&event.album_artist),
                event.title.trim(),
                clean_opt(&event.album),
                clean_opt(&event.genre),
                event.duration_ms as i64,
                event.played_at_unix,
                event.source.trim(),
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn summarize_play_history(
        &self,
        since_unix: Option<i64>,
        recent_limit: usize,
    ) -> Result<PlayHistorySummary, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, track_id, artist, album_artist, title, album, genre,
                    duration_ms, played_at_unix, source
             FROM play_history
             WHERE (?1 IS NULL OR played_at_unix >= ?1)
             ORDER BY played_at_unix DESC, id DESC",
        )?;
        let rows = stmt.query_map(params![since_unix], |r| {
            Ok(PlayHistoryEntry {
                id: r.get(0)?,
                track_id: r.get::<_, Option<i64>>(1)?.map(TrackId),
                artist: r.get(2)?,
                album_artist: r.get(3)?,
                title: r.get(4)?,
                album: r.get(5)?,
                genre: r.get(6)?,
                duration_ms: r.get::<_, i64>(7)?.max(0) as u64,
                played_at_unix: r.get(8)?,
                source: r.get(9)?,
            })
        })?;

        struct AlbumCountSlot {
            artist: String,
            album: String,
            plays: u64,
            sample_track_id: Option<TrackId>,
        }
        let mut summary = PlayHistorySummary::default();
        let mut artist_counts: HashMap<String, (String, u64, Option<TrackId>)> = HashMap::new();
        let mut album_counts: HashMap<(String, String), AlbumCountSlot> = HashMap::new();
        let mut genre_counts: HashMap<String, (String, u64)> = HashMap::new();

        for row in rows {
            let entry = row?;
            summary.total_plays += 1;
            summary.total_listened_ms = summary.total_listened_ms.saturating_add(entry.duration_ms);

            let primary_artist_raw = entry
                .album_artist
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(entry.artist.trim());
            let primary_artist = primary_artist_raw
                .split("; ")
                .next()
                .unwrap_or(primary_artist_raw)
                .trim();
            if !primary_artist.is_empty() {
                let a_key = primary_artist.to_ascii_lowercase();
                let a_slot = artist_counts
                    .entry(a_key)
                    .or_insert_with(|| (primary_artist.to_string(), 0, entry.track_id));
                a_slot.1 += 1;
                if a_slot.2.is_none() {
                    a_slot.2 = entry.track_id;
                }

                if let Some(alb) = entry.album.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    let alb_key = (primary_artist.to_ascii_lowercase(), alb.to_ascii_lowercase());
                    let alb_slot = album_counts.entry(alb_key).or_insert_with(|| AlbumCountSlot {
                        artist: primary_artist.to_string(),
                        album: alb.to_string(),
                        plays: 0,
                        sample_track_id: entry.track_id,
                    });
                    alb_slot.plays += 1;
                    if alb_slot.sample_track_id.is_none() {
                        alb_slot.sample_track_id = entry.track_id;
                    }
                }
            }

            if let Some(genre_raw) = entry.genre.as_deref() {
                for g in TagMap::split_multi_value_iter(genre_raw) {
                    let g_key = g.to_ascii_lowercase();
                    let g_slot = genre_counts.entry(g_key).or_insert_with(|| (g.to_string(), 0));
                    g_slot.1 += 1;
                }
            }

            if summary.recent.len() < recent_limit {
                summary.recent.push(entry);
            }
        }

        let mut artists: Vec<_> = artist_counts.into_values().collect();
        artists.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        artists.truncate(10);
        summary.top_artists = artists;

        let mut albums: Vec<_> = album_counts
            .into_values()
            .map(|s| (s.artist, s.album, s.plays, s.sample_track_id))
            .collect();
        albums.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
        albums.truncate(10);
        summary.top_albums = albums;

        let mut genres: Vec<_> = genre_counts.into_values().collect();
        genres.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        genres.truncate(8);
        summary.top_genres = genres;

        Ok(summary)
    }

    pub fn reset_tracks_play_count_batch(&mut self, ids: &[TrackId]) -> Result<(), LibraryError> {
        if ids.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut reset_stmt = tx.prepare_cached(
                "UPDATE tracks SET play_count = 0, last_played_unix = NULL WHERE id = ?1",
            )?;
            let mut del_hist_stmt =
                tx.prepare_cached("DELETE FROM play_history WHERE track_id = ?1")?;
            for &tid in ids {
                reset_stmt.execute(params![tid.0])?;
                del_hist_stmt.execute(params![tid.0])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn set_track_rating(&self, track_id: TrackId, rating: Option<u8>) -> Result<(), LibraryError> {
        self.conn.execute(
            "UPDATE tracks SET rating = ?2 WHERE id = ?1",
            params![track_id.0, rating.map(|r| r as i64)],
        )?;
        Ok(())
    }

    pub fn set_tracks_rating_batch(
        &mut self,
        ids: &[TrackId],
        rating: Option<u8>,
    ) -> Result<(), LibraryError> {
        if ids.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare_cached("UPDATE tracks SET rating = ?2 WHERE id = ?1")?;
            let val = rating.map(|r| r as i64);
            for &tid in ids {
                stmt.execute(params![tid.0, val])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn upsert_tracks_batch(&mut self, tracks: &[Track]) -> Result<Vec<TrackId>, LibraryError> {
        if tracks.is_empty() {
            return Ok(Vec::new());
        }
        let tx = self.conn.transaction()?;
        let mut ids = Vec::with_capacity(tracks.len());
        for track in tracks {
            ids.push(upsert_track_tx(&tx, track)?);
        }
        tx.commit()?;
        Ok(ids)
    }

    pub fn load_playlists(&self) -> Result<Vec<Playlist>, LibraryError> {
        let mut playlists = Vec::new();
        let mut id_to_idx: HashMap<i64, usize> = HashMap::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT id, name, auto_query FROM playlists ORDER BY id")?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })?;
            for r in rows {
                let (id, name, auto_query) = r?;
                id_to_idx.insert(id, playlists.len());
                playlists.push(Playlist {
                    id: PlaylistId(id),
                    name,
                    tracks: Vec::new(),
                    active_index: None,
                    auto_query,
                });
            }
        }
        if playlists.is_empty() {
            return Ok(playlists);
        }
        let mut item_stmt = self.conn.prepare(
            "SELECT playlist_id, track_id FROM playlist_items ORDER BY playlist_id, position",
        )?;
        let item_rows = item_stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, TrackId(r.get(1)?))))?;
        for r in item_rows {
            let (pid, tid) = r?;
            if let Some(&idx) = id_to_idx.get(&pid) {
                playlists[idx].tracks.push(tid);
            }
        }
        Ok(playlists)
    }

    pub fn save_playlist(&mut self, playlist: &Playlist) -> Result<PlaylistId, LibraryError> {
        let tx = self.conn.transaction()?;
        let id = if playlist.id.0 > 0 {
            tx.execute(
                "INSERT INTO playlists (id, name, auto_query) VALUES (?1, ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET name = excluded.name, auto_query = excluded.auto_query",
                params![playlist.id.0, playlist.name, playlist.auto_query],
            )?;
            playlist.id.0
        } else {
            tx.execute(
                "INSERT INTO playlists (name, auto_query) VALUES (?1, ?2)",
                params![playlist.name, playlist.auto_query],
            )?;
            tx.last_insert_rowid()
        };

        let common_prefix = if playlist.id.0 > 0 {
            let mut existing = Vec::new();
            {
                let mut q = tx.prepare_cached(
                    "SELECT track_id FROM playlist_items WHERE playlist_id = ?1 ORDER BY position",
                )?;
                let rows = q.query_map(params![id], |r| Ok(TrackId(r.get(0)?)))?;
                for r in rows {
                    existing.push(r?);
                }
            }
            existing
                .iter()
                .zip(playlist.tracks.iter())
                .take_while(|(a, b)| a == b)
                .count()
        } else {
            0
        };

        let same_items = playlist.id.0 > 0 && {
            let existing_count: i64 = tx.query_row(
                "SELECT COUNT(*) FROM playlist_items WHERE playlist_id = ?1",
                params![id],
                |r| r.get(0),
            )?;
            common_prefix == playlist.tracks.len() && existing_count as usize == common_prefix
        };

        if !same_items {
            tx.execute(
                "DELETE FROM playlist_items WHERE playlist_id = ?1 AND position >= ?2",
                params![id, common_prefix as i64],
            )?;
            if common_prefix < playlist.tracks.len() {
                let mut stmt = tx.prepare_cached(
                    "INSERT INTO playlist_items (playlist_id, position, track_id) VALUES (?1, ?2, ?3)",
                )?;
                for (offset, tid) in playlist.tracks[common_prefix..].iter().enumerate() {
                    let pos = common_prefix + offset;
                    stmt.execute(params![id, pos as i64, tid.0])?;
                }
            }
        }
        tx.commit()?;
        Ok(PlaylistId(id))
    }

    pub fn delete_playlist(&self, id: PlaylistId) -> Result<(), LibraryError> {
        self.conn
            .execute("DELETE FROM playlists WHERE id = ?1", params![id.0])?;
        Ok(())
    }

    pub fn load_waveform(&self, track_id: TrackId) -> Result<Option<Vec<f32>>, LibraryError> {
        let blob: Option<Vec<u8>> = self
            .conn
            .query_row(
                "SELECT peaks FROM track_waveforms WHERE track_id = ?1",
                params![track_id.0],
                |r| r.get(0),
            )
            .optional()?;
        let Some(bytes) = blob else {
            return Ok(None);
        };
        if bytes.len() % 4 != 0 {
            tracing::warn!(
                "Corrupt waveform blob for track {} ({} bytes, not divisible by 4); discarding",
                track_id.0,
                bytes.len()
            );
            return Ok(None);
        }
        Ok(Some(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_le_bytes(*c))
                .collect(),
        ))
    }

    pub fn save_waveform(&self, track_id: TrackId, peaks: &[f32]) -> Result<(), LibraryError> {
        let mut bytes = Vec::with_capacity(peaks.len() * 4);
        for &p in peaks {
            bytes.extend_from_slice(&p.to_le_bytes());
        }
        self.conn.execute(
            "INSERT INTO track_waveforms (track_id, peaks) VALUES (?1, ?2)
             ON CONFLICT(track_id) DO UPDATE SET peaks = excluded.peaks",
            params![track_id.0, bytes],
        )?;
        Ok(())
    }

    pub fn load_lyrics_cache(&self, track_id: TrackId) -> Result<Option<String>, LibraryError> {
        self.conn
            .query_row(
                "SELECT raw_lyrics FROM track_lyrics WHERE track_id = ?1",
                params![track_id.0],
                |r| r.get(0),
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn save_lyrics_cache(&self, track_id: TrackId, raw: &str) -> Result<(), LibraryError> {
        self.conn.execute(
            "INSERT INTO track_lyrics (track_id, raw_lyrics) VALUES (?1, ?2)
             ON CONFLICT(track_id) DO UPDATE SET raw_lyrics = excluded.raw_lyrics",
            params![track_id.0, raw],
        )?;
        Ok(())
    }

    pub fn load_artwork_thumb(
        &self,
        art_key: &str,
        sig: i64,
    ) -> Result<Option<CachedArtworkThumb>, LibraryError> {
        let row: Option<(i64, Vec<u8>, Option<i64>)> = self
            .conn
            .query_row(
                "SELECT sig, png_bytes, dom_rgb FROM artwork_thumbs WHERE art_key = ?1",
                params![art_key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        Ok(row.and_then(|(saved_sig, bytes, dom_opt)| {
            (saved_sig == sig).then(|| {
                let rgb = dom_opt.map(|packed| {
                    let u = packed as u32;
                    [((u >> 16) & 0xFF) as u8, ((u >> 8) & 0xFF) as u8, (u & 0xFF) as u8]
                });
                (bytes, rgb)
            })
        }))
    }

    pub fn save_artwork_thumb(
        &self,
        art_key: &str,
        sig: i64,
        png_bytes: &[u8],
        dom_rgb: Option<[u8; 3]>,
    ) -> Result<(), LibraryError> {
        let packed = dom_rgb.map(|[r, g, b]| ((r as i64) << 16) | ((g as i64) << 8) | (b as i64));
        self.conn.execute(
            "INSERT INTO artwork_thumbs (art_key, sig, png_bytes, dom_rgb) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(art_key) DO UPDATE SET sig = excluded.sig, png_bytes = excluded.png_bytes, dom_rgb = excluded.dom_rgb",
            params![art_key, sig, png_bytes, packed],
        )?;
        Ok(())
    }

    pub fn update_track_path(&self, track_id: TrackId, new_path: &Path) -> Result<(), LibraryError> {
        self.conn.execute(
            "UPDATE tracks SET path = ?1 WHERE id = ?2",
            params![new_path.to_string_lossy().as_ref(), track_id.0],
        )?;
        Ok(())
    }

    /// Demotes library tracks outside `remaining_roots` to `in_library = 0`, preserving stats and playlists.
    pub fn demote_tracks_outside_roots(&mut self, remaining_roots: &[PathBuf]) -> Result<usize, LibraryError> {
        let mut to_demote: Vec<i64> = Vec::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT id, path FROM tracks WHERE in_library = 1")?;
            let rows = stmt.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))?;
            for r in rows {
                let (id, path_str) = r?;
                let p = Path::new(&path_str);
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
        Ok(to_demote.len())
    }

    pub fn enqueue_scrobble(&self, item: &PendingScrobble) -> Result<i64, LibraryError> {
        self.conn.execute(
            "INSERT INTO pending_scrobbles (
                artist, track, album, track_number, duration_secs, mbid, timestamp_unix,
                attempts, last_error, last_attempt_unix
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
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

    pub fn load_pending_scrobbles(&self, limit: usize) -> Result<Vec<PendingScrobble>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, artist, track, album, track_number, duration_secs, mbid,
                    timestamp_unix, attempts, last_error, last_attempt_unix
             FROM pending_scrobbles
             ORDER BY timestamp_unix ASC, id ASC
             LIMIT ?1",
        )?;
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

    pub fn delete_scrobbles(&mut self, ids: &[i64]) -> Result<(), LibraryError> {
        if ids.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare("DELETE FROM pending_scrobbles WHERE id = ?1")?;
            for &id in ids {
                stmt.execute(params![id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn mark_scrobbles_failed(
        &mut self,
        ids: &[i64],
        err: &str,
        now_unix: i64,
    ) -> Result<(), LibraryError> {
        if ids.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "UPDATE pending_scrobbles
                 SET attempts = attempts + 1, last_error = ?2, last_attempt_unix = ?3
                 WHERE id = ?1",
            )?;
            for &id in ids {
                stmt.execute(params![id, err, now_unix])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn pending_scrobble_count(&self) -> Result<usize, LibraryError> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM pending_scrobbles",
            [],
            |r| r.get(0),
        )?;
        Ok(count.max(0) as usize)
    }
}

pub(crate) fn upsert_track_tx(
    tx: &rusqlite::Transaction<'_>,
    track: &Track,
) -> Result<TrackId, LibraryError> {
    let path_str = track.path.to_string_lossy();
    let subsong = track.subsong_index.unwrap_or(0) as i64;
    let added = if track.added_unix_secs > 0 {
        track.added_unix_secs
    } else {
        now_unix_secs()
    };
    let mut upsert_stmt = tx.prepare_cached(
        "INSERT INTO tracks (
            path, subsong_index, start_ms, end_ms, file_size, modified_unix,
            sample_rate, channels, bit_depth, bitrate_kbps, duration_ms, codec,
            rg_track_gain, rg_track_peak, rg_album_gain, rg_album_peak, rating, play_count,
            added_unix, last_played_unix, in_library
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)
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
            rg_track_gain = COALESCE(excluded.rg_track_gain, tracks.rg_track_gain),
            rg_track_peak = COALESCE(excluded.rg_track_peak, tracks.rg_track_peak),
            rg_album_gain = COALESCE(excluded.rg_album_gain, tracks.rg_album_gain),
            rg_album_peak = COALESCE(excluded.rg_album_peak, tracks.rg_album_peak),
            rating = COALESCE(excluded.rating, tracks.rating),
            added_unix = CASE WHEN tracks.added_unix > 0 THEN tracks.added_unix ELSE excluded.added_unix END,
            last_played_unix = COALESCE(tracks.last_played_unix, excluded.last_played_unix),
            in_library = CASE WHEN tracks.in_library = 1 OR excluded.in_library = 1 THEN 1 ELSE 0 END
        RETURNING id",
    )?;
    let id: i64 = upsert_stmt.query_row(
        params![
            path_str.as_ref(),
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
                ins_stmt.execute(params![id, k, v])?;
            }
        }
    }
    Ok(TrackId(id))
}

fn track_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Track> {
    let id = row.get::<_, i64>(0)?;
    let sub_idx = row.get::<_, i64>(2)?;
    Ok(Track {
        id: TrackId(id),
        path: PathBuf::from(row.get_ref(1)?.as_str()?),
        subsong_index: if sub_idx > 0 { Some(sub_idx as u32) } else { None },
        start_ms: row.get::<_, Option<i64>>(3)?.map(|v| v as u64),
        end_ms: row.get::<_, Option<i64>>(4)?.map(|v| v as u64),
        file_size: row.get::<_, i64>(5)? as u64,
        modified_unix_secs: row.get::<_, i64>(6)?,
        added_unix_secs: row.get::<_, i64>(19)?,
        last_played_unix_secs: row.get::<_, Option<i64>>(20)?,
        in_library: row.get::<_, i64>(21)? != 0,
        audio: AudioProperties {
            sample_rate: row.get::<_, i64>(7)? as u32,
            channels: row.get::<_, i64>(8)? as u16,
            bit_depth: row.get::<_, Option<i64>>(9)?.map(|v| v as u8),
            bitrate_kbps: row.get::<_, Option<i64>>(10)?.map(|v| v as u32),
            duration_ms: row.get::<_, i64>(11)? as u64,
            codec: row.get(12)?,
        },
        replay_gain: ReplayGainInfo {
            track_gain_db: row.get::<_, Option<f64>>(13)?.map(|v| v as f32),
            track_peak: row.get::<_, Option<f64>>(14)?.map(|v| v as f32),
            album_gain_db: row.get::<_, Option<f64>>(15)?.map(|v| v as f32),
            album_peak: row.get::<_, Option<f64>>(16)?.map(|v| v as f32),
        },
        tags: TagMap::new(),
        rating: row.get::<_, Option<i64>>(17)?.map(|v| v as u8),
        play_count: row.get::<_, i64>(18)? as u32,
    })
}

