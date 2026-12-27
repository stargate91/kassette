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
    fingerprint TEXT,
    rating_updated_unix INTEGER,
    UNIQUE(path, subsong_index)
);
CREATE INDEX IF NOT EXISTS idx_tracks_path ON tracks(path);
CREATE INDEX IF NOT EXISTS idx_tracks_fingerprint ON tracks(fingerprint) WHERE fingerprint IS NOT NULL;

CREATE TABLE IF NOT EXISTS track_tags (
    track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    value TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_track_tags_track_id ON track_tags(track_id);

CREATE TABLE IF NOT EXISTS playlists (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    auto_query TEXT,
    tab_order INTEGER NOT NULL DEFAULT 0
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

CREATE TABLE IF NOT EXISTS app_settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS lookup_negative_cache (
    kind TEXT NOT NULL,
    cache_key TEXT NOT NULL,
    checked_at_unix INTEGER NOT NULL,
    PRIMARY KEY (kind, cache_key)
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
    recording_mbid TEXT,
    release_mbid TEXT,
    artist_mbids TEXT,
    isrc TEXT,
    event_uid TEXT NOT NULL DEFAULT '',
    sync_state INTEGER NOT NULL DEFAULT 0,
    updated_at_unix INTEGER,
    deleted_at_unix INTEGER,
    listened_ms INTEGER NOT NULL DEFAULT 0,
    track_duration_ms INTEGER NOT NULL DEFAULT 0,
    outcome TEXT NOT NULL DEFAULT 'completed',
    codec TEXT,
    sample_rate INTEGER,
    bit_depth INTEGER,
    UNIQUE(played_at_unix, artist, title)
);
CREATE INDEX IF NOT EXISTS idx_play_history_played_at ON play_history(played_at_unix DESC);
CREATE INDEX IF NOT EXISTS idx_play_history_track_id ON play_history(track_id);
CREATE INDEX IF NOT EXISTS idx_play_history_recording_mbid ON play_history(recording_mbid) WHERE recording_mbid IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_play_history_isrc ON play_history(isrc) WHERE isrc IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS idx_play_history_event_uid ON play_history(event_uid);
CREATE INDEX IF NOT EXISTS idx_play_history_sync_pending ON play_history(sync_state, updated_at_unix) WHERE sync_state = 0;
CREATE INDEX IF NOT EXISTS idx_play_history_active_played ON play_history(played_at_unix DESC) WHERE deleted_at_unix IS NULL;
CREATE INDEX IF NOT EXISTS idx_play_history_outcome ON play_history(outcome) WHERE deleted_at_unix IS NULL;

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

