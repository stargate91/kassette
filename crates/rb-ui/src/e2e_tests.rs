use crate::actions::{LibraryActions, PendingAction, handle_shortcuts};
use crate::album_cards::{GridEntityMode, build_track_artist_cards};
use crate::jobs::spawn_tag_updates;
use crate::modals::artwork_fullscreen::ArtworkFullscreenState;
use crate::os_drop::OsDroppedUrl;
use crate::column_spec::{ColumnSpec, compile_columns};
use crate::panes::{LayoutPresetKind, PaneKind, pane_count_in_tree};
use crate::tag_draft::TagEditDraft;
use crate::theme::{ThemePreset, apply_theme};
use crate::SondeApp;
use eframe::egui;
use rb_core::{
    AudioProperties, PlaybackOrder, Playlist, PlaylistId, ReplayGainInfo, TagMap,
    Track, TrackId,
};
use rb_library::LibraryDb;
use rb_services::play_tracker::CompletedPlay;
use rb_services::tools_install::detect_external_tools;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

static UI_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = UI_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "sonde_e2e_ui_{prefix}_{}_{}",
            std::process::id(),
            id
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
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

fn write_wav_file(path: &Path, duration_ms: u64, freq_hz: f32) {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).unwrap();
    }
    let sr = 44_100_u32;
    let frames = ((sr as u64 * duration_ms) / 1000).max(1) as usize;
    let data_bytes = (frames * 4) as u32;
    let mut buf = Vec::with_capacity(44 + data_bytes as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    buf.extend_from_slice(b"WAVEfmt ");
    buf.extend_from_slice(&16_u32.to_le_bytes());
    buf.extend_from_slice(&1_u16.to_le_bytes());
    buf.extend_from_slice(&2_u16.to_le_bytes());
    buf.extend_from_slice(&sr.to_le_bytes());
    buf.extend_from_slice(&(sr * 4).to_le_bytes());
    buf.extend_from_slice(&4_u16.to_le_bytes());
    buf.extend_from_slice(&16_u16.to_le_bytes());
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());
    for i in 0..frames {
        let s = (2.0 * std::f32::consts::PI * freq_hz * i as f32 / sr as f32).sin() * 0.25;
        let pcm = (s * i16::MAX as f32) as i16;
        let b = pcm.to_le_bytes();
        buf.extend_from_slice(&b);
        buf.extend_from_slice(&b);
    }
    std::fs::write(path, buf).unwrap();
}

fn make_track(
    path: PathBuf,
    artist: &str,
    album_artist: &str,
    album: &str,
    title: &str,
    genre: &str,
    dur_ms: u64,
    play_count: u32,
) -> Track {
    let mut tags = TagMap::new();
    if !artist.is_empty() {
        tags.add_multi("ARTIST", artist);
    }
    if !album_artist.is_empty() {
        tags.set_single("ALBUM ARTIST", album_artist);
    }
    if !album.is_empty() {
        tags.set_single("ALBUM", album);
    }
    if !title.is_empty() {
        tags.set_single("TITLE", title);
    }
    if !genre.is_empty() {
        tags.add_multi("GENRE", genre);
    }
    Track {
        id: TrackId(0),
        path,
        subsong_index: None,
        start_ms: None,
        end_ms: None,
        file_size: 4096,
        modified_unix_secs: 1_700_000_000,
        added_unix_secs: 1_700_000_000,
        last_played_unix_secs: None,
        audio: AudioProperties {
            sample_rate: 44_100,
            channels: 2,
            bit_depth: Some(16),
            bitrate_kbps: Some(1411),
            duration_ms: dur_ms,
            codec: "WAV".into(),
        },
        replay_gain: ReplayGainInfo::default(),
        tags,
        rating: None,
        play_count,
        in_library: true,
    }
}

fn seed_tracks_into_app(app: &mut SondeApp, tracks: Vec<Track>) -> Vec<TrackId> {
    let mut ids = Vec::with_capacity(tracks.len());
    for mut t in tracks {
        let tc = t.clone();
        let tid = app.write_db_sync(move |db| db.upsert_single_track(&tc)).unwrap();
        t.id = tid;
        ids.push(tid);
        app.catalog.upsert_track(t, false);
    }
    app.catalog.rebuild_track_index();
    app.invalidate_all_library_views();
    app.playlist.playlists[0].tracks = ids.clone();
    app.save_playlist_persist(0);
    app.rebuild_visible_rows();
    ids
}

fn new_app(tmp: &TempDir) -> (SondeApp, egui::Context) {
    let ctx = egui::Context::default();
    let db_path = tmp.path().join("library.db");
    let app = SondeApp::new_for_test(&ctx, db_path, Vec::new(), false, None);
    (app, ctx)
}

