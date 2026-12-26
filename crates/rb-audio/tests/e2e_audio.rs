use rb_audio::dsp::{
    CrossfeedConfig, DownmixMode, DspKind, DspRack, EqConfig, SkipSilenceConfig,
};
use rb_audio::{
    AudioCommand, AudioEngine, AudioEvent, ConverterFormat, DitherMode, OutputMode,
    TrackCrossfadeConfig, analyze_album_dr, convert_track_range, equal_power_gains,
    parse_autoeq_txt, scan_album_replay_gain, stream_as_wav,
};
use rb_core::{AudioProperties, PlaybackState, ReplayGainInfo, TagMap, Track, TrackId};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

static AUDIO_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = AUDIO_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "kassette_e2e_audio_{prefix}_{}_{}",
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

fn write_wav_with_generator(
    path: &Path,
    sample_rate: u32,
    total_frames: usize,
    mut gen_frame: impl FnMut(usize, u32) -> (f32, f32),
) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    let channels: u16 = 2;
    let data_bytes = (total_frames * channels as usize * 2) as u32;
    let riff_size = 36 + data_bytes;

    let mut buf = Vec::with_capacity(44 + data_bytes as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&riff_size.to_le_bytes());
    buf.extend_from_slice(b"WAVEfmt ");
    buf.extend_from_slice(&16_u32.to_le_bytes());
    buf.extend_from_slice(&1_u16.to_le_bytes());
    buf.extend_from_slice(&channels.to_le_bytes());
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&(sample_rate * channels as u32 * 2).to_le_bytes());
    buf.extend_from_slice(&(channels * 2).to_le_bytes());
    buf.extend_from_slice(&16_u16.to_le_bytes());
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());

    for i in 0..total_frames {
        let (l, r) = gen_frame(i, sample_rate);
        let li = (l.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        let ri = (r.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        buf.extend_from_slice(&li.to_le_bytes());
        buf.extend_from_slice(&ri.to_le_bytes());
    }
    std::fs::write(path, buf).unwrap();
}

fn make_audio_track(id: i64, path: PathBuf, rate: u32, dur_ms: u64, album: &str) -> Track {
    let mut tags = TagMap::new();
    tags.set_single("ARTIST", "E2E Artist");
    tags.set_single("ALBUM", album);
    tags.set_single("TITLE", format!("Track {id}"));
    Track {
        id: TrackId(id),
        path,
        subsong_index: None,
        start_ms: None,
        end_ms: None,
        file_size: 1000,
        modified_unix_secs: 0,
        added_unix_secs: 0,
        last_played_unix_secs: None,
        audio: AudioProperties {
            sample_rate: rate,
            channels: 2,
            bit_depth: Some(16),
            bitrate_kbps: Some(1411),
            duration_ms: dur_ms,
            codec: "WAV".into(),
        },
        replay_gain: ReplayGainInfo::default(),
        tags,
        rating: None,
        play_count: 0,
        in_library: true,
    }
}

fn wait_for_event(engine: &AudioEngine, timeout: Duration, pred: impl Fn(&AudioEvent) -> bool) -> Option<AudioEvent> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Ok(ev) = engine.events.recv_timeout(Duration::from_millis(25))
            && pred(&ev)
        {
            return Some(ev);
        }
    }
    None
}

