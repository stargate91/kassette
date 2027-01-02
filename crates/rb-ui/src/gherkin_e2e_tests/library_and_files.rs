use super::*;
use crate::actions::{LibraryActions, PlaylistActions, ToolActions};
use crate::modals::playlist_dialogs::{AutoplaylistDialog, show_autoplaylist_dialog};
use crate::tag_draft::TagEditDraft;
use rb_core::{Playlist, PlaylistId};
use rb_library::LibraryDb;
use rb_library::metadata::read_track_metadata;
use rb_services::play_tracker::CompletedPlay;

/// Feature: Library Scanning & Filesystem Watcher
/// Rule: Library rescans must preserve user history and reconcile concurrent filesystem changes
/// Scenario: Removing and re-adding a library root folder preserves play counts and ratings
#[test]
fn gherkin_10_remove_and_readd_root_preserves_history_and_rating() {
    let tmp = TempDir::new("g10");
    let music_root = tmp.path().join("music");
    let w1 = music_root.join("Artist/01 - Dawn.wav");
    let w2 = music_root.join("Artist/02 - Dusk.wav");
    write_wav_file(&w1, 44_100, 400, 440.0);
    write_wav_file(&w2, 44_100, 400, 554.37);

    let (mut app, ctx) = new_app(&tmp, false, None);
    app.trigger_rescan(vec![music_root.clone()]);
    assert!(wait_until(&mut app, &ctx, Duration::from_secs(6), |a| {
        !a.scanning && a.catalog.tracks.iter().filter(|t| t.in_library).count() == 2
    }));

    let tid1 = app.catalog.tracks[0].id;
    app.set_tracks_rating(&[tid1], Some(5));
    app.record_completed_play(CompletedPlay {
        event_uid: Some("g10-play-1".into()),
        track_id: Some(tid1),
        artist: "Artist".into(),
        album_artist: Some("Artist".into()),
        title: "Dawn".into(),
        album: Some("Album".into()),
        genre: Some("Rock".into()),
        recording_mbid: None,
        release_mbid: None,
        artist_mbids: None,
        isrc: None,
        duration_ms: 400,
        listened_ms: 400,
        track_duration_ms: 400,
        outcome: "completed",
        codec: Some("WAV".into()),
        sample_rate: Some(44_100),
        bit_depth: Some(16),
        source: "library",
        increment_track: true,
    });

    // Remove root via real DbWriteMsg path just like Preferences -> Remove Root.
    app.catalog.roots.retain(|r| r != &music_root);
    app.catalog.demote_outside_roots();
    app.write_db_sync({
        let r = music_root.clone();
        let rem = app.catalog.roots.clone();
        move |db| {
            db.remove_root(&r)?;
            db.demote_tracks_outside_roots(&rem)
        }
    })
    .unwrap();
    drop(app);

    // Restart app on same DB and re-add the root folder.
    let (mut app2, ctx2) = new_app(&tmp, false, None);
    app2.trigger_rescan(vec![music_root]);
    assert!(wait_until(&mut app2, &ctx2, Duration::from_secs(6), |a| {
        !a.scanning && a.catalog.tracks.iter().filter(|t| t.in_library).count() == 2
    }));

    let restored = app2.get_track(tid1).expect("track should retain its TrackId");
    assert_eq!(restored.rating, Some(5));
    assert_eq!(restored.play_count, 1);
    assert_eq!(app2.catalog.tracks.len(), 2, "must not duplicate tracks on re-add");
}

/// Feature: Library Scanning & Filesystem Watcher
/// Rule: Library rescans must preserve user history and reconcile concurrent filesystem changes
/// Scenario: New files copied into a watched folder during an active full rescan are still indexed
#[test]
fn gherkin_11_new_files_copied_during_active_full_rescan_are_indexed() {
    let tmp = TempDir::new("g11");
    let music_root = tmp.path().join("music");
    // Seed enough real WAV files so full scan takes non-zero time on worker thread.
    for i in 0..40 {
        write_wav_file(&music_root.join(format!("seed_{i:02}.wav")), 44_100, 120, 440.0);
    }

    let (mut app, ctx) = new_app(&tmp, false, None);
    app.trigger_rescan(vec![music_root.clone()]);
    assert!(app.scanning, "expected full rescan to be active");

    // User copies a new file into the watched library while the full scan is already running.
    let late_file = music_root.join("late_arrival.wav");
    write_wav_file(&late_file, 44_100, 200, 660.0);
    app.trigger_incremental_library_scan(vec![late_file.clone()]);

    assert!(wait_until(&mut app, &ctx, Duration::from_secs(10), |a| {
        !a.scanning
    }));

    // Give watcher/incremental a brief settle window as well.
    let found = wait_until(&mut app, &ctx, Duration::from_secs(2), |a| {
        a.catalog
            .tracks
            .iter()
            .any(|t| t.path.file_name().and_then(|s| s.to_str()) == Some("late_arrival.wav"))
    });
    assert!(
        found,
        "file copied during an active full rescan was dropped and never indexed (total tracks={})",
        app.catalog.tracks.len()
    );
}

