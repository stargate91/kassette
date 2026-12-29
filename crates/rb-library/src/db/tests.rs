use super::*;
use crate::{
    CURRENT_SCHEMA_VERSION, ENTITY_MATCH_FINGERPRINT, ENTITY_MATCH_MANUAL, LibraryError,
    PLAY_OUTCOME_COMPLETED, PLAY_OUTCOME_SKIPPED, PLAY_SYNC_PENDING, PendingScrobble,
    PlayHistoryRecord, TrackEntityLink,
};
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
        event_uid: None,
        track_id: Some(tid),
        artist: "Boards of Canada".into(),
        album_artist: Some("Boards of Canada".into()),
        title: "Roygbiv".into(),
        album: Some("Music Has the Right to Children".into()),
        genre: Some("IDM; Electronic".into()),
        recording_mbid: Some("11111111-1111-1111-1111-111111111111".into()),
        release_mbid: Some("22222222-2222-2222-2222-222222222222".into()),
        artist_mbids: Some(
            "33333333-3333-3333-3333-333333333333;44444444-4444-4444-4444-444444444444".into(),
        ),
        isrc: Some("GBBPW9800007".into()),
        duration_ms: 151_000,
        played_at_unix: 1_700_000_000,
        source: "local".into(),
        increment_track: true,
        ..Default::default()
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
        ..Default::default()
    };
    db.record_play_event(&ev1).unwrap();
    db.record_play_event(&ev1).unwrap(); // UNIQUE prevents duplicate row at same timestamp
    db.record_play_event(&ev_radio).unwrap();

    let all_hist = db.load_active_play_history(None).unwrap();
    assert_eq!(all_hist.len(), 2);
    assert_eq!(all_hist[0].source, "radio");
    assert_eq!(
        all_hist[1].recording_mbid.as_deref(),
        Some("11111111-1111-1111-1111-111111111111")
    );
    assert_eq!(
        all_hist[1].release_mbid.as_deref(),
        Some("22222222-2222-2222-2222-222222222222")
    );
    assert_eq!(
        all_hist[1].artist_mbids.as_deref(),
        Some("33333333-3333-3333-3333-333333333333;44444444-4444-4444-4444-444444444444")
    );
    assert_eq!(all_hist[1].isrc.as_deref(), Some("GBBPW9800007"));
    assert_eq!(all_hist[0].genre.as_deref(), Some("Ambient"));

    let recent_only = db.load_active_play_history(Some(1_700_005_000)).unwrap();
    assert_eq!(recent_only.len(), 1);
    assert_eq!(recent_only[0].title, "Deep Space One");

    db.reset_tracks_play_count_batch(&[tid]).unwrap();
    let after_reset = db.load_active_play_history(None).unwrap();
    assert_eq!(after_reset.len(), 1); // local track history cleared, radio preserved
    assert_eq!(db.load_all_tracks().unwrap()[0].play_count, 0);

    assert_eq!(db.load_lyrics_cache(tid).unwrap(), None);
    db.save_lyrics_cache(tid, "[00:01.00]Test line").unwrap();
    assert_eq!(
        db.load_lyrics_cache(tid).unwrap().as_deref(),
        Some("[00:01.00]Test line")
    );

    assert_eq!(db.load_track_fingerprint(tid).unwrap(), None);
    db.save_track_fingerprint(tid, Some("AQADtEmyJJKS")).unwrap();
    assert_eq!(
        db.load_track_fingerprint(tid).unwrap().as_deref(),
        Some("AQADtEmyJJKS")
    );
    // Re-upserting track without AcoustID tag preserves stored fingerprint:
    db.upsert_single_track(&reloaded[0]).unwrap();
    assert_eq!(
        db.load_track_fingerprint(tid).unwrap().as_deref(),
        Some("AQADtEmyJJKS")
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
        ..Default::default()
    };
    db.record_play_event(&ev2).unwrap();
    db.conn
        .execute("DELETE FROM tracks WHERE id = ?1", rusqlite::params![tid.0])
        .unwrap();
    let after_del = db.load_active_play_history(Some(1_700_015_000)).unwrap();
    assert_eq!(after_del.len(), 1);
    assert_eq!(after_del[0].track_id, None);
    assert_eq!(after_del[0].title, "Aquarius");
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
            "sonde_rb_library_{label}_{}_{}.db",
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
fn play_history_sync_tombstones_and_rating_lww_behave_cleanly() {
    let mut db = LibraryDb::open_in_memory().unwrap();
    let mut tags = TagMap::new();
    tags.add("ARTIST", "Artist");
    tags.add("TITLE", "Song");
    let track = Track {
        id: TrackId(0),
        path: PathBuf::from("/music/song.flac"),
        subsong_index: None,
        start_ms: None,
        end_ms: None,
        file_size: 100,
        modified_unix_secs: 100,
        added_unix_secs: 100,
        last_played_unix_secs: None,
        audio: AudioProperties::default(),
        replay_gain: ReplayGainInfo::default(),
        tags,
        rating: Some(3),
        play_count: 0,
        in_library: true,
    };
    let tid = db.upsert_single_track(&track).unwrap();
    assert!(db.load_track_rating_updated_unix(tid).unwrap().is_some());

    // Last-write-wins rating updates:
    assert!(
        db.set_track_rating_if_newer(tid, Some(5), 2_000_000_000)
            .unwrap()
    );
    assert_eq!(
        db.load_track_rating_updated_unix(tid).unwrap(),
        Some(2_000_000_000)
    );
    // Stale remote rating does not overwrite newer local rating:
    assert!(
        !db.set_track_rating_if_newer(tid, Some(1), 1_500_000_000)
            .unwrap()
    );
    assert_eq!(db.load_all_tracks().unwrap()[0].rating, Some(5));

    // Record two plays, sync one, soft-delete the other -> tombstone re-queues for sync:
    let ev1 = PlayHistoryRecord {
        track_id: Some(tid),
        artist: "Artist".into(),
        title: "Song A".into(),
        duration_ms: 120_000,
        played_at_unix: 1_700_000_001,
        source: "local".into(),
        ..Default::default()
    };
    let ev2 = PlayHistoryRecord {
        event_uid: Some("custom-uid-2".into()),
        track_id: Some(tid),
        artist: "Artist".into(),
        title: "Song B".into(),
        duration_ms: 140_000,
        played_at_unix: 1_700_000_002,
        source: "local".into(),
        ..Default::default()
    };
    db.record_play_event(&ev1).unwrap();
    db.record_play_event(&ev2).unwrap();

    let pending = db.load_pending_play_history_sync(50).unwrap();
    assert_eq!(pending.len(), 2);
    assert_eq!(pending[0].event_uid.len(), 36);
    assert_eq!(pending[1].event_uid, "custom-uid-2");

    let synced_uids: Vec<String> = pending.iter().map(|e| e.event_uid.clone()).collect();
    assert_eq!(db.mark_play_history_synced(&synced_uids).unwrap(), 2);
    assert!(db.load_pending_play_history_sync(50).unwrap().is_empty());

    // Soft delete hides from insights while staging tombstone with sync_state = 0:
    assert!(
        db.soft_delete_play_event("custom-uid-2", 1_700_000_500)
            .unwrap()
    );
    assert!(
        !db.soft_delete_play_event("custom-uid-2", 1_700_000_600)
            .unwrap()
    );

    let after_del = db.load_active_play_history(None).unwrap();
    assert_eq!(after_del.len(), 1);
    assert_eq!(after_del[0].title, "Song A");

    let tombstones = db.load_pending_play_history_sync(50).unwrap();
    assert_eq!(tombstones.len(), 1);
    assert_eq!(tombstones[0].event_uid, "custom-uid-2");
    assert_eq!(tombstones[0].sync_state, PLAY_SYNC_PENDING);
    assert_eq!(tombstones[0].deleted_at_unix, Some(1_700_000_500));
    assert_eq!(tombstones[0].updated_at_unix, Some(1_700_000_500));
}

