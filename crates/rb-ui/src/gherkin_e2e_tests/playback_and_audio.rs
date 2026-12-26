use super::*;
use crate::abx::AbxTrial;
use crate::actions::{QueueActions, ToolActions};
use crate::jobs::{AudioToolsJobMsg, BgJobMsg, spawn_converter};
use crate::modals::converter::ConverterDialog;
use rb_audio::dsp::{CrossfeedConfig, ParametricBand, ParametricEqConfig, ParametricFilterKind, SkipSilenceConfig};
use rb_audio::{
    AudioCommand, AudioEngine, ConverterFormat, DitherMode, OutputMode, TrackCrossfadeConfig,
    parse_autoeq_txt,
};
use rb_core::{PlaybackOrder, ReplayGainMode};
use rb_library::cue::parse_cue_file;
use rb_library::metadata::read_track_metadata;
use rb_services::ytdlp::{YTDLP_CACHE_MAX_DURATION_MS, YtdlpResolvedStreams};

/// Feature: Audio Output & Hardware Switching
/// Rule: Exclusive output must handle device contention and format changes without hanging playback
/// Scenario: Enabling WASAPI Exclusive while another app holds the audio device
#[test]
fn gherkin_01_wasapi_exclusive_blocked_by_other_app() {
    let tmp = TempDir::new("g01");
    let wav = tmp.path().join("tone.wav");
    write_wav_file(&wav, 44_100, 1500, 440.0);

    // Hold a second AudioEngine in Exclusive mode to simulate an external DAW/app locking the DAC.
    let holder = AudioEngine::start().expect("holder engine");
    holder.send(AudioCommand::SetOutputConfig {
        device: None,
        mode: OutputMode::WasapiExclusive,
    });
    std::thread::sleep(Duration::from_millis(120));

    let (mut app, ctx) = new_app(&tmp, None, false, None);
    let t = make_track(wav, "Artist", "Artist", "Album", "Tone", "Test", 1500, 44_100);
    seed_tracks_into_app(&mut app, vec![t]);
    app.play_visible_row(0);

    // Now switch Kassette to WASAPI Exclusive while contended.
    app.audio_cfg
        .set_output_mode(OutputMode::WasapiExclusive, &app.audio);
    let settled = wait_until(&mut app, &ctx, Duration::from_millis(800), |a| {
        !a.console_log.is_empty()
    });
    assert!(settled);

    // UI and engine must remain responsive: Stop + Shared recovery must succeed cleanly without hang.
    app.audio_cfg.set_output_mode(OutputMode::Shared, &app.audio);
    app.stop_playback();
    pump_once(&mut app, &ctx);
    assert_eq!(app.audio.metrics.state(), PlaybackState::Stopped);
}

/// Feature: Audio Output & Hardware Switching
/// Rule: Exclusive output must handle device contention and format changes without hanging playback
/// Scenario: Seamless sample-rate transition in WASAPI Exclusive mode
#[test]
fn gherkin_02_sample_rate_switch_in_exclusive_mode() {
    let tmp = TempDir::new("g02");
    let wav44 = tmp.path().join("01_44k.wav");
    let wav96 = tmp.path().join("02_96k.wav");
    write_wav_file(&wav44, 44_100, 250, 440.0);
    write_wav_file(&wav96, 96_000, 350, 880.0);

    let (mut app, ctx) = new_app(&tmp, None, false, None);
    let t1 = make_track(wav44, "Artist", "Artist", "Album A", "44k", "Test", 250, 44_100);
    let t2 = make_track(wav96, "Artist", "Artist", "Album B", "96k", "Test", 350, 96_000);
    let ids = seed_tracks_into_app(&mut app, vec![t1, t2]);

    app.audio_cfg
        .set_output_mode(OutputMode::WasapiExclusive, &app.audio);
    app.play_visible_row(0);

    let transitioned = wait_until(&mut app, &ctx, Duration::from_secs(5), |a| {
        a.playback.playing_track_id == Some(ids[1])
    });
    assert!(
        transitioned,
        "expected transition from 44.1 kHz track to 96 kHz track (logs: {:?})",
        app.console_log
    );
    let sp = app.audio.metrics.signal_path();
    assert_eq!(sp.source_sample_rate, 96_000);
}