/// Feature: Library Scanning & Filesystem Watcher
/// Rule: Corrupt or unreadable files must not abort scanning of valid neighbors
/// Scenario: Scanning a folder containing a zero-byte or truncated FLAC alongside valid tracks
#[test]
fn gherkin_12_corrupt_zero_byte_flac_does_not_abort_valid_neighbors() {
    let tmp = TempDir::new("g12");
    let root = tmp.path().join("album");
    write_wav_file(&root.join("01.wav"), 44_100, 300, 440.0);
    write_wav_file(&root.join("02.wav"), 44_100, 300, 550.0);
    std::fs::write(root.join("03_corrupt.flac"), b"").unwrap();

    let (mut app, ctx) = new_app(&tmp, false, None);
    app.trigger_rescan(vec![root]);

    let done = wait_until(&mut app, &ctx, Duration::from_secs(6), |a| !a.scanning);
    assert!(done);
    let lib_tracks: Vec<_> = app.catalog.tracks.iter().filter(|t| t.in_library).collect();
    assert_eq!(lib_tracks.len(), 2);
}

/// Feature: CUE Sheets & Virtual Sub-Tracks
/// Rule: CUE parsing must resolve companion files, legacy encodings, and missing audio targets gracefully
/// Scenario: CUE sheet referencing a WAV file resolves a companion FLAC with the same stem
#[test]
fn gherkin_13_cue_sheet_wav_ref_resolves_companion_flac() {
    let tmp = TempDir::new("g13");
    let root = tmp.path().join("cue_album");
    let flac = root.join("LiveSet.flac");
    write_flac_via_ffmpeg(&flac, 44_100, 1200, 440.0, "LiveSet", "Artist", "Live", 1);

    let cue = root.join("LiveSet.cue");
    std::fs::write(
        &cue,
        "PERFORMER \"Band\"\nTITLE \"Live Set\"\nFILE \"LiveSet.wav\" WAVE\n  TRACK 01 AUDIO\n    TITLE \"Intro\"\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    TITLE \"Finale\"\n    INDEX 01 00:00:45\n",
    )
    .unwrap();

    let (mut app, ctx) = new_app(&tmp, false, None);
    app.trigger_rescan(vec![root]);
    let done = wait_until(&mut app, &ctx, Duration::from_secs(6), |a| {
        !a.scanning && a.catalog.tracks.iter().filter(|t| t.subsong_index.is_some()).count() == 2
    });
    assert!(done, "CUE sub-tracks did not load: {:?}", app.console_log);

    let sub0 = app
        .catalog
        .tracks
        .iter()
        .find(|t| t.subsong_index == Some(1))
        .unwrap();
    assert_eq!(sub0.path, flac);
    assert_eq!(sub0.start_ms, Some(0));
    assert!(sub0.end_ms.unwrap_or(0) > 0);
}

/// Feature: CUE Sheets & Virtual Sub-Tracks
/// Rule: CUE parsing must resolve companion files, legacy encodings, and missing audio targets gracefully
/// Scenario: Legacy Windows-1252 or non-UTF-8 CUE sheet imports without crashing
#[test]
fn gherkin_14_legacy_non_utf8_cue_sheet_imports_without_crashing() {
    let tmp = TempDir::new("g14");
    let root = tmp.path().join("legacy_cue");
    write_wav_file(&root.join("Disc.wav"), 44_100, 1200, 440.0);

    // Build raw Windows-1252 bytes: "Caf\xe9 Track" (invalid UTF-8 0xE9).
    let mut raw = Vec::new();
    raw.extend_from_slice(b"PERFORMER \"Ren\xe9\"\r\nTITLE \"Caf\xe9 Mix\"\r\nFILE \"Disc.wav\" WAVE\r\n  TRACK 01 AUDIO\r\n    TITLE \"Entr\xe9e\"\r\n    INDEX 01 00:00:00\r\n");
    std::fs::write(root.join("Disc.cue"), raw).unwrap();

    let (mut app, ctx) = new_app(&tmp, false, None);
    app.trigger_rescan(vec![root]);
    let done = wait_until(&mut app, &ctx, Duration::from_secs(6), |a| !a.scanning);
    assert!(done);
    assert!(
        app.catalog
            .tracks
            .iter()
            .any(|t| t.subsong_index == Some(1) && t.in_library),
        "non-UTF-8 CUE failed to import"
    );
}