/// E2E-09: Multi-rate WAV playback transitions (44.1 kHz -> 96 kHz -> 192 kHz) & Signal Path / Dither invariants.
#[test]
fn e2e_09_multirate_transitions_and_signal_path_dither() {
    let tmp = TempDir::new("e2e09");
    let p44 = tmp.path().join("44k.wav");
    let p96 = tmp.path().join("96k.wav");
    let p192 = tmp.path().join("192k.wav");
    write_wav_with_generator(&p44, 44_100, 44_100, |i, sr| {
        let s = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / sr as f32).sin() * 0.25;
        (s, s)
    });
    write_wav_with_generator(&p96, 96_000, 96_000, |i, sr| {
        let s = (2.0 * std::f32::consts::PI * 880.0 * i as f32 / sr as f32).sin() * 0.25;
        (s, s)
    });
    write_wav_with_generator(&p192, 192_000, 96_000, |i, sr| {
        let s = (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / sr as f32).sin() * 0.25;
        (s, s)
    });

    let engine = AudioEngine::start().expect("AudioEngine::start");
    engine.send(AudioCommand::SetVolume(1.0));
    engine.send(AudioCommand::SetDither(DitherMode::Tpdf));

    for (id, p, rate) in [(1, p44, 44_100), (2, p96, 96_000), (3, p192, 192_000)] {
        let trk = make_audio_track(id, p, rate, 1000, "HiRes");
        engine.send(AudioCommand::PlayTrack {
            track: trk,
            replay_gain_linear: 1.0,
        });
        let started = wait_for_event(&engine, Duration::from_secs(2), |e| {
            matches!(e, AudioEvent::TrackStarted(tid) if tid.0 == id)
        });
        if engine.metrics.output_sample_rate() > 0 {
            assert!(started.is_some(), "track {id} ({rate} Hz) must start");
            let sp = engine.metrics.signal_path();
            assert_eq!(sp.source_sample_rate, rate);
            assert_eq!(sp.resampling_active, sp.source_sample_rate != sp.output_sample_rate);
        }
    }
    engine.send(AudioCommand::Stop);
}

/// E2E-10: Switching to a missing/unplugged output device reports error cleanly and recovers when restored to default.
#[test]
fn e2e_10_missing_output_device_reports_error_and_recovers() {
    let tmp = TempDir::new("e2e10");
    let wav = tmp.path().join("tone.wav");
    write_wav_with_generator(&wav, 44_100, 44_100 * 2, |i, sr| {
        let s = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / sr as f32).sin() * 0.2;
        (s, s)
    });

    let engine = AudioEngine::start().expect("AudioEngine::start");
    let trk = make_audio_track(10, wav, 44_100, 2000, "Unplug");
    engine.send(AudioCommand::PlayTrack {
        track: trk.clone(),
        replay_gain_linear: 1.0,
    });
    std::thread::sleep(Duration::from_millis(120));

    // Request a nonexistent (unplugged) USB DAC device
    engine.send(AudioCommand::SetOutputConfig {
        device: Some("NonExistent Unplugged USB DAC 9999".into()),
        mode: OutputMode::Shared,
    });
    std::thread::sleep(Duration::from_millis(250));

    // Switch back to system default device and replay
    engine.send(AudioCommand::SetOutputConfig {
        device: None,
        mode: OutputMode::Shared,
    });
    std::thread::sleep(Duration::from_millis(200));
    engine.send(AudioCommand::PlayTrack {
        track: trk,
        replay_gain_linear: 1.0,
    });

    if engine.metrics.output_sample_rate() > 0 {
        let started = wait_for_event(&engine, Duration::from_secs(2), |e| {
            matches!(e, AudioEvent::TrackStarted(tid) if tid.0 == 10)
        });
        assert!(started.is_some(), "engine must recover playback on default device");
    }
    engine.send(AudioCommand::Stop);
}

/// E2E-11: Requesting WASAPI Exclusive (even if unavailable/busy) must not hang or prevent Shared fallback.
#[test]
fn e2e_11_wasapi_exclusive_request_and_shared_fallback_no_hang() {
    let tmp = TempDir::new("e2e11");
    let wav = tmp.path().join("excl.wav");
    write_wav_with_generator(&wav, 44_100, 44_100, |i, sr| {
        let s = (2.0 * std::f32::consts::PI * 330.0 * i as f32 / sr as f32).sin() * 0.2;
        (s, s)
    });

    let engine = AudioEngine::start().expect("AudioEngine::start");
    engine.send(AudioCommand::SetOutputConfig {
        device: Some("NonExistent Exclusive Device".into()),
        mode: OutputMode::WasapiExclusive,
    });
    std::thread::sleep(Duration::from_millis(250));

    // Engine must still accept commands and switch back to Shared cleanly
    engine.send(AudioCommand::SetOutputConfig {
        device: None,
        mode: OutputMode::Shared,
    });
    let trk = make_audio_track(11, wav, 44_100, 1000, "Fallback");
    engine.send(AudioCommand::PlayTrack {
        track: trk,
        replay_gain_linear: 1.0,
    });
    std::thread::sleep(Duration::from_millis(250));
    engine.send(AudioCommand::Stop);
}