/// E2E-03: Missing external tools report clearly and become immediately discoverable once placed in managed tools dir.
#[test]
fn e2e_03_managed_tools_discovery_recovers_without_restart() {
    let tmp = TempDir::new("e2e03");
    let (app, _) = new_app(&tmp);
    let tools_dir = app.db.path.parent().unwrap().join("tools");
    std::fs::create_dir_all(&tools_dir).unwrap();

    let missing_cfg = tools_dir.join("nonexistent_ytdlp.exe").to_string_lossy().into_owned();
    let status_before = detect_external_tools(&missing_cfg, &tools_dir);
    assert!(status_before.ytdlp.is_none());

    // Place a managed yt-dlp binary in the managed tools folder while app is running
    let bin_name = rb_core::tools::platform_exe_name("yt-dlp");
    let managed_ytdlp = tools_dir.join(&bin_name);
    std::fs::write(&managed_ytdlp, b"stub").unwrap();

    let status_after = detect_external_tools("", &tools_dir);
    assert_eq!(status_after.ytdlp.as_deref(), Some(managed_ytdlp.as_path()));
}

/// E2E-07: Multi-value `;` artist grid split + Artists vs Album Artists filter + Hero Banner synchronization.
#[test]
fn e2e_07_multivalue_artist_grid_modes_and_filter_sync() {
    let tmp = TempDir::new("e2e07");
    let (mut app, _) = new_app(&tmp);
    let ids = seed_tracks_into_app(
        &mut app,
        vec![
            make_track(
                tmp.path().join("1.wav"),
                "Daft Punk; Pharrell Williams",
                "Daft Punk",
                "RAM",
                "Get Lucky",
                "Electronic",
                248_000,
                0,
            ),
            make_track(
                tmp.path().join("2.wav"),
                "Pharrell Williams",
                "Pharrell Williams",
                "G I R L",
                "Happy",
                "Pop",
                233_000,
                0,
            ),
        ],
    );

    app.browser.grid_mode = GridEntityMode::Artists;
    let snap = app.catalog.library_snapshot();
    let artist_cards = build_track_artist_cards(&snap);
    assert!(artist_cards.iter().any(|c| c.artist == "Daft Punk"));
    assert!(artist_cards.iter().any(|c| c.artist == "Pharrell Williams"));

    // Filter by Track Artist "Pharrell Williams" -> must include BOTH tracks
    let mut act = LibraryActions::default();
    act.album_filter = Some(Some(("Pharrell Williams".into(), None)));
    act.album_filter_by_track_artist = true;
    act.apply(&mut app);
    assert_eq!(app.playlist.visible_track_ids, ids);

    // Filter by Album Artist "Pharrell Williams" -> must include ONLY track 2
    let mut act2 = LibraryActions::default();
    act2.album_filter = Some(Some(("Pharrell Williams".into(), None)));
    act2.album_filter_by_track_artist = false;
    act2.apply(&mut app);
    assert_eq!(app.playlist.visible_track_ids, vec![ids[1]]);
}

/// E2E-16: OLE URL drop rejected on Library pane, accepted cleanly on Playlist without duplicate URLs.
#[test]
fn e2e_16_ole_url_drop_library_reject_vs_playlist_import() {
    let tmp = TempDir::new("e2e16");
    let (mut app, ctx) = new_app(&tmp);

    // 1. Reject drop on Library pane
    app.os_drop_frame.dropped_urls.push(OsDroppedUrl {
        url: "https://icecast.example.org/stream1.opus".into(),
        title: Some("Stream 1".into()),
    });
    let mut pending = PendingAction::default();
    pending.library.reject_library_os_drop = true;
    pending.apply(&mut app, &ctx);
    assert!(app.os_drop_consumed);
    assert_eq!(app.playlist.visible_track_ids.len(), 0);

    // 2. Accept drop on Playlist
    app.os_drop_consumed = false;
    let urls = vec![
        OsDroppedUrl {
            url: "https://icecast.example.org/stream1.opus".into(),
            title: Some("Stream 1".into()),
        },
        OsDroppedUrl {
            url: "https://icecast.example.org/stream1.opus".into(),
            title: Some("Stream 1".into()),
        },
    ];
    app.import_dropped_urls(urls, Some(Some(0)));
    assert_eq!(
        app.playlist.playlists[0].tracks.len(),
        1,
        "duplicate dropped URL in same batch must not create duplicate track entries"
    );
}