/// Feature: Gapless, Crossfade & Playback Order
/// Rule: Transitions and playback orders must respect album boundaries, queue overrides, and stop flags
/// Scenario: Equal-power crossfade skips transition between consecutive tracks of the same album
#[test]
fn gherkin_03_crossfade_skips_same_album() {
    let tmp = TempDir::new("g03");
    let w1 = tmp.path().join("01.wav");
    let w2 = tmp.path().join("02.wav");
    write_wav_file(&w1, 44_100, 900, 440.0);
    write_wav_file(&w2, 44_100, 900, 554.37);

    let (mut app, ctx) = new_app(&tmp, None, false, None);
    app.audio_cfg.track_crossfade = TrackCrossfadeConfig {
        enabled: true,
        duration_ms: 4000,
        skip_same_album: true,
    };
    app.audio_cfg.send_all(&app.audio);

    let t1 = make_track(w1, "Band", "Band", "Same Album", "One", "Rock", 900, 44_100);
    let t2 = make_track(w2, "Band", "Band", "Same Album", "Two", "Rock", 900, 44_100);
    let ids = seed_tracks_into_app(&mut app, vec![t1, t2]);

    let t0 = Instant::now();
    app.play_visible_row(0);
    let switched = wait_until(&mut app, &ctx, Duration::from_secs(5), |a| {
        a.playback.playing_track_id == Some(ids[1])
    });
    assert!(switched, "track 2 never started");
    // Same-album track 1 must play its ~900ms rather than cutting at 0ms for a 4s crossfade.
    assert!(
        t0.elapsed() >= Duration::from_millis(650),
        "same-album track transitioned suspiciously early ({:?}), crossfade may not have been skipped",
        t0.elapsed()
    );
}

/// Feature: Gapless, Crossfade & Playback Order
/// Rule: Transitions and playback orders must respect album boundaries, queue overrides, and stop flags
/// Scenario: Explicit Playback Queue interrupts and resumes the active playlist cleanly
#[test]
fn gherkin_04_playback_queue_interrupts_and_resumes_playlist() {
    let tmp = TempDir::new("g04");
    let (mut app, ctx) = new_app(&tmp, None, false, None);
    let tracks: Vec<_> = (0..10)
        .map(|i| {
            let p = tmp.path().join(format!("{i:02}.wav"));
            write_wav_file(&p, 44_100, 220, 300.0 + i as f32 * 30.0);
            make_track(
                p,
                "Artist",
                "Artist",
                "Album",
                &format!("Track {i}"),
                "Pop",
                220,
                44_100,
            )
        })
        .collect();
    let ids = seed_tracks_into_app(&mut app, tracks);

    app.play_visible_row(2);
    QueueActions {
        queue_add: Some((vec![ids[7], ids[8]], false)),
        ..Default::default()
    }
    .apply(&mut app);

    let resumed_row3 = wait_until(&mut app, &ctx, Duration::from_secs(8), |a| {
        a.playback.playing_track_id == Some(ids[3])
    });
    assert!(
        resumed_row3,
        "expected playlist to resume at row 3 after queued tracks; history={:?}, current={:?}",
        app.playback.play_history, app.playback.playing_track_id
    );
    assert!(app.playback.queue.is_empty());
    assert_eq!(
        app.playback.play_history,
        vec![ids[2], ids[7], ids[8]]
    );
}