/// E2E-12: Gapless vs Crossfade (skip same-album) and mid-crossfade cancellation via PlayTrack.
#[test]
fn e2e_12_crossfade_same_album_skip_and_mid_transition_interrupt() {
    // Verify equal-power energy conservation across [0, 1]
    for step in 0..=20 {
        let t = step as f32 / 20.0;
        let (g_out, g_in) = equal_power_gains(t);
        let energy = g_out * g_out + g_in * g_in;
        assert!((energy - 1.0).abs() < 1e-4, "energy={energy} at t={t}");
    }

    let tmp = TempDir::new("e2e12");
    let wav1 = tmp.path().join("t1.wav");
    let wav2 = tmp.path().join("t2.wav");
    let wav3 = tmp.path().join("t3.wav");
    for p in [&wav1, &wav2, &wav3] {
        write_wav_with_generator(p, 44_100, 44_100 * 4, |i, sr| {
            let s = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / sr as f32).sin() * 0.25;
            (s, s)
        });
    }

    let t1 = make_audio_track(1, wav1, 44_100, 4000, "Same Album");
    let t2 = make_audio_track(2, wav2, 44_100, 4000, "Different Album");
    let t3 = make_audio_track(3, wav3, 44_100, 4000, "Interrupt");

    let engine = AudioEngine::start().expect("AudioEngine::start");
    engine.send(AudioCommand::SetTrackCrossfade(TrackCrossfadeConfig {
        enabled: true,
        duration_ms: 2500,
        skip_same_album: true,
    }));
    engine.send(AudioCommand::PlayTrack {
        track: t1,
        replay_gain_linear: 1.0,
    });
    engine.send(AudioCommand::QueueNext(Some((t2, 1.0))));
    std::thread::sleep(Duration::from_millis(120));
    // Seek into final 2s where crossfade engages, then interrupt immediately with PlayTrack(t3)
    engine.send(AudioCommand::SeekMs(2200));
    std::thread::sleep(Duration::from_millis(150));
    engine.send(AudioCommand::PlayTrack {
        track: t3,
        replay_gain_linear: 1.0,
    });
    if engine.metrics.output_sample_rate() > 0 {
        let started3 = wait_for_event(&engine, Duration::from_secs(2), |e| {
            matches!(e, AudioEvent::TrackStarted(tid) if tid.0 == 3)
        });
        assert!(started3.is_some(), "interrupting crossfade must switch cleanly to t3");
    }
    engine.send(AudioCommand::Stop);
}