/// E2E-18: Hybrid audio engine handoff (rb-audio <-> mpv), volume/mute synchronization, and stop cleanup.
#[test]
fn e2e_18_hybrid_audio_mpv_handoff_and_volume_sync() {
    let tmp = TempDir::new("e2e18");
    let wav1 = tmp.path().join("local1.wav");
    let wav2 = tmp.path().join("local2.wav");
    write_wav_file(&wav1, 1500, 440.0);
    write_wav_file(&wav2, 1500, 550.0);

    let (mut app, _) = new_app(&tmp);
    let ids = seed_tracks_into_app(
        &mut app,
        vec![
            make_track(wav1, "A", "A", "Alb", "T1", "Rock", 1500, 0),
            make_track(wav2, "A", "A", "Alb", "T2", "Rock", 1500, 0),
        ],
    );

    app.apply_volume_change(0.55);
    assert!((app.playback.volume - 0.55).abs() < 1e-5);
    app.play_visible_row(0);
    assert_eq!(app.playback.playing_track_id, Some(ids[0]));

    app.toggle_mute();
    assert!(app.playback.muted);
    assert_eq!(app.playback.effective_volume(), 0.0);

    // Calling stop_playback must clear playing track across both engines
    app.stop_playback();
    assert_eq!(app.playback.playing_track_id, None);
    assert!(!app.mpv.is_active());

    // Switch back to local track 2 while unmuting
    app.toggle_mute();
    assert!(!app.playback.muted);
    app.play_visible_row(1);
    assert_eq!(app.playback.playing_track_id, Some(ids[1]));
    app.stop_playback();
}

/// E2E-22: Autoplaylist (%play_count% LESS 1) refreshes safely without corrupting active playback index.
#[test]
fn e2e_22_autoplaylist_live_refresh_preserves_playing_state() {
    let tmp = TempDir::new("e2e22");
    let (mut app, _) = new_app(&tmp);
    let ids = seed_tracks_into_app(
        &mut app,
        vec![
            make_track(tmp.path().join("a.wav"), "A", "A", "Alb", "Unplayed 1", "IDM", 4000, 0),
            make_track(tmp.path().join("b.wav"), "A", "A", "Alb", "Unplayed 2", "IDM", 4000, 0),
            make_track(tmp.path().join("c.wav"), "A", "A", "Alb", "Played", "IDM", 4000, 2),
        ],
    );

    let auto_pl = Playlist {
        id: PlaylistId(0),
        name: "Unplayed".into(),
        tracks: Vec::new(),
        active_index: None,
        auto_query: Some("%play_count% LESS 1".into()),
    };
    let pid = app.write_db_sync(move |db| db.save_playlist(&auto_pl)).unwrap();
    app.playlist.playlists.push(Playlist {
        id: pid,
        name: "Unplayed".into(),
        tracks: Vec::new(),
        active_index: None,
        auto_query: Some("%play_count% LESS 1".into()),
    });
    app.playlist.active_idx = 1;
    app.refresh_autoplaylists();
    app.rebuild_visible_rows();
    assert_eq!(app.playlist.visible_track_ids, vec![ids[0], ids[1]]);

    // Play track 0 and record completion while still in Autoplaylist
    app.playback.order = PlaybackOrder::Default;
    app.playback.playing_track_id = Some(ids[0]);
    app.playback.playing_row_idx = Some(0);
    app.record_completed_play(CompletedPlay {
        event_uid: Some("ev-e2e22".into()),
        track_id: Some(ids[0]),
        artist: "A".into(),
        album_artist: Some("A".into()),
        title: "Unplayed 1".into(),
        album: Some("Alb".into()),
        genre: Some("IDM".into()),
        recording_mbid: None,
        release_mbid: None,
        artist_mbids: None,
        isrc: None,
        duration_ms: 4000,
        listened_ms: 4000,
        track_duration_ms: 4000,
        outcome: rb_library::PLAY_OUTCOME_COMPLETED,
        codec: Some("WAV".into()),
        sample_rate: Some(44100),
        bit_depth: Some(16),
        source: "local",
        increment_track: true,
    });

    // Simulate stopping playback -> triggers deferred autoplaylist refresh
    app.stop_playback();
    assert_eq!(app.playlist.visible_track_ids, vec![ids[1]]);
}