#[test]
fn play_history_tracks_quality_context_outcome_upgrades_and_skips() {
    let mut db = LibraryDb::open_in_memory().unwrap();

    // 1. Initial partial play at 50% threshold in FLAC 24/96:
    db.record_play_event(&PlayHistoryRecord {
        event_uid: Some("uid-upgrade".into()),
        artist: "Boards of Canada".into(),
        title: "Music Is Math".into(),
        duration_ms: 320_000,
        listened_ms: 160_000,
        track_duration_ms: 320_000,
        outcome: PLAY_OUTCOME_PARTIAL.into(),
        codec: Some("FLAC".into()),
        sample_rate: Some(96_000),
        bit_depth: Some(24),
        played_at_unix: 1_700_001_000,
        source: "local".into(),
        ..Default::default()
    })
    .unwrap();

    // 2. Finalizing same event_uid at song completion updates listened_ms & outcome:
    db.record_play_event(&PlayHistoryRecord {
        event_uid: Some("uid-upgrade".into()),
        artist: "Boards of Canada".into(),
        title: "Music Is Math".into(),
        duration_ms: 320_000,
        listened_ms: 318_000,
        track_duration_ms: 320_000,
        outcome: PLAY_OUTCOME_COMPLETED.into(),
        codec: Some("FLAC".into()),
        sample_rate: Some(96_000),
        bit_depth: Some(24),
        played_at_unix: 1_700_001_160,
        source: "local".into(),
        ..Default::default()
    })
    .unwrap();

    // 3. Recording an early skip does not inflate total_plays or recent plays:
    db.record_play_event(&PlayHistoryRecord {
        event_uid: Some("uid-skip".into()),
        artist: "Skip Artist".into(),
        title: "Skipped Track".into(),
        duration_ms: 200_000,
        listened_ms: 4_500,
        track_duration_ms: 200_000,
        outcome: PLAY_OUTCOME_SKIPPED.into(),
        codec: Some("MP3".into()),
        sample_rate: Some(44_100),
        bit_depth: None,
        played_at_unix: 1_700_002_000,
        source: "local".into(),
        ..Default::default()
    })
    .unwrap();

    let active = db.load_active_play_history(None).unwrap();
    assert_eq!(active.len(), 2);
    assert_eq!(active[0].outcome, PLAY_OUTCOME_SKIPPED);
    assert_eq!(active[1].outcome, PLAY_OUTCOME_COMPLETED);
    assert_eq!(active[1].listened_ms, 318_000);
    assert_eq!(active[1].track_duration_ms, 320_000);
    assert_eq!(active[1].codec.as_deref(), Some("FLAC"));
    assert_eq!(active[1].sample_rate, Some(96_000));
    assert_eq!(active[1].bit_depth, Some(24));

    // Sync queue carries both completed and skipped events with full context:
    let pending = db.load_pending_play_history_sync(20).unwrap();
    assert_eq!(pending.len(), 2);
    assert_eq!(pending[1].outcome, PLAY_OUTCOME_SKIPPED);
    assert_eq!(pending[1].codec.as_deref(), Some("MP3"));
    assert_eq!(pending[1].sample_rate, Some(44_100));
}