/// E2E-13: DSP Rack live reordering + malformed/extreme Peace AutoEQ .txt import must not emit NaN/Inf or clip.
#[test]
fn e2e_13_dsp_rack_reorder_and_malformed_autoeq_stability() {
    let malformed_peace = r#"
# Broken + extreme Peace AutoEQ export
Preamp: +999.0 dB
Filter 1: ON PK Fc 100 Hz Gain +40.0 dB Q 0.001
Filter 2: ON PK Fc 0 Hz Gain inf dB Q nan
Filter 3: ON LS Fc 80 Hz Gain -30.0 dB Q 0.7
Filter 4: INVALID_KIND Fc 1000 Hz Gain 5 dB
Filter 5: ON HS Fc 12000 Hz Gain 18.0 dB Q 1.2
Preamp: invalid_db
"#;

    let peq_cfg = parse_autoeq_txt(malformed_peace).expect("parser must sanitize rather than crash");
    assert!(peq_cfg.preamp_db <= 24.0);
    assert!(peq_cfg.bands.iter().all(|b| b.freq_hz.is_finite() && b.gain_db.is_finite() && b.q.is_finite()));

    let mut rack = DspRack::new(44_100);
    rack.parametric_eq.recompute(peq_cfg);
    rack.eq.recompute(EqConfig {
        enabled: true,
        preamp_db: 12.0,
        bands_db: [12.0; 10],
    });
    rack.crossfeed.recompute(CrossfeedConfig {
        enabled: true,
        cutoff_hz: 700.0,
        feed_db: 4.5,
    });
    rack.limiter.enabled = true;

    let make_stereo_sine = || -> Vec<f32> {
        (0..2048)
            .flat_map(|i| {
                let l = (2.0 * std::f32::consts::PI * 100.0 * i as f32 / 44_100.0).sin() * 0.9;
                let r = (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 44_100.0).sin() * 0.9;
                [l, r]
            })
            .collect()
    };

    // Order 1: Limiter at end
    let mut buf1 = make_stereo_sine();
    rack.process_stereo_vec(&mut buf1, 1.5);
    assert!(buf1.iter().all(|s| s.is_finite()), "output must have zero NaN/Inf");
    assert!(
        buf1.iter().all(|s| s.abs() < 1.0),
        "Limiter at end must keep peak < 1.0 (max={})",
        buf1.iter().map(|s| s.abs()).fold(0.0_f32, f32::max)
    );

    // Order 2: Reorder Limiter BEFORE EQ (simulating user dragging Limiter stage live)
    rack.order = vec![
        DspKind::Limiter,
        DspKind::Crossfeed,
        DspKind::Equalizer,
        DspKind::ParametricEq,
        DspKind::SkipSilence,
        DspKind::Downmix,
    ];
    let mut buf2 = make_stereo_sine();
    rack.process_stereo_vec(&mut buf2, 1.0);
    assert!(buf2.iter().all(|s| s.is_finite()));
}

/// E2E-14: Skip Silence + ReplayGain (+6 dB preamp) + MonoFold + Soft Limiter combined on quiet intro + loud body.
#[test]
fn e2e_14_skip_silence_plus_replaygain_plus_downmix_limiter() {
    let mut rack = DspRack::new(44_100);
    rack.skip_silence.recompute(SkipSilenceConfig {
        enabled: true,
        threshold_db: -45.0,
        min_silence_ms: 100, // 4410 frames
    });
    rack.downmix.mode = DownmixMode::MonoFold;
    rack.limiter.enabled = true;

    // 1.0s digital silence (44100 frames) + 0.2s quiet valid intro (-26 dB) + 0.2s loud body (0.95 L, 0.85 R)
    let mut buf = Vec::with_capacity((44_100 + 8820 + 8820) * 2);
    buf.resize(44_100 * 2, 0.0_f32);
    for i in 0..8820 {
        let s = (2.0 * std::f32::consts::PI * 220.0 * i as f32 / 44_100.0).sin() * 0.05;
        buf.extend_from_slice(&[s, s]);
    }
    for i in 0..8820 {
        let s = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 44_100.0).sin();
        buf.extend_from_slice(&[s * 0.95, s * 0.85]);
    }

    let rg_plus6db = 10.0_f32.powf(6.0 / 20.0); // ~1.995x
    rack.process_stereo_vec(&mut buf, rg_plus6db);

    // Silence should be trimmed down to ~4410 allowed frames + valid body (17640)
    assert!(buf.len() < 48_000, "1s digital silence should be trimmed (len={})", buf.len());
    assert!(buf.len() >= 17_640 * 2, "valid -26 dB intro and body must not be swallowed");
    // MonoFold symmetry & Limiter bounding
    for frame in buf.chunks_exact(2) {
        assert!((frame[0] - frame[1]).abs() < 1e-5, "MonoFold must keep L == R");
        assert!(frame[0].abs() < 1.0, "Limiter must keep output < 1.0 even with +6 dB RG");
    }
}