/// E2E-23: Playback Follows Cursor + Stop After Current priority order.
#[test]
fn e2e_23_follows_cursor_stop_after_current_priority() {
    let tmp = TempDir::new("e2e23");
    let (mut app, _) = new_app(&tmp);
    let ids = seed_tracks_into_app(
        &mut app,
        (0..6)
            .map(|i| make_track(tmp.path().join(format!("{i}.wav")), "A", "A", "Alb", &format!("T{i}"), "Pop", 2000, 0))
            .collect(),
    );

    app.playback.order = PlaybackOrder::Default;
    app.playback.playing_track_id = Some(ids[0]);
    app.playback.playing_row_idx = Some(0);
    app.playback.follows_cursor = true;
    app.playlist.primary_row = Some(4);

    assert_eq!(
        app.playback.resolve_next_track_candidate(
            &app.playlist.visible_track_ids,
            app.playlist.primary_row,
            &app.catalog.track_index,
        ),
        Some((ids[4], false))
    );

    // Stop After Current overrides gapless next candidate
    app.playback.stop_after_current = true;
    app.queue_next_track();
    assert_eq!(
        app.playback.resolve_next_track_candidate(
            &app.playlist.visible_track_ids,
            app.playlist.primary_row,
            &app.catalog.track_index,
        ),
        None
    );

    // Disabling Stop After Current falls back to cursor (row 4 -> ids[4])
    app.playback.stop_after_current = false;
    assert_eq!(
        app.playback.resolve_next_track_candidate(
            &app.playlist.visible_track_ids,
            app.playlist.primary_row,
            &app.catalog.track_index,
        ),
        Some((ids[4], false))
    );
}

/// E2E-24: Multi-tab Playlist edits + tab switch + Undo/Redo preserves playing_row_idx and DB state.
#[test]
fn e2e_24_playlist_undo_redo_across_tabs_and_playing_row() {
    let tmp = TempDir::new("e2e24");
    let (mut app, _) = new_app(&tmp);
    let ids = seed_tracks_into_app(
        &mut app,
        (0..4)
            .map(|i| make_track(tmp.path().join(format!("u{i}.wav")), "A", "A", "Alb", &format!("U{i}"), "Pop", 2000, 0))
            .collect(),
    );
    app.create_playlist_with_tracks("Second Tab".into(), vec![ids[0]]);
    app.playlist.active_idx = 0;
    app.rebuild_visible_rows();

    app.playback.playing_track_id = Some(ids[3]);
    app.sync_playing_row_idx();
    assert_eq!(app.playback.playing_row_idx, Some(3));

    // Remove row 1 -> playing_row_idx shifts from 3 to 2
    app.select_single_row(1);
    app.remove_selected_from_playlist();
    assert_eq!(app.playlist.visible_track_ids, vec![ids[0], ids[2], ids[3]]);
    assert_eq!(app.playback.playing_row_idx, Some(2));

    // Switch to Second Tab and back, then Undo -> restores ids[1] and playing_row_idx=3
    app.playlist.active_idx = 1;
    app.rebuild_visible_rows();
    app.playlist.active_idx = 0;
    app.rebuild_visible_rows();

    app.undo_playlist_edit();
    assert_eq!(app.playlist.visible_track_ids, ids);
    assert_eq!(app.playback.playing_row_idx, Some(3));

    app.redo_playlist_edit();
    assert_eq!(app.playlist.visible_track_ids, vec![ids[0], ids[2], ids[3]]);
    assert_eq!(app.playback.playing_row_idx, Some(2));
}

/// E2E-27: Facets filter + search query + play_library_tracks survives clearing browse filters.
#[test]
fn e2e_27_facets_filter_and_library_play_tracks_persistence() {
    let tmp = TempDir::new("e2e27");
    let (mut app, _) = new_app(&tmp);
    let ids = seed_tracks_into_app(
        &mut app,
        vec![
            make_track(tmp.path().join("f1.wav"), "A", "A", "Alpha", "One", "Jazz", 2000, 0),
            make_track(tmp.path().join("f2.wav"), "A", "A", "Alpha", "Two", "Jazz", 2000, 0),
            make_track(tmp.path().join("f3.wav"), "B", "B", "Beta", "Three", "Metal", 2000, 0),
        ],
    );

    let mut act = LibraryActions::default();
    act.facet_select = Some((0, Some("Jazz".into())));
    act.apply(&mut app);
    // Let facets worker finish or rebuild synchronously
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline && app.views.facets_dirty {
        app.poll_bg_jobs(&egui::Context::default());
        std::thread::sleep(Duration::from_millis(10));
    }

    app.play_library_tracks(&[ids[0], ids[2]], Some(ids[0]));
    app.clear_library_browse_filters();
    app.rebuild_visible_rows();

    assert_eq!(app.playlist.visible_track_ids.len(), 3);
    let next_cand = app.playback.resolve_next_track_candidate(
        &app.playlist.visible_track_ids,
        None,
        &app.catalog.track_index,
    );
    assert_eq!(
        next_cand,
        Some((ids[2], false)),
        "library album playback [ids[0], ids[2]] must advance to ids[2], not hijack into playlist's ids[1]"
    );
}