#[test]
fn track_entity_links_resolve_untagged_plays_and_cascade_cleanly() {
    let mut db = LibraryDb::open_in_memory().unwrap();
    let make_untagged = |path: &str| Track {
        id: TrackId(0),
        path: PathBuf::from(path),
        subsong_index: None,
        start_ms: None,
        end_ms: None,
        file_size: 1000,
        modified_unix_secs: 100,
        added_unix_secs: 100,
        last_played_unix_secs: None,
        audio: AudioProperties::default(),
        replay_gain: ReplayGainInfo::default(),
        tags: TagMap::new(),
        rating: None,
        play_count: 0,
        in_library: true,
    };
    let tid_seed = db.upsert_single_track(&make_untagged("/seed/01.flac")).unwrap();
    let tid_override = db
        .upsert_single_track(&make_untagged("/seed/02.flac"))
        .unwrap();

    let seed_link = TrackEntityLink {
        track_id: tid_seed,
        canonical_recording_id: Some("rec-canon-1".into()),
        canonical_artist_ids: Some("art-canon-1;art-canon-2".into()),
        canonical_release_id: Some("rel-canon-1".into()),
        matched_by: ENTITY_MATCH_FINGERPRINT.into(),
        verified_at_unix: 1_700_005_000,
    };
    let override_link = TrackEntityLink {
        track_id: tid_override,
        canonical_recording_id: Some("rec-manual-2".into()),
        canonical_artist_ids: Some("art-manual-2".into()),
        canonical_release_id: Some("rel-manual-2".into()),
        matched_by: ENTITY_MATCH_MANUAL.into(),
        verified_at_unix: 1_700_005_100,
    };
    db.upsert_track_entity_links_batch(&[seed_link.clone(), override_link])
        .unwrap();

    let loaded = db.load_track_entity_link(tid_seed).unwrap().unwrap();
    assert_eq!(loaded, seed_link);
    assert_eq!(db.load_all_track_entity_links().unwrap().len(), 2);
    assert_eq!(db.load_linked_track_ids().unwrap().len(), 2);

    // Untagged archive FLAC inherits canonical IDs in play_history without touching the file:
    db.record_play_event(&PlayHistoryRecord {
        track_id: Some(tid_seed),
        artist: "Unknown".into(),
        title: "Track 01".into(),
        duration_ms: 210_000,
        played_at_unix: 1_700_006_000,
        source: "local".into(),
        increment_track: true,
        ..Default::default()
    })
    .unwrap();

    // Manual link overrides tag MBIDs when present:
    db.record_play_event(&PlayHistoryRecord {
        track_id: Some(tid_override),
        artist: "Artist".into(),
        title: "Track 02".into(),
        recording_mbid: Some("stale-tag-rec".into()),
        release_mbid: Some("stale-tag-rel".into()),
        duration_ms: 190_000,
        played_at_unix: 1_700_006_100,
        source: "local".into(),
        increment_track: true,
        ..Default::default()
    })
    .unwrap();

    let hist = db.load_active_play_history(None).unwrap();
    assert_eq!(hist.len(), 2);
    assert_eq!(hist[0].recording_mbid.as_deref(), Some("rec-manual-2"));
    assert_eq!(hist[0].release_mbid.as_deref(), Some("rel-manual-2"));
    assert_eq!(hist[0].artist_mbids.as_deref(), Some("art-manual-2"));
    assert_eq!(hist[1].recording_mbid.as_deref(), Some("rec-canon-1"));
    assert_eq!(
        hist[1].artist_mbids.as_deref(),
        Some("art-canon-1;art-canon-2")
    );
    assert_eq!(hist[1].release_mbid.as_deref(), Some("rel-canon-1"));

    // Deleting link removes only the link; deleting track cascades link while keeping history:
    assert!(db.delete_track_entity_link(tid_override).unwrap());
    assert_eq!(db.load_track_entity_link(tid_override).unwrap(), None);
    db.conn
        .execute("DELETE FROM tracks WHERE id = ?1", rusqlite::params![tid_seed.0])
        .unwrap();
    assert_eq!(db.load_track_entity_link(tid_seed).unwrap(), None);
}