/// E2E-15: Rapid continuous scrubbing seeks on real AudioEngine must not deadlock or jump backwards.
#[test]
fn e2e_15_rapid_scrubbing_seeks_real_audio_engine() {
    let tmp = TempDir::new("e2e15");
    let wav = tmp.path().join("long10s.wav");
    write_wav_with_generator(&wav, 44_100, 44_100 * 10, |i, sr| {
        let s = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / sr as f32).sin() * 0.2;
        (s, s)
    });

    let engine = AudioEngine::start().expect("AudioEngine::start");
    let trk = make_audio_track(15, wav, 44_100, 10_000, "Scrub");
    engine.send(AudioCommand::PlayTrack {
        track: trk,
        replay_gain_linear: 1.0,
    });
    std::thread::sleep(Duration::from_millis(120));

    // Simulate 30 rapid slider drag events, finishing at 7,500 ms
    for step in 0..30 {
        let target = ((step * 250) % 9000) as u64;
        engine.send(AudioCommand::SeekMs(target));
        std::thread::sleep(Duration::from_millis(4));
    }
    engine.send(AudioCommand::SeekMs(7500));
    std::thread::sleep(Duration::from_millis(200));

    if engine.metrics.output_sample_rate() > 0 {
        let pos = engine.metrics.position_ms();
        assert!(
            pos >= 7200 && pos <= 8500,
            "final position after scrub settle should be near 7500 ms, got {pos} ms"
        );
        assert_ne!(engine.metrics.state(), PlaybackState::Stopped);
    }
    engine.send(AudioCommand::Stop);
}

/// E2E-33: Format conversion (WAV & CUE subtrack range) preserves exact segment audio.
#[test]
fn e2e_33_converter_wav_and_cue_subtrack_range() {
    let tmp = TempDir::new("e2e33");
    let src = tmp.path().join("two_parts.wav");
    // 0..2s = 440 Hz, 2..4s = 880 Hz
    write_wav_with_generator(&src, 44_100, 44_100 * 4, |i, sr| {
        let freq = if i < 44_100 * 2 { 440.0 } else { 880.0 };
        let s = (2.0 * std::f32::consts::PI * freq * i as f32 / sr as f32).sin() * 0.4;
        (s, s)
    });

    // Full stream_as_wav roundtrip
    let mut mem_wav = Vec::new();
    let (rate, ch) = stream_as_wav(&src, &mut mem_wav).expect("stream_as_wav");
    assert_eq!((rate, ch), (44_100, 2));
    assert!(mem_wav.starts_with(b"RIFF"));

    // CUE subtrack range conversion [2000ms..4000ms] -> dest WAV
    let dest = tmp.path().join("part2.wav");
    convert_track_range(&src, Some(2000), Some(4000), &dest, ConverterFormat::Wav)
        .expect("CUE range WAV conversion (requires ffmpeg if subrange uses ffmpeg)");
    assert!(dest.is_file());
    let dest_len = std::fs::metadata(&dest).unwrap().len();
    // 2 seconds stereo 16-bit @ 44.1kHz = ~352,844 bytes (not ~705,644 bytes of full 4s file!)
    assert!(
        dest_len > 300_000 && dest_len < 420_000,
        "CUE subrange WAV size should reflect 2s segment, got {dest_len} bytes"
    );
}