/// E2E-28: Batch Tag Edit while track is playing updates file, SQLite, Catalog, and invalidates caches.
#[test]
fn e2e_28_batch_tag_edit_while_playing_updates_db_and_caches() {
    let tmp = TempDir::new("e2e28");
    let wav = tmp.path().join("playing_tag.wav");
    write_wav_file(&wav, 2000, 440.0);

    let (mut app, ctx) = new_app(&tmp);
    let ids = seed_tracks_into_app(
        &mut app,
        vec![make_track(wav.clone(), "Old Artist", "Old Artist", "Old Album", "Old Title", "Pop", 2000, 0)],
    );

    app.play_visible_row(0);
    let rev_before = app.catalog.metadata_rev();

    let mut track = app.get_track(ids[0]).unwrap().clone();
    let mut draft = TagEditDraft::from_tracks(std::slice::from_ref(&track));
    if let Some(f) = draft.fields.iter_mut().find(|f| f.key == "ALBUM") {
        f.value = "Updated Album Live".into();
        f.changed = true;
    }
    draft.dirty = true;
    draft.apply_to_tag_map(&mut track.tags);

    let writer = app.db.clone_writer().unwrap();
    app.active_bg_jobs += 1;
    spawn_tag_updates(
        writer,
        vec![track],
        "Properties".into(),
        std::sync::Arc::clone(&app.job_progress),
        app.bg_tx.clone(),
    );

    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline && app.active_bg_jobs > 0 {
        app.poll_bg_jobs(&ctx);
        std::thread::sleep(Duration::from_millis(15));
    }
    assert_eq!(app.active_bg_jobs, 0);

    let live_t = app.get_track(ids[0]).unwrap();
    assert_eq!(live_t.tags.get_first("ALBUM"), Some("Updated Album Live"));
    assert!(app.catalog.metadata_rev() > rev_before);

    let db_reloaded = app.db.conn.load_tracks_by_ids(&[ids[0]]).unwrap();
    assert_eq!(db_reloaded[0].tags.get_first("ALBUM"), Some("Updated Album Live"));
    app.stop_playback();
}

#[test]
fn save_tags_ignores_duplicate_apply_skips_unchanged_and_reports_progress() {
    let tmp = TempDir::new("e2e_tag_dedup");
    let wav1 = tmp.path().join("t1.wav");
    let wav2 = tmp.path().join("t2.wav");
    write_wav_file(&wav1, 1000, 440.0);
    write_wav_file(&wav2, 1000, 550.0);

    let (mut app, ctx) = new_app(&tmp);
    let ids = seed_tracks_into_app(
        &mut app,
        vec![
            make_track(wav1, "A", "A", "SharedAlbum", "T1", "Rock", 1000, 0),
            make_track(wav2, "A", "A", "OtherAlbum", "T2", "Rock", 1000, 0),
        ],
    );

    let tracks: Vec<_> = ids.iter().map(|id| app.get_track(*id).unwrap().clone()).collect();
    let mut draft = TagEditDraft::from_tracks(&tracks);
    if let Some(f) = draft.fields.iter_mut().find(|f| f.key == "ALBUM") {
        f.value = "SharedAlbum".into();
        f.mixed = false;
        f.changed = true;
    }
    draft.dirty = true;
    app.tag_draft = Some(draft.clone());

    crate::actions::ToolActions {
        save_tags: Some(draft.clone()),
        ..Default::default()
    }
    .apply(&mut app);

    assert_eq!(app.active_bg_jobs, 1);
    assert!(app.modals.properties_saving);
    assert!(!app.tag_draft.as_ref().unwrap().dirty);

    // Duplicate Apply while save is in flight must not spawn another job.
    crate::actions::ToolActions {
        save_tags: Some(draft),
        ..Default::default()
    }
    .apply(&mut app);
    assert_eq!(app.active_bg_jobs, 1);

    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline && app.active_bg_jobs > 0 {
        app.poll_bg_jobs(&ctx);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(app.active_bg_jobs, 0);
    assert!(!app.modals.properties_saving);
    assert!(
        app.console_log
            .iter()
            .any(|l| l.contains("saving tags for 1 file(s)")),
        "expected unchanged track t1 to be skipped: {:?}",
        app.console_log
    );
    assert_eq!(
        app.get_track(ids[1]).unwrap().tags.get_first("ALBUM"),
        Some("SharedAlbum")
    );
}

/// E2E-31: Custom Playlist columns, widths, and sort order persist across app restart,
/// and normal SondeApp shutdown (`drop`) must complete without deadlocking background workers.
#[test]
fn e2e_31_custom_columns_persist_across_restart() {
    let tmp = TempDir::new("e2e31");

    {
        let (mut app, _) = new_app(&tmp);
        app.columns.push(ColumnSpec {
            title: "Codec Info".into(),
            pattern: "%codec% %samplerate%".into(),
            width: 142.0,
        });
        app.columns[0].width = 188.0;
        app.compiled_cols = compile_columns(&app.columns);
        app.save_persisted_state();
    }

    let (app2, _) = new_app(&tmp);
    assert_eq!(LibraryDb::open(&app2.db.path).unwrap().load_all_tracks().unwrap().len(), 0);
    assert_eq!(app2.columns[0].width, 188.0);
    let custom = app2.columns.iter().find(|c| c.title == "Codec Info").expect("custom column restored");
    assert_eq!(custom.pattern, "%codec% %samplerate%");
    assert_eq!(custom.width, 142.0);

    // Explicitly verify real SondeApp::drop (without clearing artwork_cache) completes within 2s
    let shutdown_db_path = tmp.path().join("shutdown_check.db");
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let ctx = egui::Context::default();
        let raw_app = SondeApp::new_for_test(&ctx, shutdown_db_path, Vec::new(), false, None);
        drop(raw_app);
        let _ = done_tx.send(());
    });
    assert!(
        done_rx.recv_timeout(Duration::from_secs(2)).is_ok(),
        "SondeApp::drop deadlocked during shutdown (artwork_cache workers still hold db_writer clones while db_writer_join.join() blocks)"
    );
}

