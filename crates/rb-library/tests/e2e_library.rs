use rb_core::{AudioProperties, Playlist, PlaylistId, ReplayGainInfo, TagMap, Track, TrackId};
use rb_library::file_ops::{move_track_file, preview_target_path};
use rb_library::m3u::{export_m3u8, export_pls, load_playlist_file};
use rb_library::{
    LibraryDb, LibraryWatcher, PLAY_OUTCOME_COMPLETED, PlayHistoryRecord, is_fs_remove_or_rename,
};
use rb_titlefmt::TitleFormat;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "kassette_e2e_lib_{prefix}_{}_{}",
            std::process::id(),
            id
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Synthesizes a valid PCM16 stereo WAV file on disk with real audio samples.
fn write_wav_file(path: &Path, sample_rate: u32, duration_ms: u64, freq_hz: f32) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    let channels: u16 = 2;
    let total_frames = ((sample_rate as u64 * duration_ms) / 1000).max(1) as usize;
    let data_bytes = (total_frames * channels as usize * 2) as u32;
    let riff_size = 36 + data_bytes;

    let mut buf = Vec::with_capacity(44 + data_bytes as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&riff_size.to_le_bytes());
    buf.extend_from_slice(b"WAVEfmt ");
    buf.extend_from_slice(&16_u32.to_le_bytes());
    buf.extend_from_slice(&1_u16.to_le_bytes()); // PCM
    buf.extend_from_slice(&channels.to_le_bytes());
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&(sample_rate * channels as u32 * 2).to_le_bytes());
    buf.extend_from_slice(&(channels * 2).to_le_bytes());
    buf.extend_from_slice(&16_u16.to_le_bytes());
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());

    for i in 0..total_frames {
        let t = i as f32 / sample_rate as f32;
        let sample = (2.0 * std::f32::consts::PI * freq_hz * t).sin() * 0.4;
        let pcm = (sample * i16::MAX as f32) as i16;
        let bytes = pcm.to_le_bytes();
        buf.extend_from_slice(&bytes);
        buf.extend_from_slice(&bytes);
    }
    std::fs::write(path, buf).expect("write wav");
}

/// E2E-04: Removing a library root and later re-adding it preserves play history, rating,
/// and playlists without duplicating tracks.
#[test]
fn e2e_04_root_removal_and_readd_preserves_history_without_duplicates() {
    let tmp = TempDir::new("e2e04");
    let root = tmp.path().join("music");
    let wav1 = root.join("Artist A/01 - Alpha.wav");
    let wav2 = root.join("Artist A/02 - Beta.wav");
    write_wav_file(&wav1, 44100, 1200, 440.0);
    write_wav_file(&wav2, 44100, 1200, 554.37);

    let db_path = tmp.path().join("library.db");
    let mut db = LibraryDb::open(&db_path).unwrap();
    db.add_root(&root).unwrap();
    let stats1 = db.scan_directories(std::slice::from_ref(&root)).unwrap();
    assert_eq!(stats1.files_seen, 2);
    assert_eq!(stats1.tracks_updated, 2);

    let tracks1 = db.load_all_tracks().unwrap();
    assert_eq!(tracks1.len(), 2);
    let t1 = tracks1[0].id;
    let t2 = tracks1[1].id;

    // Record real play history + rating + playlist
    db.set_track_rating(t1, Some(5)).unwrap();
    db.record_play_event(&PlayHistoryRecord {
        track_id: Some(t1),
        artist: "Artist A".into(),
        title: "Alpha".into(),
        duration_ms: 1200,
        listened_ms: 1200,
        track_duration_ms: 1200,
        outcome: PLAY_OUTCOME_COMPLETED.into(),
        played_at_unix: 1_700_000_001,
        source: "local".into(),
        increment_track: true,
        ..Default::default()
    })
    .unwrap();

    let pl_id = db
        .save_playlist(&Playlist {
            id: PlaylistId(0),
            name: "Keepers".into(),
            tracks: vec![t1, t2],
            active_index: Some(0),
            auto_query: None,
        })
        .unwrap();

    // Remove root & demote
    db.remove_root(&root).unwrap();
    let demoted = db.demote_tracks_outside_roots(&[]).unwrap();
    assert_eq!(demoted, 2);
    let mid_tracks = db.load_all_tracks().unwrap();
    assert!(mid_tracks.iter().all(|t| !t.in_library));
    assert_eq!(db.load_active_play_history(None).unwrap().len(), 1);

    // Re-add root and rescan
    db.add_root(&root).unwrap();
    db.scan_directories(&[root]).unwrap();
    let final_tracks = db.load_all_tracks().unwrap();
    assert_eq!(final_tracks.len(), 2, "re-adding root must not duplicate tracks");
    assert!(final_tracks.iter().all(|t| t.in_library));

    let restored_t1 = final_tracks.iter().find(|t| t.id == t1).expect("same TrackId preserved");
    assert_eq!(restored_t1.rating, Some(5));
    assert_eq!(restored_t1.play_count, 1);

    let pls = db.load_playlists().unwrap();
    let keepers = pls.iter().find(|p| p.id == pl_id).unwrap();
    assert_eq!(keepers.tracks, vec![t1, t2]);
    assert_eq!(db.load_active_play_history(None).unwrap().len(), 1);
}

