use super::LibraryDb;
use crate::{LibraryError, new_event_uid};
use rusqlite::{Connection, params};

/// Current SQLite schema version (`PRAGMA user_version`).
///
/// Bump this whenever a new entry is appended to [`MIGRATIONS`].
pub const CURRENT_SCHEMA_VERSION: u32 = 5;

type MigrationFn = fn(&Connection) -> Result<(), LibraryError>;

/// Ordered, sequential schema migrations keyed by their target `user_version`.
const MIGRATIONS: &[(u32, MigrationFn)] = &[
    (1, migrate_v1),
    (2, migrate_v2),
    (3, migrate_v3),
    (4, migrate_v4),
    (5, migrate_v5),
];

impl LibraryDb {
    pub(super) fn init_schema(&mut self) -> Result<(), LibraryError> {
        self.conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA busy_timeout = 10000;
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
        if version > 0 && !table_exists(&self.conn, "play_history")? {
            return Err(LibraryError::InconsistentSchema(format!(
                "user_version is {version}, but required table 'play_history' is missing"
            )));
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

fn table_exists(conn: &Connection, table: &str) -> Result<bool, LibraryError> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
        params![table],
        |row| row.get(0),
    )?;
    Ok(count > 0)
}

/// Adds `column` with SQL `definition` to `table` if it does not already exist.
/// Returns `Ok(true)` when the column was added, or `Ok(false)` if already present.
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

            CREATE TABLE IF NOT EXISTS pending_lb_scrobbles (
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

fn migrate_v2(conn: &Connection) -> Result<(), LibraryError> {
    add_column_if_missing(conn, "play_history", "recording_mbid", "TEXT")?;
    add_column_if_missing(conn, "play_history", "release_mbid", "TEXT")?;
    add_column_if_missing(conn, "play_history", "artist_mbids", "TEXT")?;
    add_column_if_missing(conn, "play_history", "isrc", "TEXT")?;
    add_column_if_missing(conn, "tracks", "fingerprint", "TEXT")?;
    conn.execute_batch(
        "
        CREATE INDEX IF NOT EXISTS idx_tracks_fingerprint ON tracks(fingerprint) WHERE fingerprint IS NOT NULL;
        CREATE INDEX IF NOT EXISTS idx_play_history_recording_mbid ON play_history(recording_mbid) WHERE recording_mbid IS NOT NULL;
        CREATE INDEX IF NOT EXISTS idx_play_history_isrc ON play_history(isrc) WHERE isrc IS NOT NULL;
        ",
    )?;
    Ok(())
}

fn migrate_v3(conn: &Connection) -> Result<(), LibraryError> {
    add_column_if_missing(conn, "play_history", "event_uid", "TEXT NOT NULL DEFAULT ''")?;
    add_column_if_missing(conn, "play_history", "sync_state", "INTEGER NOT NULL DEFAULT 0")?;
    add_column_if_missing(conn, "play_history", "updated_at_unix", "INTEGER")?;
    add_column_if_missing(conn, "play_history", "deleted_at_unix", "INTEGER")?;
    add_column_if_missing(conn, "tracks", "rating_updated_unix", "INTEGER")?;

    let mut missing_ids: Vec<i64> = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT id FROM play_history WHERE event_uid = '' OR event_uid IS NULL",
        )?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        for row in rows {
            missing_ids.push(row?);
        }
    }
    if !missing_ids.is_empty() {
        let mut upd = conn.prepare("UPDATE play_history SET event_uid = ?2 WHERE id = ?1")?;
        for id in missing_ids {
            upd.execute(params![id, new_event_uid()])?;
        }
    }

    conn.execute_batch(
        "
        UPDATE play_history
        SET updated_at_unix = played_at_unix
        WHERE updated_at_unix IS NULL;

        CREATE UNIQUE INDEX IF NOT EXISTS idx_play_history_event_uid ON play_history(event_uid);
        CREATE INDEX IF NOT EXISTS idx_play_history_sync_pending ON play_history(sync_state, updated_at_unix) WHERE sync_state = 0;
        CREATE INDEX IF NOT EXISTS idx_play_history_active_played ON play_history(played_at_unix DESC) WHERE deleted_at_unix IS NULL;
        ",
    )?;
    Ok(())
}

fn migrate_v4(conn: &Connection) -> Result<(), LibraryError> {
    add_column_if_missing(conn, "play_history", "listened_ms", "INTEGER NOT NULL DEFAULT 0")?;
    add_column_if_missing(
        conn,
        "play_history",
        "track_duration_ms",
        "INTEGER NOT NULL DEFAULT 0",
    )?;
    add_column_if_missing(
        conn,
        "play_history",
        "outcome",
        "TEXT NOT NULL DEFAULT 'completed'",
    )?;
    add_column_if_missing(conn, "play_history", "codec", "TEXT")?;
    add_column_if_missing(conn, "play_history", "sample_rate", "INTEGER")?;
    add_column_if_missing(conn, "play_history", "bit_depth", "INTEGER")?;

    conn.execute_batch(
        "
        UPDATE play_history
        SET track_duration_ms = CASE WHEN source = 'radio' THEN 0 ELSE duration_ms END,
            listened_ms = duration_ms
        WHERE listened_ms = 0 AND duration_ms > 0;

        CREATE INDEX IF NOT EXISTS idx_play_history_outcome ON play_history(outcome) WHERE deleted_at_unix IS NULL;
        ",
    )?;
    Ok(())
}

fn migrate_v5(conn: &Connection) -> Result<(), LibraryError> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS track_entity_links (
            track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
            canonical_recording_id TEXT,
            canonical_artist_ids TEXT,
            canonical_release_id TEXT,
            matched_by TEXT NOT NULL,
            verified_at_unix INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_track_entity_links_recording
            ON track_entity_links(canonical_recording_id)
            WHERE canonical_recording_id IS NOT NULL;
        CREATE INDEX IF NOT EXISTS idx_track_entity_links_release
            ON track_entity_links(canonical_release_id)
            WHERE canonical_release_id IS NOT NULL;
        ",
    )?;
    Ok(())
}