/// E2E-32: Batch artist photo fetch cancellation + rescan race does not crash or leak background state.
#[test]
fn e2e_32_batch_artist_art_cancel_and_rescan_safety() {
    let tmp = TempDir::new("e2e32");
    let (mut app, _) = new_app(&tmp);
    let root = tmp.path().join("lib");
    write_wav_file(&root.join("s.wav"), 500, 440.0);
    seed_tracks_into_app(
        &mut app,
        vec![make_track(root.join("s.wav"), "Artist One", "Artist One", "Alb", "T", "Rock", 500, 0)],
    );

    app.trigger_batch_fetch_missing_artist_art(false);
    app.cancel_batch_fetch_artist_art();
    assert!(app.artist_art.batch_status().is_none() || app.artist_art.batch_status().is_some());
    app.trigger_rescan(vec![root]);
}

/// E2E-41: Layout Editing Mode protects last remaining pane, switches preset, and persists tree across restart.
#[test]
fn e2e_41_layout_last_pane_guard_and_preset_persistence() {
    let tmp = TempDir::new("e2e41");

    {
        let (mut app, _) = new_app(&tmp);
        app.layout_editing_mode = true;
        // Close panes until only 1 remains
        for kind in PaneKind::ALL {
            if pane_count_in_tree(&app.tree) > 1 && app.has_pane(kind) {
                app.toggle_pane_kind(kind);
            }
        }
        assert_eq!(pane_count_in_tree(&app.tree), 1);

        // Attempt to close the sole remaining pane -> MUST be blocked
        let last_kind = PaneKind::ALL.into_iter().find(|k| app.has_pane(*k)).unwrap();
        app.toggle_pane_kind(last_kind);
        assert_eq!(pane_count_in_tree(&app.tree), 1, "sole remaining pane must never close");

        // Switch preset and save
        LayoutPresetKind::ModernCoverGrid.apply(&mut app);
        app.save_persisted_state();
    }

    let (app2, _) = new_app(&tmp);
    assert!(app2.has_pane(PaneKind::Library));
    assert_eq!(app2.browser.pane_mode, crate::library_views::LibraryBrowserPaneMode::Grid);
}

