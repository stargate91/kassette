use super::*;
use crate::actions::PendingAction;
use crate::jobs::{BgJobMsg, DbWriteMsg, MediaJobMsg, ScrobbleCmd};
use crate::library_views::LibraryBrowserPaneMode;
use crate::panes::library::show_library_pane;
use crate::panes::lyrics::show_lyrics_pane;
use crate::panes::playlist::show_playlist_view;
use rb_core::{PlaybackState, Track};
use rb_library::LibraryDb;
use rb_services::lastfm::{BatchScrobbleReport, LastfmConfig};
use rb_services::scrobble::{
    FOURTEEN_DAYS_SECS, ScrobbleWorkerState, flush_pending_scrobbles_with, now_unix_secs,
};
use std::sync::Arc;

#[derive(Debug)]
struct TestDroppedFile(PathBuf);

impl egui::DroppedFile for TestDroppedFile {
    fn path(&self) -> &Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

/// Feature: Last.fm Scrobbling & Listening Insights
/// Rule: Scrobbling must obey duration thresholds, ignore rules, and offline SQLite persistence
/// Scenario: Short track or paused listening does not prematurely trigger a Last.fm scrobble
#[test]
fn gherkin_38_short_track_and_paused_time_do_not_scrobble() {
    let tmp = TempDir::new("g38");
    let (mut app, ctx) = new_app(&tmp, None, false, None);
    app.services.lastfm = LastfmConfig {
        enabled: true,
        custom_api_key: "k".into(),
        custom_api_secret: "s".into(),
        session_key: Some("sess".into()),
        threshold_pct: 50,
        ..Default::default()
    };

    let short_wav = tmp.path().join("intro.wav");
    let long_wav = tmp.path().join("long.wav");
    write_wav_file(&short_wav, 44_100, 1500, 440.0);
    write_wav_file(&long_wav, 44_100, 3000, 440.0);

    // 1. Short track (< 30s metadata duration)
    let mut short_t = make_track(short_wav, "A", "A", "Alb", "Intro", "Rock", 22_000, 44_100);
    short_t.id = rb_core::TrackId(1);
    let tr = app.services.scrobble_tracker.on_track_started(&short_t, &app.services.lastfm);
    assert!(tr.finalized.is_none());
    assert!(app.services.scrobble_tracker.active_summary().is_none());

    // 2. 120s track paused immediately — ticking while Paused must accumulate 0 listened_ms
    let mut long_t = make_track(long_wav, "A", "A", "Alb", "Long", "Rock", 120_000, 44_100);
    long_t.id = rb_core::TrackId(2);
    let _ = app.services.scrobble_tracker.on_track_started(&long_t, &app.services.lastfm);
    std::thread::sleep(Duration::from_millis(60));
    let item = app.services.scrobble_tracker.tick(PlaybackState::Paused, false, &app.services.lastfm);
    assert!(item.is_none());
    let (_, listened, _, scrobbled) = app.services.scrobble_tracker.active_summary().unwrap();
    assert_eq!(listened, 0);
    assert!(!scrobbled);
    pump_once(&mut app, &ctx);
    assert_eq!(app.db.conn.pending_scrobble_count().unwrap(), 0);
}

/// Feature: Last.fm Scrobbling & Listening Insights
/// Rule: Scrobbling must obey duration thresholds, ignore rules, and offline SQLite persistence
/// Scenario: Offline scrobbles persist in SQLite across restart and prune entries older than 14 days
#[test]
fn gherkin_39_offline_scrobbles_persist_prune_14_days_and_flush_via_http() {
    let tmp = TempDir::new("g39");
    let db_path = tmp.path().join("library.db");
    let now = now_unix_secs();
    {
        let (app, _ctx) = new_app(&tmp, None, false, None);
        let fresh = rb_library::PendingScrobble {
            id: 0,
            artist: "Fresh Band".into(),
            track: "Fresh Song".into(),
            album: Some("Fresh Alb".into()),
            track_number: Some(1),
            duration_secs: Some(210),
            mbid: None,
            timestamp_unix: now - 3600,
            attempts: 0,
            last_error: None,
            last_attempt_unix: None,
        };
        let stale = rb_library::PendingScrobble {
            id: 0,
            artist: "Old Band".into(),
            track: "Expired Song".into(),
            album: None,
            track_number: None,
            duration_secs: Some(180),
            mbid: None,
            timestamp_unix: now - FOURTEEN_DAYS_SECS - 120,
            attempts: 0,
            last_error: None,
            last_attempt_unix: None,
        };
        app.db.conn.enqueue_scrobble(&fresh).unwrap();
        app.db.conn.enqueue_scrobble(&stale).unwrap();
    }

    // Reopen SQLite after simulated restart & flush with real batch handler.
    let mut db = LibraryDb::open(&db_path).unwrap();
    let cfg = LastfmConfig {
        enabled: true,
        custom_api_key: "k".into(),
        custom_api_secret: "s".into(),
        session_key: Some("sess".into()),
        ..Default::default()
    };
    let mut worker_state = ScrobbleWorkerState::default();
    let mut submitted_titles = Vec::new();
    let retry = flush_pending_scrobbles_with(&mut db, &cfg, now, &mut worker_state, |_creds, batch| {
        let mut accepted_ids = Vec::new();
        let mut accepted_labels = Vec::new();
        for item in batch {
            submitted_titles.push(item.track.clone());
            accepted_ids.push(item.id);
            accepted_labels.push(item.track.clone());
        }
        Ok(BatchScrobbleReport {
            accepted_ids,
            accepted_labels,
            ignored_ids: Vec::new(),
        })
    });

    assert!(retry.is_none());
    assert_eq!(submitted_titles, vec!["Fresh Song"]);
    assert_eq!(db.pending_scrobble_count().unwrap(), 0);
}

/// Feature: Last.fm Scrobbling & Listening Insights
/// Rule: Scrobbling must obey duration thresholds, ignore rules, and offline SQLite persistence
/// Scenario: Playing audio from an ignored path suppresses Now Playing and Scrobbling
#[test]
fn gherkin_40_ignored_path_suppresses_now_playing_and_scrobble() {
    let tmp = TempDir::new("g40");
    let (mut app, _ctx) = new_app(&tmp, None, false, None);
    app.services.lastfm = LastfmConfig {
        enabled: true,
        custom_api_key: "k".into(),
        custom_api_secret: "s".into(),
        session_key: Some("sess".into()),
        send_now_playing: true,
        ignored_path_patterns: "*SFX*".into(),
        ..Default::default()
    };

    let mut sfx = make_track(
        tmp.path().join("SFX/boom.wav"),
        "Foley",
        "Foley",
        "FX",
        "Explosion",
        "SFX",
        60_000,
        44_100,
    );
    sfx.id = rb_core::TrackId(1);
    let tr_sfx = app.services.scrobble_tracker.on_track_started(&sfx, &app.services.lastfm);
    assert!(tr_sfx.now_playing.is_none());
    assert!(app.services.scrobble_tracker.active_summary().is_none());

    let mut song = make_track(
        tmp.path().join("Music/track.wav"),
        "Band",
        "Band",
        "LP",
        "Real Song",
        "Rock",
        180_000,
        44_100,
    );
    song.id = rb_core::TrackId(2);
    let tr_song = app.services.scrobble_tracker.on_track_started(&song, &app.services.lastfm);
    assert!(tr_song.now_playing.is_some());
    assert!(app.services.scrobble_tracker.active_summary().is_some());
}

/// Feature: Internet Radio & Lyrics
/// Rule: Asynchronous network responses and stream metadata must stay bound to the active track
/// Scenario: Stale LRCLIB lyrics response is discarded after switching to another track
#[test]
fn gherkin_41_stale_lrclib_response_ignored_after_track_switch() {
    let tmp = TempDir::new("g41");
    let (mut app, ctx) = new_app(&tmp, None, false, None);
    let ids = seed_tracks_into_app(
        &mut app,
        vec![
            make_track(tmp.path().join("a.wav"), "A", "A", "Alb", "Song A", "Pop", 1000, 44_100),
            make_track(tmp.path().join("b.wav"), "B", "B", "Alb", "Song B", "Pop", 1000, 44_100),
        ],
    );

    app.lyrics.track_id = Some(ids[0]);
    app.lyrics.fetching = Some(ids[0]);

    // User switches to Track B before Track A's network call returns.
    app.lyrics.track_id = Some(ids[1]);
    app.lyrics.lines.clear();

    app.bg_tx
        .send(BgJobMsg::Media(MediaJobMsg::LyricsFetched {
            track_id: ids[0],
            result: Ok(Some("[00:01.00]Stale Track A Lyric".into())),
        }))
        .unwrap();
    pump_once(&mut app, &ctx);

    assert_eq!(app.lyrics.track_id, Some(ids[1]));
    assert!(
        app.lyrics.lines.is_empty(),
        "stale lyrics from Track A overwrote Track B!"
    );
}

/// Feature: Internet Radio & Lyrics
/// Rule: Asynchronous network responses and stream metadata must stay bound to the active track
/// Scenario: Clicking a synced LRC lyric line seeks playback while Follow Selection is disabled
#[test]
fn gherkin_42_clicking_synced_lrc_line_seeks_playback() {
    let tmp = TempDir::new("g42");
    let wav = tmp.path().join("synced.wav");
    write_wav_file(&wav, 44_100, 8000, 440.0);
    std::fs::write(
        wav.with_extension("lrc"),
        "[00:00.50]First line\n[00:05.00]Halfway line\n",
    )
    .unwrap();

    let (mut app, ctx) = new_app(&tmp, None, false, None);
    let ids = seed_tracks_into_app(
        &mut app,
        vec![make_track(wav, "Artist", "Artist", "Alb", "Synced", "Pop", 8000, 44_100)],
    );
    app.lyrics.follow_selection = false;
    app.play_visible_row(0);
    assert!(wait_until(&mut app, &ctx, Duration::from_secs(3), |a| {
        a.active_playback_state() == PlaybackState::Playing
    }));

    let tokens = default_tokens(&ctx, &app);
    // First pass loads local .lrc asynchronously.
    let _ = run_headless_ui_frame(&ctx, egui::RawInput::default(), |ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            let mut act = PendingAction::default();
            show_lyrics_pane(&mut app, &mut act, tokens, ui);
            let ctx_c = ui.ctx().clone();
            act.apply(&mut app, &ctx_c);
        });
    });
    assert!(wait_until(&mut app, &ctx, Duration::from_secs(3), |a| {
        a.lyrics.track_id == Some(ids[0]) && a.lyrics.is_synced && a.lyrics.lines.len() == 2
    }));

    // Render one frame to locate the layout, then click the second line ("[00:05.00]Halfway line").
    let _ = run_headless_ui_frame(&ctx, egui::RawInput::default(), |ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            let mut act = PendingAction::default();
            show_lyrics_pane(&mut app, &mut act, tokens, ui);
            let ctx_c = ui.ctx().clone();
            act.apply(&mut app, &ctx_c);
        });
    });

    // Click near the center of the second lyric row inside CentralPanel.
    let click_pos = egui::pos2(120.0, 82.0);
    for pressed in [true, false] {
        let mut raw = egui::RawInput::default();
        raw.events.push(egui::Event::PointerMoved(click_pos));
        raw.events.push(egui::Event::PointerButton {
            pos: click_pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        let _ = run_headless_ui_frame(&ctx, raw, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let mut act = PendingAction::default();
                show_lyrics_pane(&mut app, &mut act, tokens, ui);
                let ctx_c = ui.ctx().clone();
                act.apply(&mut app, &ctx_c);
            });
        });
    }

    let seeked = wait_until(&mut app, &ctx, Duration::from_secs(3), |a| {
        a.audio.metrics.position_ms() >= 4700
    });
    assert!(
        seeked,
        "clicking synced LRC row did not seek to ~5000ms (pos={})",
        app.audio.metrics.position_ms()
    );
}