/// Feature: Gapless, Crossfade & Playback Order
/// Rule: Transitions and playback orders must respect album boundaries, queue overrides, and stop flags
/// Scenario: Stop After Current halts playback before preloaded next track plays
#[test]
fn gherkin_05_stop_after_current_halts_before_next_track() {
    let tmp = TempDir::new("g05");
    let (mut app, ctx) = new_app(&tmp, None, false, None);
    let tracks: Vec<_> = (0..3)
        .map(|i| {
            let p = tmp.path().join(format!("s{i}.wav"));
            write_wav_file(&p, 44_100, 260, 440.0);
            make_track(p, "Artist", "Artist", "Album", &format!("T{i}"), "Jazz", 260, 44_100)
        })
        .collect();
    let _ids = seed_tracks_into_app(&mut app, tracks);

    app.play_visible_row(0);
    app.playback.stop_after_current = true;
    app.queue_next_track();

    let stopped = wait_until(&mut app, &ctx, Duration::from_secs(4), |a| {
        a.active_playback_state() == PlaybackState::Stopped && a.playback.playing_track_id.is_none()
    });
    assert!(stopped, "playback did not stop after current track");
    assert!(app.playback.play_history.is_empty(), "track 2 should never have started: {:?}", app.playback.play_history);
    assert!(app.scrobble_tracker.active_summary().is_none());
}

/// Feature: Gapless, Crossfade & Playback Order
/// Rule: Transitions and playback orders must respect album boundaries, queue overrides, and stop flags
/// Scenario: Shuffle Albums keeps album tracks grouped even after switching back from search
#[test]
fn gherkin_06_shuffle_albums_keeps_album_contiguous_after_clearing_filter() {
    let tmp = TempDir::new("g06");
    let (mut app, ctx) = new_app(&tmp, None, false, None);
    let mut tracks = Vec::new();
    for (alb, count) in [("Alpha", 3), ("Beta", 3)] {
        for idx in 1..=count {
            let p = tmp.path().join(format!("{alb}_{idx}.wav"));
            write_wav_file(&p, 44_100, 1200, 440.0);
            tracks.push(make_track(
                p,
                "Artist",
                "Artist",
                alb,
                &format!("{alb} Track {idx}"),
                "Indie",
                1200,
                44_100,
            ));
        }
    }
    let ids = seed_tracks_into_app(&mut app, tracks);

    app.playback.order = PlaybackOrder::ShuffleAlbums;
    app.rebuild_shuffle_deck();
    app.play_visible_row(0); // Start Alpha Track 1

    // Apply temporary search filter and then clear it
    app.playlist.search_query = "Track".to_string();
    app.rebuild_visible_rows();
    app.playlist.search_query.clear();
    app.rebuild_visible_rows();
    pump_once(&mut app, &ctx);

    let mut played_albums = Vec::new();
    for _ in 0..5 {
        app.play_next();
        if let Some(tid) = app.playback.playing_track_id {
            let alb = if ids[..3].contains(&tid) { "Alpha" } else { "Beta" };
            played_albums.push(alb);
        }
    }
    // Alpha started at index 0, so the next 2 tracks MUST still be Alpha before switching to Beta.
    assert_eq!(&played_albums[..2], &["Alpha", "Alpha"]);
    assert_eq!(&played_albums[2..5], &["Beta", "Beta", "Beta"]);
}

/// Feature: Seeking, Streaming & YouTube Playback
/// Rule: Seeking and stream caching must recover from throttling and evicted cache files
/// Scenario: Rapid seekbar scrubbing on an FFmpeg-decoded stream stays responsive
#[test]
fn gherkin_07_rapid_seekbar_scrubbing_ffmpeg_stream_stays_responsive() {
    let tmp = TempDir::new("g07");
    let mkv = tmp.path().join("long_mix.mkv");
    write_mkv_via_ffmpeg(&mkv, 5000, 440.0);

    let (mut app, ctx) = new_app(&tmp, None, false, None);
    let t = make_track(mkv, "DJ", "DJ", "Mix", "Opus Mix", "Electronic", 5000, 48_000);
    seed_tracks_into_app(&mut app, vec![t]);
    app.play_visible_row(0);

    let started = wait_until(&mut app, &ctx, Duration::from_secs(4), |a| {
        a.active_playback_state() == PlaybackState::Playing
    });
    assert!(started, "FFmpeg MKV failed to start playing");

    // Rapid un-committed scrub drags followed by final commit at 3200 ms.
    for ms in [500_u64, 1200, 2100, 900, 2800] {
        app.handle_seekbar_interaction(ms, false);
    }
    app.handle_seekbar_interaction(3200, true);

    let seeked = wait_until(&mut app, &ctx, Duration::from_secs(4), |a| {
        a.audio.metrics.position_ms() >= 2900
    });
    assert!(
        seeked,
        "FFmpeg stream position did not advance near 3200ms after scrubbing (pos={})",
        app.audio.metrics.position_ms()
    );
    assert_eq!(app.active_playback_state(), PlaybackState::Playing);
}