/// E2E-05: External rename/delete while LibraryWatcher is active and rescan runs;
/// deleted/moved-away paths should not linger as ghost library tracks after full rescan.
#[test]
fn e2e_05_watcher_external_rename_delete_reconciles_library() {
    let tmp = TempDir::new("e2e05");
    let root = tmp.path().join("library");
    let f1 = root.join("Album/01 - One.wav");
    let f2 = root.join("Album/02 - Two.wav");
    write_wav_file(&f1, 44100, 1000, 440.0);
    write_wav_file(&f2, 44100, 1000, 660.0);

    let db_path = tmp.path().join("library.db");
    let mut db = LibraryDb::open(&db_path).unwrap();
    db.add_root(&root).unwrap();
    db.scan_directories(std::slice::from_ref(&root)).unwrap();
    assert_eq!(db.load_all_tracks().unwrap().len(), 2);

    let watcher = LibraryWatcher::watch(std::slice::from_ref(&root)).unwrap();

    // External OS file mutations while scanning concurrently
    let prepared = db.prepare_scan_directories(std::slice::from_ref(&root)).unwrap();
    std::fs::remove_file(&f2).unwrap();
    let f1_renamed = root.join("Album/01 - One (Renamed).wav");
    std::fs::rename(&f1, &f1_renamed).unwrap();
    db.commit_prepared_scan(prepared).unwrap();

    // Give watcher up to 1.5s to observe FS remove/rename events
    let deadline = Instant::now() + Duration::from_millis(1500);
    let mut saw_fs_event = false;
    while Instant::now() < deadline {
        if let Ok(Ok(ev)) = watcher.events.recv_timeout(Duration::from_millis(100))
            && (is_fs_remove_or_rename(&ev) || !ev.paths.is_empty())
        {
            saw_fs_event = true;
            break;
        }
    }
    assert!(saw_fs_event, "LibraryWatcher should emit FS events on external rename/delete");

    // Trigger follow-up full rescan to reconcile DB with disk truth
    db.scan_directories(&[root]).unwrap();
    let after = db.load_all_tracks().unwrap();
    let in_lib: Vec<_> = after.iter().filter(|t| t.in_library).collect();

    assert!(
        in_lib.iter().any(|t| t.path == f1_renamed),
        "renamed file must be indexed in library"
    );
    assert!(
        !in_lib.iter().any(|t| t.path == f2),
        "deleted file {} must not remain in_library=true after full rescan",
        f2.display()
    );
    assert!(
        !in_lib.iter().any(|t| t.path == f1),
        "old pre-rename path {} must not remain as ghost track after full rescan",
        f1.display()
    );
}