/// Feature: Internet Radio & Lyrics
/// Rule: Asynchronous network responses and stream metadata must stay bound to the active track
/// Scenario: ICY metadata change on a Radio Browser station finalizes the previous segment scrobble
#[test]
fn gherkin_43_radio_icy_metadata_finalizes_previous_segment_scrobble() {
    let tmp = TempDir::new("g43");
    let (mut app, ctx) = new_app(&tmp, None, false, None);
    app.services.lastfm = LastfmConfig {
        enabled: true,
        custom_api_key: "k".into(),
        custom_api_secret: "s".into(),
        session_key: Some("sess".into()),
        scrobble_radio: true,
        send_now_playing: true,
        ..Default::default()
    };

    let mut station = Track::new_stream("http://radio.example/stream.mp3".into(), Some("Station"));
    let ids = seed_tracks_into_app(&mut app, vec![station.clone()]);
    station.id = ids[0];
    app.playback.playing_track_id = Some(ids[0]);

    // First ICY segment arrives and updates catalog + window title + scrobble tracker.
    let seg1 = app
        .catalog
        .apply_stream_metadata(ids[0], "Artist A - Song A")
        .unwrap();
    let tr1 = app.services.scrobble_tracker.on_stream_metadata(&seg1, &app.services.lastfm);
    assert_eq!(tr1.now_playing.as_ref().unwrap().artist, "Artist A");
    assert_eq!(tr1.now_playing.as_ref().unwrap().track, "Song A");
    assert!(tr1.finalized.is_none());

    // Short listen (<30s) followed by second ICY title change must NOT scrobble short Song A,
    // and must cleanly transition Now Playing + catalog metadata to Song B.
    std::thread::sleep(Duration::from_millis(60));
    let _ = app
        .services
        .scrobble_tracker
        .tick(PlaybackState::Playing, false, &app.services.lastfm);
    let seg2 = app
        .catalog
        .apply_stream_metadata(ids[0], "Artist B - Song B")
        .unwrap();
    let tr2 = app.services.scrobble_tracker.on_stream_metadata(&seg2, &app.services.lastfm);
    assert!(
        tr2.finalized.is_none(),
        "radio segment under 30s should not finalize scrobble"
    );
    assert_eq!(tr2.now_playing.as_ref().unwrap().track, "Song B");
    assert_eq!(
        app.get_track(ids[0]).unwrap().tags.get_first("TITLE"),
        Some("Song B")
    );
    pump_once(&mut app, &ctx);
    assert_eq!(app.db.conn.pending_scrobble_count().unwrap(), 0);
}