/// Feature: Seeking, Streaming & YouTube Playback
/// Rule: Seeking and stream caching must recover from throttling and evicted cache files
/// Scenario: Evicted local YouTube cache file falls back to re-resolution instead of failing silently
#[test]
fn gherkin_08_evicted_yt_cache_file_falls_back_instead_of_failing() {
    let tmp = TempDir::new("g08");
    let (mut app, _ctx) = new_app(&tmp, None, false, None);

    let yt_url = "https://www.youtube.com/watch?v=dQw4w9WgXcQ";
    let mut yt_track = rb_core::Track::new_stream(yt_url.into(), Some("Cached Clip"));
    yt_track.audio.duration_ms = 212_000;
    let ids = seed_tracks_into_app(&mut app, vec![yt_track]);
    let tid = ids[0];

    let cached_file = app.yt_cache_dir().join("dQw4w9WgXcQ.mkv");
    std::fs::create_dir_all(cached_file.parent().unwrap()).unwrap();
    std::fs::write(&cached_file, b"fake-mkv-bytes").unwrap();

    app.resolved_youtube.insert(
        tid,
        (
            yt_url.to_string(),
            Instant::now(),
            YtdlpResolvedStreams {
                audio_url: cached_file.to_string_lossy().into_owned(),
                video_url: Some(cached_file.to_string_lossy().into_owned()),
                is_cached_local: true,
            },
        ),
    );
    assert!(app.cached_youtube_streams(tid, yt_url).is_some());

    // Simulate external disk cleanup deleting the cached clip.
    std::fs::remove_file(&cached_file).unwrap();
    assert!(
        app.cached_youtube_streams(tid, yt_url).is_none(),
        "stale memory entry must not return deleted local cache path"
    );

    // Playing must enter async re-resolution instead of passing a dead file to AudioEngine.
    app.play_visible_row(0);
    assert!(
        app.pending_youtube_play.is_some() || app.mpv.is_active(),
        "expected fallback to stream resolution when cached clip vanished"
    );
}

/// Feature: Seeking, Streaming & YouTube Playback
/// Rule: Seeking and stream caching must recover from throttling and evicted cache files
/// Scenario: Long YouTube concert (>15 minutes) streams via HLS without blocking on full download
#[test]
fn gherkin_09_long_youtube_concert_streams_via_hls_not_full_download() {
    let tmp = TempDir::new("g09");
    let (mut app, _ctx) = new_app(&tmp, None, false, None);

    let url = "https://www.youtube.com/watch?v=longconcert99";
    let mut concert = rb_core::Track::new_stream(url.into(), Some("2 Hour Concert"));
    concert.audio.duration_ms = YTDLP_CACHE_MAX_DURATION_MS + 6_000_000;
    seed_tracks_into_app(&mut app, vec![concert]);

    app.play_visible_row(0);
    assert!(
        app.console_log.iter().any(|l| l.contains("Resolving YouTube stream...")),
        "expected streaming log instead of full download caching; logs={:?}",
        app.console_log
    );
    assert!(
        !app.console_log
            .iter()
            .any(|l| l.contains("Caching & resolving YouTube clip...")),
        "long concert should bypass full clip download cache"
    );
}