#[test]
fn settings_playlist_tab_order_and_negative_cache_persist() {
    let mut db = LibraryDb::open_in_memory().unwrap();
    let lb_exists: i64 = db
        .conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'pending_lb_scrobbles'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(lb_exists, 0);

    db.save_settings_batch(&[("ui_state", "{\"volume\":0.5}"), ("playlist_columns", "[]")])
        .unwrap();
    assert_eq!(
        db.load_setting("ui_state").unwrap().as_deref(),
        Some("{\"volume\":0.5}")
    );

    let p1 = db
        .save_playlist(&Playlist {
            id: PlaylistId(0),
            name: "First".into(),
            tracks: Vec::new(),
            active_index: None,
            auto_query: None,
        })
        .unwrap();
    let p2 = db
        .save_playlist(&Playlist {
            id: PlaylistId(0),
            name: "Second".into(),
            tracks: Vec::new(),
            active_index: None,
            auto_query: None,
        })
        .unwrap();
    db.reorder_playlists(&[p2, p1]).unwrap();
    let loaded_pls = db.load_playlists().unwrap();
    assert_eq!(loaded_pls[0].id, p2);
    assert_eq!(loaded_pls[1].id, p1);

    db.record_negative_lookup("artist_art", "burial", 1000).unwrap();
    assert!(db.is_negative_lookup_cached("artist_art", "burial", 100, 1050).unwrap());
    assert!(!db.is_negative_lookup_cached("artist_art", "burial", 100, 1200).unwrap());
    let keys = db.load_negative_lookup_keys("artist_art", 100, 1050).unwrap();
    assert!(keys.contains("burial"));
    db.clear_negative_lookup("artist_art", "burial").unwrap();
    assert!(!db.is_negative_lookup_cached("artist_art", "burial", 100, 1050).unwrap());
}