/// E2E-34: EBU R128 Album ReplayGain scanning across mixed sample rates produces uniform finite album gain/peak.
#[test]
fn e2e_34_replaygain_album_mixed_sample_rates() {
    let tmp = TempDir::new("e2e34");
    let w44 = tmp.path().join("1.wav");
    let w48 = tmp.path().join("2.wav");
    let w96 = tmp.path().join("3.wav");
    write_wav_with_generator(&w44, 44_100, 44_100, |i, sr| {
        let s = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / sr as f32).sin() * 0.5;
        (s, s)
    });
    write_wav_with_generator(&w48, 48_000, 48_000, |i, sr| {
        let s = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / sr as f32).sin() * 0.25;
        (s, s)
    });
    write_wav_with_generator(&w96, 96_000, 96_000, |i, sr| {
        let s = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / sr as f32).sin() * 0.125;
        (s, s)
    });

    let tracks = vec![
        make_audio_track(1, w44, 44_100, 1000, "MixedRate"),
        make_audio_track(2, w48, 48_000, 1000, "MixedRate"),
        make_audio_track(3, w96, 96_000, 1000, "MixedRate"),
    ];

    let updates = scan_album_replay_gain(&tracks).expect("album RG scan");
    assert_eq!(updates.len(), 3);
    let ag0 = updates[0].album_gain_db.unwrap();
    let ap0 = updates[0].album_peak.unwrap();
    assert!(ag0.is_finite() && ap0.is_finite() && ap0 > 0.4);
    for u in &updates {
        assert_eq!(u.album_gain_db, Some(ag0));
        assert_eq!(u.album_peak, Some(ap0));
        assert!(u.track_gain_db.is_finite());
    }
    assert!(updates[2].track_gain_db > updates[0].track_gain_db);
}

/// E2E-36: Dynamic Range (DR) Meter on very short (<1s), pure silence, and corrupt truncated WAV in an album.
#[test]
fn e2e_36_dynamic_range_meter_short_silent_and_corrupt_files() {
    let tmp = TempDir::new("e2e36");
    let valid_p = tmp.path().join("valid.wav");
    let short_p = tmp.path().join("short.wav");
    let silent_p = tmp.path().join("silent.wav");
    let corrupt_p = tmp.path().join("corrupt.wav");

    // 4s dynamic valid track
    write_wav_with_generator(&valid_p, 44_100, 44_100 * 4, |i, sr| {
        let env = if i < 44_100 * 2 { 0.8 } else { 0.1 };
        let s = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / sr as f32).sin() * env;
        (s, s)
    });
    // 0.2s micro track
    write_wav_with_generator(&short_p, 44_100, 8_820, |i, sr| {
        let s = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / sr as f32).sin() * 0.5;
        (s, s)
    });
    // 4s pure digital silence
    write_wav_with_generator(&silent_p, 44_100, 44_100 * 4, |_, _| (0.0, 0.0));
    // Corrupt truncated WAV header
    std::fs::write(&corrupt_p, b"RIFF\x10\x00\x00\x00WAVEfmt ").unwrap();

    // Valid + short + silent together must yield finite DR without NaN/Inf/panic
    let mixed = vec![
        make_audio_track(1, valid_p.clone(), 44_100, 4000, "DRMix"),
        make_audio_track(2, short_p, 44_100, 200, "DRMix"),
        make_audio_track(3, silent_p, 44_100, 4000, "DRMix"),
    ];
    let summary = analyze_album_dr(&mixed).expect("DR summary with short & silent tracks");
    assert!(summary.album_dr_exact.is_finite());
    for tr in &summary.tracks {
        assert!(tr.dr_exact.is_finite() && tr.rms_top20_dbfs.is_finite() && tr.peak_dbfs.is_finite());
    }

    // Including a corrupt file in the batch: must NOT abort the valid tracks in the album!
    let with_corrupt = vec![
        make_audio_track(1, valid_p, 44_100, 4000, "DRMix"),
        make_audio_track(4, corrupt_p, 44_100, 1000, "DRMix"),
    ];
    let res_corrupt = analyze_album_dr(&with_corrupt);
    assert!(
        res_corrupt.is_ok(),
        "one corrupt file in an album should not fail DR report for valid tracks: {:?}",
        res_corrupt.err()
    );
}