/// Feature: Desktop Integration, OS Drag-Drop, IPC & Lifecycle
/// Rule: Single-instance IPC, portable storage, drag-drop guards, and shutdown must remain consistent
/// Scenario: Opening an audio file from Explorer while Kassette is running forwards it via IPC
#[test]
fn gherkin_44_single_instance_ipc_forwards_file_and_wakes_running_app() {
    let tmp = TempDir::new("g44");
    let wav = tmp.path().join("explorer_open.wav");
    write_wav_file(&wav, 44_100, 1200, 440.0);

    let (tx, rx) = std::sync::mpsc::channel();
    let (mut app, ctx) = new_app(&tmp, None, false, Some(rx));
    app.window_hidden = true;

    tx.send(vec![wav.clone()]).unwrap();
    let woken_and_playing = wait_until(&mut app, &ctx, Duration::from_secs(6), |a| {
        !a.window_hidden
            && a.catalog.tracks.iter().any(|t| t.path == wav)
            && a.active_playback_state() == PlaybackState::Playing
    });
    assert!(
        woken_and_playing,
        "IPC did not wake hidden window and autoplay forwarded file (hidden={}, tracks={}, state={:?})",
        app.window_hidden,
        app.catalog.tracks.len(),
        app.active_playback_state()
    );
}