#[test]
fn demote_removed_paths_handles_missing_files_and_folders_without_touching_neighbors() {
    let tmp = std::env::temp_dir().join(format!("sonde_demote_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let keep_dir = tmp.join("keep");
    let gone_dir = tmp.join("gone_album");
    std::fs::create_dir_all(&keep_dir).unwrap();
    let keep_file = keep_dir.join("01.flac");
    std::fs::write(&keep_file, b"ok").unwrap();

    let mk_track = |path: PathBuf, title: &str, artist: &str| {
        let mut tags = TagMap::new();
        tags.add("ARTIST", artist);
        tags.add("TITLE", title);
        Track {
            id: TrackId(0),
            path,
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 100,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties::default(),
            replay_gain: ReplayGainInfo::default(),
            tags,
            rating: None,
            play_count: 0,
            in_library: true,
        }
    };

    let mut db = LibraryDb::open_in_memory().unwrap();
    let t_keep = mk_track(keep_file.clone(), "Keep", "A");
    let t_gone_1 = mk_track(gone_dir.join("01.flac"), "Gone 1", "B");
    let t_gone_2 = mk_track(gone_dir.join("02.flac"), "Gone 2", "B");

    let id_keep = db.upsert_single_track(&t_keep).unwrap();
    let id_g1 = db.upsert_single_track(&t_gone_1).unwrap();
    let id_g2 = db.upsert_single_track(&t_gone_2).unwrap();

    // Passing both an existing file and a deleted directory must demote only the missing subtree.
    let demoted = db
        .demote_removed_paths(&[keep_file.clone(), gone_dir.clone()])
        .unwrap();
    assert_eq!(demoted.len(), 2);
    assert!(demoted.contains(&id_g1));
    assert!(demoted.contains(&id_g2));
    assert!(!demoted.contains(&id_keep));

    let all = db.load_all_tracks().unwrap();
    assert!(all.iter().find(|t| t.id == id_keep).unwrap().in_library);
    assert!(!all.iter().find(|t| t.id == id_g1).unwrap().in_library);
    assert!(!all.iter().find(|t| t.id == id_g2).unwrap().in_library);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn promote_saved_clip_persists_youtube_url_column_across_rescans() {
    let mut db = LibraryDb::open_in_memory().unwrap();
    let yt_url = "https://www.youtube.com/watch?v=dQw4w9WgXcQ";
    let mut yt_track = Track::new_stream(PathBuf::from(yt_url), Some("Clip Title"));
    yt_track.tags.set_single("YOUTUBE_URL", yt_url);
    yt_track.audio.codec = "YOUTUBE".into();

    let tid = db.upsert_single_track(&yt_track).unwrap();
    yt_track.id = tid;

    // Simulate saving clip to disk and promoting row while preserving YOUTUBE_URL.
    let local_path = PathBuf::from("C:/Music/yt/Clip Title.opus");
    yt_track.path = local_path.clone();
    yt_track.audio.codec = "OPUS".into();
    yt_track.in_library = true;
    db.promote_saved_clip(&yt_track).unwrap();

    let loaded = db.load_tracks_by_ids(&[tid]).unwrap();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].tags.get_first("YOUTUBE_URL"), Some(yt_url));

    // Simulate library rescan that reads local file without embedded YOUTUBE_URL tag:
    // tracks.youtube_url column must preserve YOUTUBE_URL across upsert_track_tx.
    let mut rescanned = loaded[0].clone();
    rescanned.tags = TagMap::new();
    rescanned.tags.set_single("TITLE", "Clip Title");
    db.upsert_single_track(&rescanned).unwrap();

    let reloaded = db.load_all_tracks().unwrap();
    let found = reloaded.iter().find(|t| t.id == tid).unwrap();
    assert_eq!(found.tags.get_first("YOUTUBE_URL"), Some(yt_url));
}