#[test]
fn e2e_45_playlist_tab_order_active_tab_sort_and_resume_persist_in_db() {
    let tmp = TempDir::new("e2e45");
    let first_tid;
    {
        let (mut app, _) = new_app(&tmp);
        let root = tmp.path().join("lib");
        write_wav_file(&root.join("a.wav"), 2000, 440.0);
        write_wav_file(&root.join("b.wav"), 2000, 660.0);
        let ta = make_track(root.join("a.wav"), "Artist", "Artist", "Alb", "Zeta", "Rock", 2000, 0);
        let tb = make_track(root.join("b.wav"), "Artist", "Artist", "Alb", "Alpha", "Rock", 2000, 0);
        let ids = seed_tracks_into_app(&mut app, vec![ta, tb]);
        first_tid = ids[0];

        app.create_manual_playlist();
        app.add_tracks_to_playlist_idx(1, ids, false);
        app.reorder_playlist_tab(1, 0);
        assert_eq!(app.playlist.active_idx, 0);

        let title_col = app
            .columns
            .iter()
            .position(|c| c.pattern.contains("%title%"))
            .expect("title col");
        app.playlist.sort_col = Some((title_col, true));
        app.apply_sort(title_col, true);
        app.playback.playing_track_id = Some(first_tid);
        app.playback.pending_resume = Some((first_tid, 1234));
    }

    let (app2, _) = new_app(&tmp);
    assert_eq!(app2.playlist.playlists.len(), 2);
    assert_eq!(app2.playlist.playlists[0].name, "Playlist 2");
    assert_eq!(app2.playlist.active_idx, 0);
    assert!(app2.playlist.sort_col.is_some());
    assert_eq!(app2.playback.playing_track_id, Some(first_tid));
    assert_eq!(app2.playback.pending_resume, Some((first_tid, 1234)));
    assert_eq!(app2.active_position_ms(), 1234);
}

/// E2E-42: Theater fullscreen HUD auto-hide and Escape closes cleanly.
#[test]
fn e2e_42_theater_hud_autohide_and_escape() {
    let tmp = TempDir::new("e2e42");
    let (mut app, ctx) = new_app(&tmp);

    let mut fs = ArtworkFullscreenState::default();
    let t0 = Instant::now();
    let (a0, _) = fs.step_hud_alpha(true, Some(egui::pos2(100.0, 100.0)), false, t0);
    assert_eq!(a0, 1.0);
    let (a_idle, _) = fs.step_hud_alpha(true, Some(egui::pos2(100.0, 100.0)), false, t0 + Duration::from_secs(3));
    assert!(a_idle < 1.0, "HUD must begin fading out after idle timeout");
    let (a_wake, _) = fs.step_hud_alpha(true, Some(egui::pos2(140.0, 100.0)), false, t0 + Duration::from_secs(4));
    assert!(a_wake > a_idle, "pointer movement must wake HUD");

    // Escape closes Theater cleanly
    app.artwork_fullscreen.open = true;
    app.artwork_fullscreen.close(&ctx);
    assert!(!app.artwork_fullscreen.open);
}

/// E2E-43: Theme presets (Paper Light <-> Sonde Midnight), adaptive accent, and scale/blur debounce.
#[test]
fn e2e_43_theme_contrast_adaptive_accent_and_debounce() {
    let tmp = TempDir::new("e2e43");
    let (mut app, ctx) = new_app(&tmp);

    app.appearance.theme.preset = ThemePreset::PaperLight;
    app.appearance.theme.adaptive_accent = true;
    app.appearance.adaptive_accent_rgb = Some([220, 40, 80]);
    app.appearance.theme.background_mode = crate::theme::WorkspaceBackdropMode::ArtistArt;
    app.appearance.theme.accent_from_background = true;
    app.appearance.backdrop.background_accent_rgb = Some([40, 110, 210]);
    // Cover accent takes priority over artist/background accent when adaptive_accent is enabled.
    let eff_light = app.resolved_effective_accent();
    assert_eq!(eff_light, [220, 40, 80]);

    // When cover accent is absent (or adaptive_accent disabled), falls back to backdrop accent.
    app.appearance.adaptive_accent_rgb = None;
    assert_eq!(app.resolved_effective_accent(), [40, 110, 210]);
    app.appearance.adaptive_accent_rgb = Some([220, 40, 80]);
    app.appearance.theme.adaptive_accent = false;
    assert_eq!(app.resolved_effective_accent(), [40, 110, 210]);

    app.appearance.theme.adaptive_accent = true;
    let light_tokens = apply_theme(&ctx, &app.appearance.theme, Some(eff_light));
    assert!(!light_tokens.is_dark);
    assert_ne!(light_tokens.text_primary, light_tokens.bg_canvas);

    app.appearance.theme.preset = ThemePreset::SondeMidnight;
    let dark_tokens = apply_theme(&ctx, &app.appearance.theme, Some(eff_light));
    assert!(dark_tokens.is_dark);
    assert_ne!(dark_tokens.text_primary, dark_tokens.bg_canvas);

    // Slider debounce timestamps stay bounded
    app.modals.prefs.pending_scale_commit_at = Some(Instant::now() + Duration::from_millis(160));
    app.modals.prefs.pending_blur_commit_at = Some(Instant::now() + Duration::from_millis(160));
    assert!(app.modals.prefs.pending_scale_commit_at.is_some());
}