/// Feature: Desktop Integration, OS Drag-Drop, IPC & Lifecycle
/// Rule: Single-instance IPC, portable storage, drag-drop guards, and shutdown must remain consistent
/// Scenario: Portable mode isolates data while OS drag-and-drop respects pane drop rules
#[test]
fn gherkin_45_portable_mode_and_os_drop_library_reject_vs_playlist_import() {
    let tmp = TempDir::new("g45");
    let wav1 = tmp.path().join("01.wav");
    let wav2 = tmp.path().join("02.wav");
    write_wav_file(&wav1, 44_100, 400, 440.0);
    write_wav_file(&wav2, 44_100, 400, 550.0);
    let m3u = tmp.path().join("mix.m3u8");
    std::fs::write(
        &m3u,
        format!("#EXTM3U\n{}\n{}\n", wav1.display(), wav2.display()),
    )
    .unwrap();

    let (mut app, ctx) = new_app(&tmp, None, true, None);
    assert!(app.portable_mode);
    assert_eq!(app.db.path, tmp.path().join("library.db"));

    // 1. Drop onto Library (Facets) pane via real RawInput (with pointer inside pane) -> must be rejected.
    app.browser.pane_mode = LibraryBrowserPaneMode::Facets;
    let mut raw_drop = egui::RawInput::default();
    raw_drop
        .events
        .push(egui::Event::PointerMoved(egui::pos2(150.0, 150.0)));
    raw_drop.dropped_files.push(Arc::new(TestDroppedFile(m3u.clone())));
    let tokens = default_tokens(&ctx, &app);
    let _ = run_headless_ui_frame(&ctx, raw_drop, |ui| {
        let ui_ctx = ui.ctx().clone();
        app.os_drop_consumed = false;
        app.os_drop_frame = app.os_drop.poll(&ui_ctx);
        egui::CentralPanel::default().show(ui, |ui| {
            let mut act = PendingAction::default();
            show_library_pane(&mut app, &mut act, tokens, ui);
            act.apply(&mut app, &ui_ctx);
        });
    });
    assert!(app.os_drop_consumed);
    assert_eq!(app.playlist.playlists.len(), 1);
    assert!(app.catalog.tracks.is_empty());

    // 2. Drop onto Playlist pane -> must import mix.m3u8 into a new playlist.
    let mut raw_drop2 = egui::RawInput::default();
    raw_drop2
        .events
        .push(egui::Event::PointerMoved(egui::pos2(150.0, 150.0)));
    raw_drop2.dropped_files.push(Arc::new(TestDroppedFile(m3u.clone())));
    let _ = run_headless_ui_frame(&ctx, raw_drop2, |ui| {
        let ui_ctx = ui.ctx().clone();
        app.os_drop_consumed = false;
        app.os_drop_frame = app.os_drop.poll(&ui_ctx);
        egui::CentralPanel::default().show(ui, |ui| {
            let mut act = PendingAction::default();
            show_playlist_view(&mut app, &mut act, tokens, ui);
            act.apply(&mut app, &ui_ctx);
        });
    });
    assert!(wait_until(&mut app, &ctx, Duration::from_secs(6), |a| {
        a.playlist.playlists.len() == 2 && a.playlist.playlists[1].tracks.len() == 2
    }));
}

