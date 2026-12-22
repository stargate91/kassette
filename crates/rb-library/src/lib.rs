pub mod artist_art;
pub mod cover_art;
pub mod cue;
pub mod db;
pub mod file_ops;
pub mod m3u;
pub mod metadata;
pub mod scanner;
pub mod watcher;

pub use db::{LibraryDb, PendingScrobble};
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

        assert_eq!(db.load_lyrics_cache(tid).unwrap(), None);
        db.save_lyrics_cache(tid, "[00:01.00]Test line").unwrap();
        assert_eq!(
            db.load_lyrics_cache(tid).unwrap().as_deref(),
            Some("[00:01.00]Test line")
        );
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
}