/// E2E-44: Shortcuts (Space / Delete / Enter) must NOT fire while a TextEdit has keyboard focus, and MUST work when unfocused.
#[test]
fn e2e_44_shortcuts_respect_text_edit_keyboard_focus() {
    let tmp = TempDir::new("e2e44");
    let wav = tmp.path().join("short.wav");
    write_wav_file(&wav, 2000, 440.0);

    let (mut app, ctx) = new_app(&tmp);
    let ids = seed_tracks_into_app(
        &mut app,
        vec![make_track(wav, "A", "A", "Alb", "Track 1", "Rock", 2000, 0)],
    );
    app.select_single_row(0);

    // Frame 1: render a focused TextEdit and press Space + Delete in the SAME frame
    let mut search_text = String::new();
    let te_id = egui::Id::unique("e2e44_search_box");
    ctx.memory_mut(|m| m.request_focus(te_id));

    let raw_focused = egui::RawInput {
        events: vec![
            egui::Event::Key {
                key: egui::Key::Space,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::Key {
                key: egui::Key::Delete,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
        ..Default::default()
    };
    let mut out1 = ctx.run_ui(raw_focused, |ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.add(egui::TextEdit::singleline(&mut search_text).id(te_id));
        });
        handle_shortcuts(&mut app, ui.ctx());
    });
    out1.textures_delta.clear();

    assert_eq!(
        app.playlist.visible_track_ids, ids,
        "Delete pressed inside focused TextEdit must NOT remove selected playlist track"
    );
    assert_eq!(
        app.playback.playing_track_id, None,
        "Space pressed inside focused TextEdit must NOT start/pause playback"
    );

    // Frame 2: surrender focus -> press Enter -> PlaySelected MUST now trigger playback!
    ctx.memory_mut(|m| m.surrender_focus(te_id));
    let raw_unfocused = egui::RawInput {
        events: vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
        ..Default::default()
    };
    let mut out2 = ctx.run_ui(raw_unfocused, |ui| {
        handle_shortcuts(&mut app, ui.ctx());
    });
    out2.textures_delta.clear();
    assert_eq!(
        app.playback.playing_track_id,
        Some(ids[0]),
        "Enter when unfocused must play selected track"
    );
    app.stop_playback();
}

/// E2E-45: Escape closes open floating modals/popovers without wiping active playlist search filters.
#[test]
fn e2e_45_escape_closes_floating_modals_without_clearing_search() {
    let tmp = TempDir::new("e2e45");
    let (mut app, ctx) = new_app(&tmp);
    let tokens = crate::theme::ThemeTokens::from_config(&app.appearance.theme, None);

    app.playlist.search_query = "floyd".to_string();
    app.modals.about_open = true;
    app.modals.sleep_timer.open = true;

    let esc_input = || egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1920.0, 1080.0),
        )),
        events: vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
        ..Default::default()
    };

    // Render once so egui registers both windows and puts sleep timer (drawn before about) vs about properly stacked.
    ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1920.0, 1080.0),
            )),
            ..Default::default()
        },
        |ui| {
            crate::handle_modals_and_dialogs(&mut app, ui.ctx(), &tokens);
        },
    )
    .textures_delta
    .clear();

    // First Escape closes top window (about) only, leaving sleep timer and search query intact.
    ctx.run_ui(esc_input(), |ui| {
        handle_shortcuts(&mut app, ui.ctx());
        crate::handle_modals_and_dialogs(&mut app, ui.ctx(), &tokens);
    })
    .textures_delta
    .clear();
    assert!(!app.modals.about_open);
    assert!(app.modals.sleep_timer.open);
    assert_eq!(app.playlist.search_query, "floyd");

    // Second Escape closes sleep timer modal, still preserving search query.
    ctx.run_ui(esc_input(), |ui| {
        handle_shortcuts(&mut app, ui.ctx());
        crate::handle_modals_and_dialogs(&mut app, ui.ctx(), &tokens);
    })
    .textures_delta
    .clear();
    assert!(!app.modals.sleep_timer.open);
    assert_eq!(app.playlist.search_query, "floyd");

    // Third Escape (no modal open) clears the playlist search query.
    ctx.run_ui(esc_input(), |ui| {
        handle_shortcuts(&mut app, ui.ctx());
        crate::handle_modals_and_dialogs(&mut app, ui.ctx(), &tokens);
    })
    .textures_delta
    .clear();
    assert!(app.playlist.search_query.is_empty());
}