/// E2E-06: CUE sheet with broken companion file, valid multi-track CUE, and inverted/overlapping INDEX 01 timestamps.
#[test]
fn e2e_06_cue_sheet_broken_ref_and_overlapping_timestamps() {
    let tmp = TempDir::new("e2e06");
    let root = tmp.path().join("cue_album");
    let wav_path = root.join("suite.wav");
    write_wav_file(&wav_path, 44100, 5000, 440.0);

    // Valid CUE referencing suite.flac (must fall back to suite.wav!)
    let valid_cue = root.join("suite.cue");
    std::fs::write(
        &valid_cue,
        r#"PERFORMER "Kraftwerk"
TITLE "Autobahn"
FILE "suite.flac" WAVE
  TRACK 01 AUDIO
    TITLE "Part 1"
    INDEX 01 00:00:00
  TRACK 02 AUDIO
    TITLE "Part 2"
    INDEX 01 00:02:00
"#,
    )
    .unwrap();

    // Broken CUE referencing non-existent file + overlapping/inverted timestamps in another CUE
    let broken_cue = root.join("broken.cue");
    std::fs::write(
        &broken_cue,
        r#"TITLE "Missing Audio"
FILE "does_not_exist.ape" WAVE
  TRACK 01 AUDIO
    TITLE "Ghost"
    INDEX 01 00:00:00
"#,
    )
    .unwrap();

    let overlap_wav = root.join("overlap.wav");
    write_wav_file(&overlap_wav, 44100, 5000, 523.25);
    let overlap_cue = root.join("overlap.cue");
    std::fs::write(
        &overlap_cue,
        r#"TITLE "Bad Timestamps"
FILE "overlap.wav" WAVE
  TRACK 01 AUDIO
    TITLE "Late Start"
    INDEX 01 00:03:00
  TRACK 02 AUDIO
    TITLE "Earlier Start"
    INDEX 01 00:01:00
"#,
    )
    .unwrap();

    let mut db = LibraryDb::open(&tmp.path().join("library.db")).unwrap();
    db.add_root(&root).unwrap();
    let stats = db.scan_directories(&[root]).unwrap();
    assert_eq!(stats.cue_tracks_added, 4);

    let tracks = db.load_all_tracks().unwrap();
    // suite.wav must NOT appear as a duplicate raw subsong_index=0 track
    let raw_suite: Vec<_> = tracks
        .iter()
        .filter(|t| t.path == wav_path && t.subsong_index.is_none())
        .collect();
    assert!(raw_suite.is_empty(), "CUE-backed WAV must not be duplicated as raw track");

    let suite_subs: Vec<_> = tracks
        .iter()
        .filter(|t| t.path == wav_path && t.subsong_index.is_some())
        .collect();
    assert_eq!(suite_subs.len(), 2);
    assert_eq!(suite_subs[0].start_ms, Some(0));
    assert_eq!(suite_subs[0].end_ms, Some(2000));

    // Check inverted CUE timestamps do not produce end_ms < start_ms or bogus huge durations
    let overlap_t1 = tracks
        .iter()
        .find(|t| t.path == overlap_wav && t.subsong_index == Some(1))
        .unwrap();
    if let (Some(s), Some(e)) = (overlap_t1.start_ms, overlap_t1.end_ms) {
        assert!(
            e >= s,
            "Overlapping CUE track produced inverted range start_ms={s} > end_ms={e}"
        );
    }
}

/// E2E-08: Disconnected external/network root directory must NOT silently wipe library tracks/playlists.
#[test]
fn e2e_08_disconnected_root_does_not_wipe_library_or_playlists() {
    let tmp = TempDir::new("e2e08");
    let root = tmp.path().join("external_usb");
    let wav = root.join("01 - Song.wav");
    write_wav_file(&wav, 44100, 1000, 440.0);

    let mut db = LibraryDb::open(&tmp.path().join("library.db")).unwrap();
    db.add_root(&root).unwrap();
    db.scan_directories(std::slice::from_ref(&root)).unwrap();
    let tracks_before = db.load_all_tracks().unwrap();
    assert_eq!(tracks_before.len(), 1);
    let tid = tracks_before[0].id;

    db.save_playlist(&Playlist {
        id: PlaylistId(0),
        name: "Roadtrip".into(),
        tracks: vec![tid],
        active_index: None,
        auto_query: None,
    })
    .unwrap();

    // Simulate unplugging USB drive (root folder completely gone)
    std::fs::remove_dir_all(&root).unwrap();
    assert!(!root.exists());

    let res = db.scan_directories(std::slice::from_ref(&root));
    assert!(res.is_ok(), "scanning missing root must not crash");
    let tracks_after = db.load_all_tracks().unwrap();
    assert_eq!(
        tracks_after.len(),
        1,
        "disconnected drive must not wipe DB tracks"
    );
    assert!(tracks_after[0].in_library);
    let pls = db.load_playlists().unwrap();
    assert_eq!(pls[0].tracks, vec![tid]);
}