/// Feature: DSP Rack, Equalizer & Signal Path
/// Rule: Real-time DSP adjustments must handle invalid presets, bit-perfect bypass, and silence trimming
/// Scenario: Importing a malformed AutoEQ / Peace preset does not corrupt active Parametric EQ
#[test]
fn gherkin_30_malformed_autoeq_import_preserves_active_peq() {
    let tmp = TempDir::new("g30");
    let (mut app, ctx) = new_app(&tmp, None, false, None);

    let active_peq = ParametricEqConfig {
        enabled: true,
        preamp_db: -2.5,
        bands: vec![ParametricBand {
            enabled: true,
            kind: ParametricFilterKind::Peaking,
            freq_hz: 1000.0,
            gain_db: 3.0,
            q: 1.4,
        }],
    };
    app.audio_cfg.set_parametric_eq(active_peq.clone(), &app.audio);

    let bad_txt = tmp.path().join("broken_autoeq.txt");
    std::fs::write(
        &bad_txt,
        "Preamp: not_a_number dB\nFilter 1: ON PK Fc abc Hz Gain xyz dB Q 1.0\n",
    )
    .unwrap();
    let parsed = parse_autoeq_txt(&std::fs::read_to_string(&bad_txt).unwrap())
        .map_err(|e| e.to_string());
    assert!(parsed.is_err(), "malformed AutoEQ text unexpectedly parsed");

    app.bg_tx
        .send(BgJobMsg::AudioTools(AudioToolsJobMsg::AutoEqImported(parsed)))
        .unwrap();
    pump_once(&mut app, &ctx);

    assert!(app.modals.prefs.peq_import_error.is_some());
    assert!(app.audio_cfg.parametric_eq.enabled);
    assert_eq!(app.audio_cfg.parametric_eq.bands.len(), 1);
    assert!((app.audio_cfg.parametric_eq.preamp_db - (-2.5)).abs() < 1e-4);
}

/// Feature: DSP Rack, Equalizer & Signal Path
/// Rule: Real-time DSP adjustments must handle invalid presets, bit-perfect bypass, and silence trimming
/// Scenario: Toggling DSP stages updates Signal Path bit-perfect status and 16-bit dither live
#[test]
fn gherkin_31_dsp_toggle_and_16bit_dither_updates_signal_path() {
    let tmp = TempDir::new("g31");
    let wav = tmp.path().join("16bit.wav");
    write_wav_file(&wav, 44_100, 1500, 440.0);

    let (mut app, ctx) = new_app(&tmp, None, false, None);
    let t = make_track(wav, "Artist", "Artist", "Album", "16bit", "Jazz", 1500, 44_100);
    seed_tracks_into_app(&mut app, vec![t]);
    app.play_visible_row(0);

    let started = wait_until(&mut app, &ctx, Duration::from_secs(4), |a| {
        a.active_playback_state() == PlaybackState::Playing
            && a.audio.metrics.signal_path().source_sample_rate == 44_100
    });
    assert!(started);
    let sp_before = app.audio.metrics.signal_path();
    let crossfeed_bit = 1_u32 << 0;
    assert_eq!(sp_before.active_dsp_mask & crossfeed_bit, 0);

    app.audio_cfg.crossfeed = CrossfeedConfig {
        enabled: true,
        ..Default::default()
    };
    app.audio_cfg.dither_mode = DitherMode::Shaped;
    app.audio_cfg.send_all(&app.audio);

    let updated = wait_until(&mut app, &ctx, Duration::from_secs(2), |a| {
        let sp = a.audio.metrics.signal_path();
        (sp.active_dsp_mask & crossfeed_bit) != 0 && sp.dither_mode == DitherMode::Shaped
    });
    assert!(
        updated,
        "SignalPath did not reflect live DSP/dither toggle: {:?}",
        app.audio.metrics.signal_path()
    );
}

