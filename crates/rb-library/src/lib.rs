pub mod artist_art;
pub mod cover_art;
pub mod cue;
pub mod db;
pub mod file_ops;
pub mod m3u;
pub mod metadata;
pub mod scanner;
pub mod watcher;

pub use db::{
    CURRENT_SCHEMA_VERSION, LibraryDb, PendingScrobble, PlayHistoryEntry, PlayHistoryRecord,
    PlayHistorySummary,
};
pub use metadata::{is_audio_file, read_track_metadata};
pub use watcher::{LibraryWatcher, is_fs_remove_or_rename};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum LibraryError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("notify error: {0}")]
    Notify(#[from] notify::Error),
    #[error("unsupported database schema version {found} (max supported {supported}); please upgrade Kassette")]
    UnsupportedSchemaVersion { found: u32, supported: u32 },
}

#[derive(Debug, Clone, Default)]
pub struct ScanStats {
    pub files_seen: usize,
    pub tracks_updated: usize,
    pub tracks_skipped: usize,
    pub cue_tracks_added: usize,
    pub errors: usize,
}

pub(crate) fn now_unix_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rb_core::{AudioProperties, Playlist, PlaylistId, ReplayGainInfo, TagMap, Track, TrackId};
    use std::path::PathBuf;

    #[test]
    fn sqlite_roundtrip_track_and_playlist() {
        let mut db = LibraryDb::open_in_memory().unwrap();
        let mut tags = TagMap::new();
        tags.add("ARTIST", "Aphex Twin");
        tags.add("ALBUM", "Selected Ambient Works 85-92");
        tags.add("TITLE", "Xtal");

        let track = Track {
            id: TrackId(0),
            path: PathBuf::from("/music/xtal.flac"),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 123456,
            modified_unix_secs: 1700000000,
            added_unix_secs: 1700000100,
            last_played_unix_secs: None,
            audio: AudioProperties {
                sample_rate: 44100,
                channels: 2,
                bit_depth: Some(16),
                bitrate_kbps: Some(850),
                duration_ms: 294_000,
                codec: "FLAC".into(),
            },
            replay_gain: ReplayGainInfo {
                track_gain_db: Some(-4.5),
                track_peak: Some(0.95),
                album_gain_db: None,
                album_peak: None,
            },
            tags,
            rating: Some(5),
            play_count: 3,
            in_library: true,
        };

        let tid = db.upsert_single_track(&track).unwrap();
        let loaded = db.load_all_tracks().unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].id, tid);
        assert_eq!(loaded[0].tags.get_first("ARTIST"), Some("Aphex Twin"));

        let pl = Playlist {
            id: PlaylistId(0),
            name: "Favorites".into(),
            tracks: vec![tid],
            active_index: None,
            auto_query: None,
        };
        let pid = db.save_playlist(&pl).unwrap();
        let pls = db.load_playlists().unwrap();
        assert_eq!(pls.len(), 1);
        assert_eq!(pls[0].id, pid);
        assert_eq!(pls[0].tracks, vec![tid]);

        let played_ts = db.increment_play_count(tid).unwrap();
        db.set_track_rating(tid, Some(4)).unwrap();
        let reloaded = db.load_all_tracks().unwrap();
        assert_eq!(reloaded[0].play_count, 4);
        assert_eq!(reloaded[0].rating, Some(4));
        assert_eq!(reloaded[0].added_unix_secs, 1700000100);
        assert_eq!(reloaded[0].last_played_unix_secs, Some(played_ts));

        db.increment_play_count_at(tid, 1700002222).unwrap();
        let reloaded2 = db.load_all_tracks().unwrap();
        assert_eq!(reloaded2[0].play_count, 5);
        assert_eq!(reloaded2[0].last_played_unix_secs, Some(1700002222));

        db.reset_tracks_play_count_batch(&[tid]).unwrap();
        let reset = db.load_all_tracks().unwrap();
        assert_eq!(reset[0].play_count, 0);
        assert_eq!(reset[0].last_played_unix_secs, None);

        // Play history logging, deduplication, time filtering, SET NULL preservation & reset sync:
        let ev1 = PlayHistoryRecord {
            track_id: Some(tid),
            artist: "Boards of Canada".into(),
            album_artist: Some("Boards of Canada".into()),
            title: "Roygbiv".into(),
            album: Some("Music Has the Right to Children".into()),
            genre: Some("IDM; Electronic".into()),
            duration_ms: 151_000,
            played_at_unix: 1_700_000_000,
            source: "local".into(),
            increment_track: true,
        };
        let ev_radio = PlayHistoryRecord {
            track_id: None,
            artist: "SomaFM".into(),
            album_artist: None,
            title: "Deep Space One".into(),
            album: None,
            genre: Some("Ambient".into()),
            duration_ms: 60_000,
            played_at_unix: 1_700_010_000,
            source: "radio".into(),
            increment_track: false,
        };
        db.record_play_event(&ev1).unwrap();
        db.record_play_event(&ev1).unwrap(); // UNIQUE prevents duplicate row at same timestamp
        db.record_play_event(&ev_radio).unwrap();

        let all_hist = db.summarize_play_history(None, 10).unwrap();
        assert_eq!(all_hist.total_plays, 2);
        assert_eq!(all_hist.recent.len(), 2);
        assert_eq!(all_hist.recent[0].source, "radio");
        assert_eq!(all_hist.top_genres[0].1, 1);

        let recent_only = db.summarize_play_history(Some(1_700_005_000), 10).unwrap();
        assert_eq!(recent_only.total_plays, 1);
        assert_eq!(recent_only.recent[0].title, "Deep Space One");

        db.reset_tracks_play_count_batch(&[tid]).unwrap();
        let after_reset = db.summarize_play_history(None, 10).unwrap();
        assert_eq!(after_reset.total_plays, 1); // local track history cleared, radio preserved
        assert_eq!(db.load_all_tracks().unwrap()[0].play_count, 0);

        assert_eq!(db.load_lyrics_cache(tid).unwrap(), None);
        db.save_lyrics_cache(tid, "[00:01.00]Test line").unwrap();
        assert_eq!(
            db.load_lyrics_cache(tid).unwrap().as_deref(),
            Some("[00:01.00]Test line")
        );

        // Track deletion preserves remaining linked history via ON DELETE SET NULL:
        let ev2 = PlayHistoryRecord {
            track_id: Some(tid),
            artist: "Boards of Canada".into(),
            album_artist: None,
            title: "Aquarius".into(),
            album: Some("Music Has the Right to Children".into()),
            genre: None,
            duration_ms: 300_000,
            played_at_unix: 1_700_020_000,
            source: "local".into(),
            increment_track: true,
        };
        db.record_play_event(&ev2).unwrap();
        db.conn
            .execute("DELETE FROM tracks WHERE id = ?1", rusqlite::params![tid.0])
            .unwrap();
        let after_del = db.summarize_play_history(Some(1_700_015_000), 10).unwrap();
        assert_eq!(after_del.total_plays, 1);
        assert_eq!(after_del.recent[0].track_id, None);
        assert_eq!(after_del.recent[0].title, "Aquarius");
    }

    #[test]
    fn external_track_keeps_stats_across_library_promotion_and_demotion() {
        let mut db = LibraryDb::open_in_memory().unwrap();
        let mut ext = Track {
            id: TrackId(0),
            path: PathBuf::from("/external/album/01.flac"),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 500,
            modified_unix_secs: 100,
            added_unix_secs: 200,
            last_played_unix_secs: None,
            audio: AudioProperties::default(),
            replay_gain: ReplayGainInfo::default(),
            tags: TagMap::new(),
            rating: None,
            play_count: 0,
            in_library: false,
        };
        let tid = db.upsert_single_track(&ext).unwrap();
        db.increment_play_count(tid).unwrap();
        db.increment_play_count(tid).unwrap();
        db.set_track_rating(tid, Some(5)).unwrap();

        let loaded = db.load_all_tracks().unwrap();
        assert!(!loaded[0].in_library);
        assert_eq!(loaded[0].play_count, 2);
        assert_eq!(loaded[0].rating, Some(5));

        // Promoting via library scan preserves stats
        ext.in_library = true;
        db.upsert_single_track(&ext).unwrap();
        let promoted = db.load_all_tracks().unwrap();
        assert!(promoted[0].in_library);
        assert_eq!(promoted[0].play_count, 2);
        assert_eq!(promoted[0].rating, Some(5));

        // Re-upserting as external (e.g. dragged to playlist) does not demote
        ext.in_library = false;
        db.upsert_single_track(&ext).unwrap();
        assert!(db.load_all_tracks().unwrap()[0].in_library);

        // Removing its root demotes back to in_library = false while preserving stats
        let demoted_count = db
            .demote_tracks_outside_roots(&[PathBuf::from("/other_root")])
            .unwrap();
        assert_eq!(demoted_count, 1);
        let after_demote = db.load_all_tracks().unwrap();
        assert!(!after_demote[0].in_library);
        assert_eq!(after_demote[0].play_count, 2);
        assert_eq!(after_demote[0].rating, Some(5));

        // Batch rating and upsert work atomically
        let mut extra = ext.clone();
        extra.path = PathBuf::from("/external/album/02.flac");
        let tid2 = db.upsert_single_track(&extra).unwrap();
        db.set_tracks_rating_batch(&[tid, tid2], Some(3)).unwrap();
        let all = db.load_all_tracks().unwrap();
        assert!(all.iter().all(|t| t.rating == Some(3)));

        let subset = db.load_tracks_by_ids(&[tid2]).unwrap();
        assert_eq!(subset.len(), 1);
        assert_eq!(subset[0].id, tid2);
        assert_eq!(subset[0].rating, Some(3));
        assert!(db.load_tracks_by_ids(&[]).unwrap().is_empty());
    }

    #[test]
    fn save_playlist_prefix_diff_and_artwork_thumb_cache_roundtrip() {
        let mut db = LibraryDb::open_in_memory().unwrap();
        let make_t = |name: &str| Track {
            id: TrackId(0),
            path: PathBuf::from(format!("/m/{name}.flac")),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 100,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties::default(),
            replay_gain: ReplayGainInfo::default(),
            tags: TagMap::new(),
            rating: None,
            play_count: 0,
            in_library: true,
        };
        let t1 = db.upsert_single_track(&make_t("01")).unwrap();
        let t2 = db.upsert_single_track(&make_t("02")).unwrap();
        let t3 = db.upsert_single_track(&make_t("03")).unwrap();

        let mut pl = Playlist {
            id: PlaylistId(0),
            name: "List".into(),
            tracks: vec![t1, t2],
            active_index: None,
            auto_query: None,
        };
        pl.id = db.save_playlist(&pl).unwrap();
        assert_eq!(db.load_playlists().unwrap()[0].tracks, vec![t1, t2]);

        // Append t3
        pl.tracks.push(t3);
        db.save_playlist(&pl).unwrap();
        assert_eq!(db.load_playlists().unwrap()[0].tracks, vec![t1, t2, t3]);

        // Rename without item changes
        pl.name = "Renamed".into();
        db.save_playlist(&pl).unwrap();
        let loaded = db.load_playlists().unwrap();
        assert_eq!(loaded[0].name, "Renamed");
        assert_eq!(loaded[0].tracks, vec![t1, t2, t3]);

        // Truncate / middle edit
        pl.tracks = vec![t1, t3];
        db.save_playlist(&pl).unwrap();
        assert_eq!(db.load_playlists().unwrap()[0].tracks, vec![t1, t3]);

        // Artwork thumb cache honors signature matching
        db.save_artwork_thumb("alb:a\0b", 42, b"pngdata", Some([10, 20, 30]))
            .unwrap();
        assert_eq!(
            db.load_artwork_thumb("alb:a\0b", 42).unwrap(),
            Some((b"pngdata".to_vec(), Some([10, 20, 30])))
        );
        assert_eq!(db.load_artwork_thumb("alb:a\0b", 99).unwrap(), None);
    }

    #[test]
    fn pending_scrobbles_queue_roundtrip() {
        let mut db = LibraryDb::open_in_memory().unwrap();
        assert_eq!(db.pending_scrobble_count().unwrap(), 0);

        let id1 = db
            .enqueue_scrobble(&PendingScrobble {
                id: 0,
                artist: "Boards of Canada".into(),
                track: "Roygbiv".into(),
                album: Some("Music Has the Right to Children".into()),
                track_number: Some(4),
                duration_secs: Some(151),
                mbid: None,
                timestamp_unix: 1_700_000_010,
                attempts: 0,
                last_error: None,
                last_attempt_unix: None,
            })
            .unwrap();
        let id2 = db
            .enqueue_scrobble(&PendingScrobble {
                id: 0,
                artist: "Autechre".into(),
                track: "Bike".into(),
                album: Some("Incunabula".into()),
                track_number: Some(3),
                duration_secs: Some(477),
                mbid: Some("11111111-2222-3333-4444-555555555555".into()),
                timestamp_unix: 1_700_000_005,
                attempts: 0,
                last_error: None,
                last_attempt_unix: None,
            })
            .unwrap();

        assert_eq!(db.pending_scrobble_count().unwrap(), 2);
        let batch = db.load_pending_scrobbles(50).unwrap();
        assert_eq!(batch.len(), 2);
        assert_eq!(batch[0].id, id2);
        assert_eq!(batch[0].artist, "Autechre");
        assert_eq!(batch[1].id, id1);

        db.mark_scrobbles_failed(&[id2], "offline", 1_700_000_100)
            .unwrap();
        let batch2 = db.load_pending_scrobbles(50).unwrap();
        assert_eq!(batch2[0].attempts, 1);
        assert_eq!(batch2[0].last_error.as_deref(), Some("offline"));
        assert_eq!(batch2[0].last_attempt_unix, Some(1_700_000_100));

        db.delete_scrobbles(&[id1, id2]).unwrap();
        assert_eq!(db.pending_scrobble_count().unwrap(), 0);
    }

    struct TempDbFile(PathBuf);

    impl TempDbFile {
        fn new(label: &str) -> Self {
            static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kassette_rb_library_{label}_{}_{}.db",
                std::process::id(),
                n
            ));
            let _ = std::fs::remove_file(&path);
            Self(path)
        }
    }

    impl Drop for TempDbFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
            let _ = std::fs::remove_file(self.0.with_extension("db-wal"));
            let _ = std::fs::remove_file(self.0.with_extension("db-shm"));
        }
    }

    #[test]
    fn schema_version_initializes_and_rejects_future_versions() {
        let tmp = TempDbFile::new("schema_version");
        let db_path = &tmp.0;

        {
            let db = LibraryDb::open(db_path).unwrap();
            assert_eq!(db.schema_version().unwrap(), CURRENT_SCHEMA_VERSION);
            db.conn
                .pragma_update(None, "user_version", CURRENT_SCHEMA_VERSION + 998)
                .unwrap();
        }

        let err = match LibraryDb::open(db_path) {
            Err(err) => err,
            Ok(_) => panic!("opening newer database version must fail fast"),
        };
        assert!(matches!(
            err,
            LibraryError::UnsupportedSchemaVersion {
                found,
                supported,
            } if found == CURRENT_SCHEMA_VERSION + 998 && supported == CURRENT_SCHEMA_VERSION
        ));
    }

    #[test]
    fn legacy_unversioned_db_migrates_cleanly_without_data_loss() {
        let tmp = TempDbFile::new("legacy_unversioned");
        let db_path = &tmp.0;

        {
            let conn = rusqlite::Connection::open(db_path).unwrap();
            conn.execute_batch(
                "
                CREATE TABLE library_roots (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    path TEXT NOT NULL UNIQUE,
                    added_at INTEGER NOT NULL
                );
                CREATE TABLE tracks (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    root_id INTEGER,
                    path TEXT NOT NULL UNIQUE,
                    file_size INTEGER NOT NULL,
                    modified_unix INTEGER NOT NULL,
                    title TEXT,
                    artist TEXT,
                    album TEXT,
                    album_artist TEXT,
                    track_number INTEGER,
                    disc_number INTEGER,
                    date TEXT,
                    genre TEXT,
                    comment TEXT,
                    duration_ms INTEGER,
                    sample_rate INTEGER,
                    channels INTEGER,
                    bitrate INTEGER,
                    codec TEXT,
                    rg_track_gain REAL,
                    rg_track_peak REAL,
                    rg_album_gain REAL,
                    rg_album_peak REAL,
                    play_count INTEGER NOT NULL DEFAULT 0,
                    last_played_unix INTEGER,
                    rating INTEGER NOT NULL DEFAULT 0,
                    first_seen_unix INTEGER NOT NULL
                );
                INSERT INTO tracks (path, file_size, modified_unix, title, artist, first_seen_unix)
                VALUES ('/music/legacy.flac', 1234, 1700000000, 'Legacy Track', 'Old Artist', 1700000000);
                ",
            )
            .unwrap();
        }

        let db = LibraryDb::open(db_path).unwrap();
        assert_eq!(db.schema_version().unwrap(), CURRENT_SCHEMA_VERSION);

        let title: String = db
            .conn
            .query_row(
                "SELECT title FROM tracks WHERE path = '/music/legacy.flac'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(title, "Legacy Track");

        let play_history_exists: i64 = db
            .conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'play_history'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(play_history_exists, 1);
    }

    #[test]
    fn add_column_if_missing_is_idempotent() {
        let db = LibraryDb::open_in_memory().unwrap();
        assert!(
            db::add_column_if_missing(&db.conn, "tracks", "isrc", "TEXT").unwrap()
        );
        assert!(
            !db::add_column_if_missing(&db.conn, "tracks", "ISRC", "TEXT").unwrap()
        );
    }
}