/// Feature: CUE Sheets & Virtual Sub-Tracks
/// Rule: CUE parsing must resolve companion files, legacy encodings, and missing audio targets gracefully
/// Scenario: Playing a CUE sub-track whose underlying image file was deleted fails cleanly
#[test]
fn gherkin_15_cue_pointing_to_deleted_audio_file_fails_cleanly() {
    let tmp = TempDir::new("g15");
    let root = tmp.path().join("broken_cue");
    let wav = root.join("Tape.wav");
    write_wav_file(&wav, 44_100, 1000, 440.0);
    std::fs::write(
        root.join("Tape.cue"),
        "TITLE \"Tape\"\nFILE \"Tape.wav\" WAVE\n  TRACK 01 AUDIO\n    TITLE \"Side A\"\n    INDEX 01 00:00:00\n",
    )
    .unwrap();

    let (mut app, ctx) = new_app(&tmp, false, None);
    app.trigger_rescan(vec![root]);
    assert!(wait_until(&mut app, &ctx, Duration::from_secs(6), |a| {
        !a.scanning && !a.catalog.tracks.is_empty()
    }));

    let sub_id = app.catalog.tracks[0].id;
    app.add_tracks_to_playlist_idx(0, vec![sub_id], true);
    std::fs::remove_file(&wav).unwrap();

    app.play_visible_row(0);
    let handled = wait_until(&mut app, &ctx, Duration::from_secs(3), |a| {
        a.active_playback_state() == PlaybackState::Stopped
            || a.console_log.iter().any(|l| l.contains("Playback error"))
    });
    assert!(handled, "playing deleted CUE target neither stopped nor logged error");
}

/// Feature: Playlists, Autoplaylists & Filtering
/// Rule: Autoplaylists and filtered views must enforce read-only structure and maintain undo integrity
/// Scenario: Dropping tracks into an Autoplaylist is rejected
#[test]
fn gherkin_16_dropping_tracks_into_autoplaylist_is_rejected() {
    let tmp = TempDir::new("g16");
    let (mut app, ctx) = new_app(&tmp, false, None);
    let mut t = make_track(tmp.path().join("a.wav"), "A", "A", "Alb", "Low", "Rock", 500, 44_100);
    t.rating = Some(1);
    let ids = seed_tracks_into_app(&mut app, vec![t]);

    let mut auto_pl = Playlist {
        id: PlaylistId(0),
        name: "Favorites".into(),
        tracks: Vec::new(),
        active_index: None,
        auto_query: Some("%rating% GREATER 3".into()),
    };
    auto_pl.id = app.write_db_sync({
        let c = auto_pl.clone();
        move |db| db.save_playlist(&c)
    }).unwrap();
    app.playlist.playlists.push(auto_pl);
    let auto_idx = app.playlist.playlists.len() - 1;
    app.refresh_autoplaylists();
    assert!(app.playlist.playlists[auto_idx].tracks.is_empty());

    PlaylistActions {
        drop_tracks_to_playlist: Some((Some(auto_idx), ids.clone(), None)),
        ..Default::default()
    }
    .apply(&mut app, &ctx, false);

    assert!(app.playlist.playlists[auto_idx].tracks.is_empty());
    assert!(
        app.console_log
            .iter()
            .any(|l| l.contains("Cannot add tracks to this playlist"))
    );
}

/// Feature: Playlists, Autoplaylists & Filtering
/// Rule: Autoplaylists and filtered views must enforce read-only structure and maintain undo integrity
/// Scenario: Invalid titlefmt query syntax prevents creating or saving an Autoplaylist
#[test]
fn gherkin_17_invalid_titlefmt_query_disables_autoplaylist_create() {
    let tmp = TempDir::new("g17");
    let (app, ctx) = new_app(&tmp, false, None);
    let tokens = default_tokens(&ctx, &app);

    let mut dlg = AutoplaylistDialog {
        open: true,
        editing_playlist_idx: None,
        name: "Broken".into(),
        query: "%artist% HAS (".into(),
    };
    let mut submitted = None;
    let _ = run_headless_ui_frame(&ctx, egui::RawInput::default(), |ui| {
        submitted = show_autoplaylist_dialog(ui.ctx(), &mut dlg, &app.catalog.tracks, &tokens);
    });
    assert!(submitted.is_none());
}