/// Feature: DSP Rack, Equalizer & Signal Path
/// Rule: Real-time DSP adjustments must handle invalid presets, bit-perfect bypass, and silence trimming
/// Scenario: Silence Skipper trims prolonged leading/trailing silence without breaking track transitions
#[test]
fn gherkin_32_silence_skipper_jumps_digital_silence_without_premature_eof() {
    let tmp = TempDir::new("g32");
    let wav = tmp.path().join("silence_gap.wav");
    // 0.4s tone -> 1.6s pure digital silence -> 0.5s tone (2.5s total)
    write_wav_samples(&wav, 44_100, 2500, |i, sr| {
        if i < (sr as usize * 4) / 10 {
            let s = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / sr as f32).sin() * 0.35;
            (s, s)
        } else if i < (sr as usize * 20) / 10 {
            (0.0, 0.0)
        } else {
            let s = (2.0 * std::f32::consts::PI * 880.0 * i as f32 / sr as f32).sin() * 0.35;
            (s, s)
        }
    });

    let (mut app, ctx) = new_app(&tmp, None, false, None);
    app.audio_cfg.skip_silence = SkipSilenceConfig {
        enabled: true,
        threshold_db: -50.0,
        min_silence_ms: 150,
    };
    app.audio_cfg.send_all(&app.audio);

    let t = make_track(wav, "Artist", "Artist", "Album", "Gap", "Ambient", 2500, 44_100);
    seed_tracks_into_app(&mut app, vec![t]);

    let t0 = Instant::now();
    app.play_visible_row(0);
    assert!(wait_until(&mut app, &ctx, Duration::from_secs(2), |a| {
        a.active_playback_state() == PlaybackState::Playing
    }));
    let finished = wait_until(&mut app, &ctx, Duration::from_secs(5), |a| {
        a.active_playback_state() == PlaybackState::Stopped
    });
    let elapsed = t0.elapsed();
    assert!(finished, "track with silence gap did not finish");
    assert!(
        elapsed < Duration::from_millis(2100),
        "expected silence skipper to trim the 1.6s silence gap, but playback took {elapsed:?}"
    );
}

/// Feature: Audio Analysis, ReplayGain & ABX
/// Rule: Analysis workflows must tolerate partial failures and preserve ABX statistical integrity
/// Scenario: Dynamic Range report handles unreadable tracks while reporting valid ones
#[test]
fn gherkin_33_dr_analysis_reports_valid_tracks_and_skips_corrupt() {
    let tmp = TempDir::new("g33");
    let w1 = tmp.path().join("01.wav");
    let w2 = tmp.path().join("02.wav");
    let bad = tmp.path().join("03_corrupt.flac");
    write_wav_file(&w1, 44_100, 600, 440.0);
    write_wav_file(&w2, 44_100, 600, 880.0);
    std::fs::write(&bad, b"NOT_A_FLAC_FILE").unwrap();

    let (mut app, ctx) = new_app(&tmp, None, false, None);
    let tracks = vec![
        make_track(w1, "Artist", "Artist", "Mixed", "One", "Rock", 600, 44_100),
        make_track(w2, "Artist", "Artist", "Mixed", "Two", "Rock", 600, 44_100),
        make_track(bad, "Artist", "Artist", "Mixed", "Corrupt", "Rock", 600, 44_100),
    ];
    seed_tracks_into_app(&mut app, tracks.clone());

    ToolActions {
        analyze_dr_tracks: Some(("Mixed Album".into(), tracks)),
        ..Default::default()
    }
    .apply(&mut app);

    let done = wait_until(&mut app, &ctx, Duration::from_secs(5), |a| {
        a.active_bg_jobs == 0 && a.modals.dr_report.open
    });
    assert!(done, "DR analysis modal did not open");
    let summary = app.modals.dr_report.summary.as_ref().unwrap();
    assert_eq!(summary.tracks.len(), 2);
    assert_eq!(summary.errors.len(), 1);
}