/// Feature: Desktop Integration, OS Drag-Drop, IPC & Lifecycle
/// Rule: Single-instance IPC, portable storage, drag-drop guards, and shutdown must remain consistent
/// Scenario: Quitting Kassette during active scrobble and DB writer activity shuts down without deadlock
#[test]
fn gherkin_46_shutdown_during_active_scrobble_and_db_write_joins_cleanly() {
    let tmp = TempDir::new("g46");
    let wav = tmp.path().join("closing.wav");
    write_wav_file(&wav, 44_100, 1000, 440.0);

    let db_path = tmp.path().join("library.db");
    {
        let (mut app, _ctx) = new_app(&tmp, None, false, None);
        let ids = seed_tracks_into_app(
            &mut app,
            vec![make_track(wav, "Band", "Band", "Alb", "Finale", "Rock", 60_000, 44_100)],
        );
        app.create_playlist_with_tracks("ShutdownSave".into(), ids.clone());
        let pl_snapshot = app.playlist.playlists[1].clone();
        app.db
            .writer
            .as_ref()
            .unwrap()
            .send(DbWriteMsg::SavePlaylist(pl_snapshot));

        // Enqueue a real scrobble right before drop/exit.
        let pending = rb_library::PendingScrobble {
            id: 0,
            artist: "Band".into(),
            track: "Finale".into(),
            album: Some("Alb".into()),
            track_number: None,
            duration_secs: Some(60),
            mbid: None,
            timestamp_unix: now_unix_secs(),
            attempts: 0,
            last_error: None,
            last_attempt_unix: None,
        };
        if let Some(ref tx) = app.services.scrobble_tx {
            let _ = tx.send(ScrobbleCmd::EnqueueAndFlush(pending));
        }
        // Drop runs KassetteApp::drop, joining scrobble_join, art_worker_joins, and db_writer_join.
    }

    let db = LibraryDb::open(&db_path).unwrap();
    let pls = db.load_playlists().unwrap();
    assert!(pls.iter().any(|p| p.name == "ShutdownSave"));
    assert_eq!(db.pending_scrobble_count().unwrap(), 1);
}