/// Feature: Playlists, Autoplaylists & Filtering
/// Rule: Autoplaylists and filtered views must enforce read-only structure and maintain undo integrity
/// Scenario: Active Facets filter or search query blocks destructive playlist reordering and removal
#[test]
fn gherkin_18_active_facets_or_search_blocks_reorder_and_removal() {
    let tmp = TempDir::new("g18");
    let (mut app, ctx) = new_app(&tmp, false, None);
    let tracks = vec![
        make_track(tmp.path().join("1.wav"), "A", "A", "Alb", "R1", "Rock", 500, 44_100),
        make_track(tmp.path().join("2.wav"), "A", "A", "Alb", "R2", "Rock", 500, 44_100),
        make_track(tmp.path().join("3.wav"), "B", "B", "Alb", "J1", "Jazz", 500, 44_100),
    ];
    let ids = seed_tracks_into_app(&mut app, tracks);

    LibraryActions {
        facet_select: Some((0, Some("Rock".into()))),
        ..Default::default()
    }
    .apply(&mut app);
    assert!(wait_until(&mut app, &ctx, Duration::from_secs(3), |a| {
        a.facets.has_active_filter() && a.playlist.visible_track_ids.len() == 2
    }));

    assert!(!app.manual_reorder_allowed());
    assert!(!app.can_remove_from_active_playlist());

    app.select_single_row(0);
    PlaylistActions {
        drag_drop_reorder: Some((0, 1)),
        remove_selected: true,
        ..Default::default()
    }
    .apply(&mut app, &ctx, false);

    assert_eq!(app.playlist.playlists[0].tracks, ids);
}

/// Feature: Playlists, Autoplaylists & Filtering
/// Rule: Autoplaylists and filtered views must enforce read-only structure and maintain undo integrity
/// Scenario: Deleting the currently playing playlist does not break active playback or next-track logic
#[test]
fn gherkin_19_deleting_currently_playing_playlist_keeps_playback_safe() {
    let tmp = TempDir::new("g19");
    let (mut app, ctx) = new_app(&tmp, false, None);
    let w1 = tmp.path().join("1.wav");
    let w2 = tmp.path().join("2.wav");
    write_wav_file(&w1, 44_100, 1500, 440.0);
    write_wav_file(&w2, 44_100, 1500, 550.0);
    let ids = seed_tracks_into_app(
        &mut app,
        vec![
            make_track(w1, "A", "A", "Alb", "One", "Rock", 1500, 44_100),
            make_track(w2, "A", "A", "Alb", "Two", "Rock", 1500, 44_100),
        ],
    );

    app.create_playlist_with_tracks("Roadtrip".into(), ids.clone());
    assert_eq!(app.playlist.active_idx, 1);
    app.play_visible_row(0);
    assert!(wait_until(&mut app, &ctx, Duration::from_secs(3), |a| {
        a.active_playback_state() == PlaybackState::Playing
    }));

    PlaylistActions {
        delete_playlist: Some(1),
        ..Default::default()
    }
    .apply(&mut app, &ctx, false);

    assert_eq!(app.playlist.playlists.len(), 1);
    assert_eq!(app.playlist.active_idx, 0);
    assert_eq!(app.active_playback_state(), PlaybackState::Playing);
    app.play_next();
    pump_once(&mut app, &ctx);
    assert!(app.playback.playing_track_id.is_some());
}

/// Feature: Playlists, Autoplaylists & Filtering
/// Rule: Autoplaylists and filtered views must enforce read-only structure and maintain undo integrity
/// Scenario: Undoing an accidental multi-track deletion restores exact order in UI and SQLite
#[test]
fn gherkin_20_undo_multi_track_deletion_persists_to_sqlite() {
    let tmp = TempDir::new("g20");
    let (mut app, ctx) = new_app(&tmp, false, None);
    let tracks: Vec<_> = (0..5)
        .map(|i| {
            make_track(
                tmp.path().join(format!("{i}.wav")),
                "A",
                "A",
                "Alb",
                &format!("T{i}"),
                "Pop",
                500,
                44_100,
            )
        })
        .collect();
    let ids = seed_tracks_into_app(&mut app, tracks);

    app.playlist.selected_rows.clear();
    for r in [1, 3, 4] {
        app.playlist.selected_rows.insert(r);
    }
    app.remove_selected_from_playlist();
    assert_eq!(app.playlist.playlists[0].tracks, vec![ids[0], ids[2]]);

    app.undo_playlist_edit();
    assert_eq!(app.playlist.playlists[0].tracks, ids);
    pump_once(&mut app, &ctx);
    drop(app);

    let db = LibraryDb::open(&tmp.path().join("library.db")).unwrap();
    let persisted = db.load_playlists().unwrap();
    assert_eq!(persisted[0].tracks, ids);
}