/// Feature: Audio Analysis, ReplayGain & ABX
/// Rule: Analysis workflows must tolerate partial failures and preserve ABX statistical integrity
/// Scenario: Album ReplayGain with clipping prevention clamps positive gain on hot masters
#[test]
fn gherkin_34_album_replaygain_clipping_prevention_clamps_hot_master() {
    let tmp = TempDir::new("g34");
    let quiet = tmp.path().join("quiet.wav");
    let hot = tmp.path().join("hot.wav");
    write_wav_samples(&quiet, 44_100, 800, |i, sr| {
        let s = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / sr as f32).sin() * 0.04;
        (s, s)
    });
    write_wav_samples(&hot, 44_100, 800, |i, sr| {
        let s = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / sr as f32).sin() * 0.99;
        (s, s)
    });

    let (mut app, ctx) = new_app(&tmp, None, false, None);
    let ids = seed_tracks_into_app(
        &mut app,
        vec![
            make_track(quiet, "Artist", "Artist", "DynAlbum", "Quiet", "Test", 800, 44_100),
            make_track(hot, "Artist", "Artist", "DynAlbum", "Hot", "Test", 800, 44_100),
        ],
    );
    let tracks: Vec<_> = ids.iter().map(|id| app.get_track(*id).unwrap().clone()).collect();

    ToolActions {
        scan_album_rg_tracks: Some(tracks),
        ..Default::default()
    }
    .apply(&mut app);

    let done = wait_until(&mut app, &ctx, Duration::from_secs(5), |a| {
        a.active_bg_jobs == 0
            && a.get_track(ids[1])
                .and_then(|t| t.replay_gain.album_peak)
                .is_some()
    });
    assert!(done, "Album ReplayGain scan did not finish");

    app.playback.replay_gain_mode = ReplayGainMode::Album;
    app.playback.rg_preamp_db = 6.0;
    app.playback.rg_prevent_clipping = true;

    let hot_track = app.get_track(ids[1]).unwrap();
    let peak = hot_track.replay_gain.album_peak.unwrap();
    let lin = app.playback.linear_gain_for(hot_track);
    assert!(
        lin * peak <= 1.0001,
        "clipping protection failed: linear_gain={lin}, album_peak={peak}"
    );
}

/// Feature: Audio Analysis, ReplayGain & ABX
/// Rule: Analysis workflows must tolerate partial failures and preserve ABX statistical integrity
/// Scenario: Switching between A, B, and X mid-playback preserves seek position and computes valid p-value
#[test]
fn gherkin_35_abx_switching_tracks_position_and_computes_p_value() {
    let tmp = TempDir::new("g35");
    let wa = tmp.path().join("a.wav");
    let wb = tmp.path().join("b.wav");
    write_wav_file(&wa, 44_100, 3000, 440.0);
    write_wav_file(&wb, 44_100, 3000, 440.0);

    let (mut app, ctx) = new_app(&tmp, None, false, None);
    let ta = make_track(wa, "A", "A", "ABX", "Lossless", "Test", 3000, 44_100);
    let tb = make_track(wb, "B", "B", "ABX", "Lossy", "Test", 3000, 44_100);
    seed_tracks_into_app(&mut app, vec![ta.clone(), tb.clone()]);

    ToolActions {
        open_abx: Some((ta.clone(), tb.clone())),
        ..Default::default()
    }
    .apply(&mut app);
    assert!(app.modals.abx.open);

    // Start slot A, seek to ~1200ms, then switch to B preserving position.
    app.playback.abx_playback_active = true;
    let rg_a = app.playback.linear_gain_for(&ta);
    app.audio.send(AudioCommand::QueueNext(None));
    app.audio.send(AudioCommand::PlayTrack {
        track: ta,
        replay_gain_linear: rg_a,
    });
    app.audio.send(AudioCommand::SeekMs(1200));
    assert!(app.playback.abx_playback_active);
    let playing = wait_until(&mut app, &ctx, Duration::from_secs(3), |a| {
        a.audio.metrics.position_ms() >= 1100
    });
    assert!(playing, "ABX slot A did not seek to 1200ms");

    let pos = app.audio.metrics.position_ms();
    let rg_b = app.playback.linear_gain_for(&tb);
    app.audio.send(AudioCommand::PlayTrack {
        track: tb,
        replay_gain_linear: rg_b,
    });
    app.audio.send(AudioCommand::SeekMs(pos));
    pump_once(&mut app, &ctx);
    assert!(app.audio.metrics.position_ms() >= 1000);

    for _ in 0..10 {
        let is_b = app.modals.abx.current_x_is_b;
        app.modals.abx.trials.push(AbxTrial {
            x_is_b: is_b,
            guessed_b: is_b,
        });
    }
    assert_eq!(app.modals.abx.correct_count(), 10);
    assert!(app.modals.abx.p_value() < 0.002);
    assert!(app.scrobble_tracker.active_summary().is_none());
}