/// E2E-26: M3U8 & PLS export/import with UTF-8 accents, CUE subtracks, HTTP URLs, and missing dead paths.
#[test]
fn e2e_26_m3u8_pls_utf8_http_and_missing_entries_roundtrip() {
    let tmp = TempDir::new("e2e26");
    let local_wav = tmp.path().join("Művész - Árvíztűrő.wav");
    write_wav_file(&local_wav, 44100, 1000, 440.0);

    let mut t_local = Track {
        id: TrackId(1),
        path: local_wav.clone(),
        subsong_index: None,
        start_ms: None,
        end_ms: None,
        file_size: 1000,
        modified_unix_secs: 0,
        added_unix_secs: 0,
        last_played_unix_secs: None,
        audio: AudioProperties {
            duration_ms: 185_000,
            ..Default::default()
        },
        replay_gain: ReplayGainInfo::default(),
        tags: TagMap::new(),
        rating: None,
        play_count: 0,
        in_library: true,
    };
    t_local.tags.set_single("ARTIST", "Björk");
    t_local.tags.set_single("TITLE", "Jóga (Árvíz)");

    let mut t_radio = Track::new_stream(
        PathBuf::from("https://icecast.example.org/ambient.opus"),
        Some("SomaFM"),
    );
    t_radio.id = TrackId(2);

    let m3u_path = tmp.path().join("mix_ékezetes.m3u8");
    export_m3u8(&m3u_path, &[t_local.clone(), t_radio.clone()]).unwrap();

    // Append a dead/missing file entry manually to simulate broken external playlist edit
    let mut raw = std::fs::read_to_string(&m3u_path).unwrap();
    raw.push_str("#EXTINF:90,Missing Ghost\n./non_existent_folder/ghost.flac\n");
    std::fs::write(&m3u_path, raw).unwrap();

    let loaded_m3u = load_playlist_file(&m3u_path).unwrap();
    assert_eq!(loaded_m3u.len(), 3);
    assert_eq!(loaded_m3u[0].path, local_wav);
    assert_eq!(loaded_m3u[0].title.as_deref(), Some("Björk - Jóga (Árvíz)"));
    assert_eq!(
        loaded_m3u[1].path,
        PathBuf::from("https://icecast.example.org/ambient.opus")
    );

    let pls_path = tmp.path().join("mix.pls");
    export_pls(&pls_path, &[t_local, t_radio]).unwrap();
    let loaded_pls = load_playlist_file(&pls_path).unwrap();
    assert_eq!(loaded_pls.len(), 2);
    assert_eq!(loaded_pls[0].path, local_wav);
    assert_eq!(
        loaded_pls[1].path,
        PathBuf::from("https://icecast.example.org/ambient.opus")
    );
}

/// E2E-30: Batch file rename/move with illegal Windows characters and colliding target destinations.
#[test]
fn e2e_30_file_rename_move_sanitizes_and_prevents_collision_overwrite() {
    let tmp = TempDir::new("e2e30");
    let src_dir = tmp.path().join("src");
    let out_dir = tmp.path().join("organized");
    let src1 = src_dir.join("01_studio.wav");
    let src2 = src_dir.join("02_live.wav");
    write_wav_file(&src1, 44100, 1000, 440.0);
    write_wav_file(&src2, 44100, 1200, 880.0);

    let mut tags = TagMap::new();
    tags.set_single("ARTIST", "AC/DC: Live?");
    tags.set_single("TITLE", "Thunder*struck <Remix>");

    let make_track = |id: i64, path: PathBuf| Track {
        id: TrackId(id),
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
        tags: tags.clone(),
        rating: None,
        play_count: 0,
        in_library: true,
    };

    let t1 = make_track(1, src1.clone());
    let t2 = make_track(2, src2.clone());
    let tf = TitleFormat::compile("%artist%/%title%").unwrap();

    let dest1 = preview_target_path(&t1, &out_dir, &tf);
    let dest2 = preview_target_path(&t2, &out_dir, &tf);

    let dest1_name = dest1.file_name().unwrap().to_string_lossy();
    for bad in ['<', '>', ':', '"', '|', '?', '*'] {
        assert!(!dest1_name.contains(bad), "illegal char {bad} survived in {dest1_name}");
    }

    move_track_file(&t1.path, &dest1).expect("first move must succeed");
    assert!(dest1.is_file());
    let orig_size_1 = std::fs::metadata(&dest1).unwrap().len();

    // Second track collides onto identical dest2 == dest1!
    // Must NOT silently overwrite dest1 and destroy track 1's audio data!
    if dest2 == dest1 {
        let res2 = move_track_file(&t2.path, &dest2);
        let size_after = std::fs::metadata(&dest1).unwrap().len();
        assert_eq!(
            size_after, orig_size_1,
            "collision overwrote first track's file!"
        );
        assert!(
            res2.is_err() || src2.is_file(),
            "colliding move_track_file silently succeeded and overwrote existing destination!"
        );
    }
}