/// Feature: Metadata Tag Editing & Properties
/// Rule: Batch editing must preserve unedited mixed fields and handle OS file locks safely
/// Scenario: Batch editing Genre on an album preserves distinct Title and Track Number tags
#[test]
fn gherkin_21_batch_tag_edit_preserves_mixed_title_and_tracknumber() {
    let tmp = TempDir::new("g21");
    let mut paths = Vec::new();
    for i in 1..=3_u32 {
        let p = tmp.path().join(format!("0{i}.flac"));
        write_flac_via_ffmpeg(
            &p,
            44_100,
            400,
            440.0 + i as f32 * 50.0,
            &format!("Song {i}"),
            "Band",
            "Album X",
            i,
        );
        paths.push(p);
    }

    let (mut app, ctx) = new_app(&tmp, false, None);
    let tracks: Vec<_> = paths.iter().map(|p| read_track_metadata(p).unwrap()).collect();
    let ids = seed_tracks_into_app(&mut app, tracks);

    let loaded: Vec<_> = ids.iter().map(|id| app.get_track(*id).unwrap().clone()).collect();
    let mut draft = TagEditDraft::from_tracks(&loaded);
    assert!(draft.fields.iter().find(|f| f.key == "TITLE").unwrap().mixed);
    assert!(draft.fields.iter().find(|f| f.key == "TRACKNUMBER").unwrap().mixed);

    let genre = draft.fields.iter_mut().find(|f| f.key == "GENRE").unwrap();
    genre.value = "Post-Rock".into();
    genre.changed = true;
    draft.dirty = true;

    ToolActions {
        save_tags: Some(draft),
        ..Default::default()
    }
    .apply(&mut app);

    assert!(wait_until(&mut app, &ctx, Duration::from_secs(6), |a| {
        a.active_bg_jobs == 0
            && a.get_track(ids[0])
                .and_then(|t| t.tags.get_first("GENRE"))
                == Some("Post-Rock")
    }));

    for (i, p) in paths.iter().enumerate() {
        let disk = read_track_metadata(p).unwrap();
        assert_eq!(disk.tags.get_first("GENRE"), Some("Post-Rock"));
        assert_eq!(disk.tags.get_first("TITLE"), Some(format!("Song {}", i + 1).as_str()));
        assert_eq!(
            disk.tags.get_first("TRACKNUMBER").and_then(|s| s.split('/').next()),
            Some(format!("{}", i + 1).as_str())
        );
    }
}

/// Feature: Metadata Tag Editing & Properties
/// Rule: Batch editing must preserve unedited mixed fields and handle OS file locks safely
/// Scenario: Writing tags to a currently playing track handles file locks cleanly
#[test]
fn gherkin_22_editing_tags_on_currently_playing_track() {
    let tmp = TempDir::new("g22");
    let flac = tmp.path().join("playing.flac");
    write_flac_via_ffmpeg(&flac, 44_100, 3000, 440.0, "Playing", "Artist", "Alb", 1);

    let (mut app, ctx) = new_app(&tmp, false, None);
    let mut track = read_track_metadata(&flac).unwrap();
    track.in_library = true;
    let ids = seed_tracks_into_app(&mut app, vec![track]);
    app.play_visible_row(0);
    assert!(wait_until(&mut app, &ctx, Duration::from_secs(3), |a| {
        a.active_playback_state() == PlaybackState::Playing
    }));

    let t = app.get_track(ids[0]).unwrap().clone();
    let mut draft = TagEditDraft::from_tracks(&[t]);
    let aa = draft.fields.iter_mut().find(|f| f.key == "ALBUM ARTIST").unwrap();
    aa.value = "Updated Album Artist".into();
    aa.changed = true;
    draft.dirty = true;

    ToolActions {
        save_tags: Some(draft),
        ..Default::default()
    }
    .apply(&mut app);

    assert!(wait_until(&mut app, &ctx, Duration::from_secs(6), |a| {
        a.active_bg_jobs == 0
    }));

    // Verify file on disk is still readable & consistent with DB (no half-written corruption or silent desync).
    let on_disk = read_track_metadata(&flac).expect("FLAC corrupted on disk while editing during playback");
    let in_mem = app.get_track(ids[0]).unwrap();
    assert_eq!(
        on_disk.tags.get_first("ALBUM ARTIST"),
        in_mem.tags.get_first("ALBUM ARTIST"),
        "DB/memory tags diverged from disk file after tag edit during playback"
    );
}