/// Feature: Batch Audio Converter
/// Rule: Batch transcoding must honor CUE track boundaries and handle missing external encoders
/// Scenario: Converting selected CUE sub-tracks produces individual trimmed audio files
#[test]
fn gherkin_36_converter_cue_subtracks_produce_trimmed_files() {
    let tmp = TempDir::new("g36");
    let image = tmp.path().join("Image.wav");
    write_wav_file(&image, 44_100, 3000, 440.0);

    let cue_path = tmp.path().join("Image.cue");
    std::fs::write(
        &cue_path,
        "PERFORMER \"Artist\"\nTITLE \"Split Album\"\nFILE \"Image.wav\" WAVE\n  TRACK 01 AUDIO\n    TITLE \"Part One\"\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    TITLE \"Part Two\"\n    INDEX 01 00:01:00\n  TRACK 03 AUDIO\n    TITLE \"Part Three\"\n    INDEX 01 00:02:00\n",
    )
    .unwrap();

    let cue_tracks = parse_cue_file(&cue_path).unwrap();
    assert_eq!(cue_tracks.len(), 3);

    let (mut app, ctx) = new_app(&tmp, None, false, None);
    let out_dir = tmp.path().join("converted_out");

    // Drive real ConverterDialog -> spawn_converter for sub-tracks 1 and 2 (1.0s each).
    app.modals.converter = ConverterDialog {
        open: true,
        output_dir: out_dir.to_string_lossy().into_owned(),
        format: ConverterFormat::Wav,
        tracks: vec![cue_tracks[0].clone(), cue_tracks[1].clone()],
    };
    app.active_bg_jobs += 1;
    spawn_converter(
        out_dir.clone(),
        ConverterFormat::Wav,
        app.modals.converter.tracks.clone(),
        app.bg_tx.clone(),
    );

    let done = wait_until(&mut app, &ctx, Duration::from_secs(10), |a| {
        a.active_bg_jobs == 0
    });
    assert!(done, "converter job did not finish");

    let out_files: Vec<_> = std::fs::read_dir(&out_dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|x| x.path()))
        .collect();
    assert_eq!(out_files.len(), 2, "expected 2 trimmed WAV files: {out_files:?}");
    for f in out_files {
        let meta = read_track_metadata(&f).unwrap();
        assert!(
            meta.audio.duration_ms >= 850 && meta.audio.duration_ms <= 1150,
            "expected ~1000ms trimmed CUE track, got {}ms for {}",
            meta.audio.duration_ms,
            f.display()
        );
    }
}

/// Feature: Batch Audio Converter
/// Rule: Batch transcoding must honor CUE track boundaries and handle missing external encoders
/// Scenario: Converting to Opus or AAC when encoder invocation fails exits cleanly with diagnostics
#[test]
fn gherkin_37_converter_opus_missing_ffmpeg_fails_fast_and_clears_busy() {
    let tmp = TempDir::new("g37");
    let (mut app, ctx) = new_app(&tmp, None, false, None);

    // Point a non-existent/unreadable source and missing encoder scenario through real spawn_converter.
    let missing_src = tmp.path().join("does_not_exist.wav");
    let bad_track = make_track(
        missing_src,
        "Artist",
        "Artist",
        "Album",
        "Broken",
        "Test",
        1000,
        44_100,
    );

    app.active_bg_jobs += 1;
    app.converter_progress = Some((0, 1));
    spawn_converter(
        tmp.path().join("out"),
        ConverterFormat::Opus,
        vec![bad_track],
        app.bg_tx.clone(),
    );

    let done = wait_until(&mut app, &ctx, Duration::from_secs(5), |a| {
        a.active_bg_jobs == 0 && a.converter_progress.is_none()
    });
    assert!(done, "failed converter job left busy/progress stuck");
    assert!(
        app.console_log.iter().any(|l| l.contains("1 error(s)")),
        "expected converter failure logged to console: {:?}",
        app.console_log
    );
}