/// Feature: Metadata Tag Editing & Properties
/// Rule: Multi-value tags round-trip cleanly between UI, file tags, and SQLite
/// Scenario: Multi-value Genre tags propagate as separate entries into Facets
#[test]
fn gherkin_23_multivalue_genre_roundtrips_into_facets() {
    let tmp = TempDir::new("g23");
    let flac = tmp.path().join("multi.flac");
    write_flac_via_ffmpeg(&flac, 44_100, 500, 440.0, "Synth", "Artist", "Alb", 1);

    let (mut app, ctx) = new_app(&tmp, false, None);
    let mut track = read_track_metadata(&flac).unwrap();
    track.in_library = true;
    let ids = seed_tracks_into_app(&mut app, vec![track]);
    let t = app.get_track(ids[0]).unwrap().clone();

    let mut draft = TagEditDraft::from_tracks(&[t]);
    let g = draft.fields.iter_mut().find(|f| f.key == "GENRE").unwrap();
    g.value = "Electronic; Ambient".into();
    g.changed = true;
    draft.dirty = true;

    ToolActions {
        save_tags: Some(draft),
        ..Default::default()
    }
    .apply(&mut app);

    assert!(wait_until(&mut app, &ctx, Duration::from_secs(6), |a| {
        a.active_bg_jobs == 0
            && a.get_track(ids[0])
                .and_then(|t| t.tags.get_first("GENRE"))
                .is_some()
    }));

    app.ensure_facets();
    let ready = wait_until(&mut app, &ctx, Duration::from_secs(4), |a| {
        !a.facets.cached_cols.is_empty() && a.facets.cached_cols[0].len() >= 2
    });
    assert!(
        ready,
        "Facets did not update with split multi-value genres: {:?}",
        app.facets.cached_cols
    );
    let vals: Vec<_> = app.facets.cached_cols[0]
        .iter()
        .map(|(v, _)| v.as_str())
        .collect();
    assert!(vals.contains(&"Electronic"));
    assert!(vals.contains(&"Ambient"));
}

/// Feature: Library Scanning & Filesystem Watcher
/// Rule: Adding a new library root must scan only the newly added folder rather than re-walking existing roots
/// Scenario: Adding a second root folder scans only its own files while preserving existing roots and tracks
#[test]
fn gherkin_11b_adding_second_root_scans_only_new_folder() {
    let tmp = TempDir::new("g11b");
    let root1 = tmp.path().join("music_a");
    let root2 = tmp.path().join("music_b");
    write_wav_file(&root1.join("a1.wav"), 44_100, 200, 440.0);
    write_wav_file(&root1.join("a2.wav"), 44_100, 200, 550.0);
    write_wav_file(&root2.join("b1.wav"), 44_100, 200, 660.0);

    let (mut app, ctx) = new_app(&tmp, false, None);
    app.trigger_rescan(vec![root1.clone()]);
    assert!(wait_until(&mut app, &ctx, Duration::from_secs(6), |a| {
        !a.scanning && a.catalog.tracks.iter().filter(|t| t.in_library).count() == 2
    }));

    let logs_before = app.console_log.len();
    app.trigger_rescan(vec![root2.clone()]);
    assert!(wait_until(&mut app, &ctx, Duration::from_secs(6), |a| {
        !a.scanning && a.catalog.tracks.iter().filter(|t| t.in_library).count() == 3
    }));

    assert_eq!(app.catalog.roots.len(), 2);
    let new_logs = &app.console_log[logs_before..];
    assert!(
        new_logs.iter().any(|l| l.contains("Scanning 1 root folder(s)...")),
        "expected only 1 root folder to be scanned, logs: {new_logs:?}"
    );
    assert!(
        new_logs.iter().any(|l| l.contains("Scan done: 1 files,")),
        "expected second scan to inspect only root2's 1 file, logs: {new_logs:?}"
    );
}

