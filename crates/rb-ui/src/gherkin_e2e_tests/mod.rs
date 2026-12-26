use crate::theme::apply_theme;
use crate::{KassetteApp, events};
use eframe::egui;
use rb_core::{
    AudioProperties, PlaybackState, ReplayGainInfo, TagMap, Track, TrackId,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

mod library_and_files;
mod playback_and_audio;
mod services_and_desktop;

static GHERKIN_SEQ: AtomicU64 = AtomicU64::new(1);

pub(super) struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub(super) fn new(prefix: &str) -> Self {
        let id = GHERKIN_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "kassette_gherkin_{prefix}_{}_{}",
            std::process::id(),
            id
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[allow(dead_code)]
#[derive(Default)]
pub(super) struct MemoryStorage {
    pub(super) map: HashMap<String, String>,
}

impl eframe::Storage for MemoryStorage {
    fn get_string(&self, key: &str) -> Option<String> {
        self.map.get(key).cloned()
    }
    fn set_string(&mut self, key: &str, value: String) {
        self.map.insert(key.to_string(), value);
    }
    fn remove_string(&mut self, key: &str) {
        self.map.remove(key);
    }
    fn flush(&mut self) {}
}

pub(super) fn new_app(
    tmp: &TempDir,
    storage: Option<&dyn eframe::Storage>,
    portable_mode: bool,
    ipc_rx: Option<std::sync::mpsc::Receiver<Vec<PathBuf>>>,
) -> (KassetteApp, egui::Context) {
    let ctx = egui::Context::default();
    let db_path = tmp.path().join("library.db");
    let app = KassetteApp::new_for_test(&ctx, storage, db_path, Vec::new(), portable_mode, ipc_rx);
    (app, ctx)
}

pub(super) fn pump_once(app: &mut KassetteApp, ctx: &egui::Context) {
    events::poll_external_events(app, ctx);
    app.poll_bg_jobs(ctx);
}

pub(super) fn wait_until(
    app: &mut KassetteApp,
    ctx: &egui::Context,
    timeout: Duration,
    mut pred: impl FnMut(&KassetteApp) -> bool,
) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        pump_once(app, ctx);
        if pred(app) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    pump_once(app, ctx);
    pred(app)
}

pub(super) fn run_headless_ui_frame(
    ctx: &egui::Context,
    raw_input: egui::RawInput,
    mut draw: impl FnMut(&mut egui::Ui),
) -> egui::FullOutput {
    let mut out = ctx.run_ui(raw_input, |ui| {
        draw(ui);
    });
    out.textures_delta.clear();
    out
}

pub(super) fn write_wav_file(path: &Path, sample_rate: u32, duration_ms: u64, freq_hz: f32) {
    write_wav_samples(path, sample_rate, duration_ms, |i, sr| {
        let s = (2.0 * std::f32::consts::PI * freq_hz * i as f32 / sr as f32).sin() * 0.35;
        (s, s)
    });
}

pub(super) fn write_wav_samples(
    path: &Path,
    sample_rate: u32,
    duration_ms: u64,
    mut gen_fn: impl FnMut(usize, u32) -> (f32, f32),
) {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).unwrap();
    }
    let frames = ((sample_rate as u64 * duration_ms) / 1000).max(1) as usize;
    let data_bytes = (frames * 4) as u32;
    let mut buf = Vec::with_capacity(44 + data_bytes as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    buf.extend_from_slice(b"WAVEfmt ");
    buf.extend_from_slice(&16_u32.to_le_bytes());
    buf.extend_from_slice(&1_u16.to_le_bytes());
    buf.extend_from_slice(&2_u16.to_le_bytes());
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&(sample_rate * 4).to_le_bytes());
    buf.extend_from_slice(&4_u16.to_le_bytes());
    buf.extend_from_slice(&16_u16.to_le_bytes());
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());
    for i in 0..frames {
        let (l, r) = gen_fn(i, sample_rate);
        let li = (l.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        let ri = (r.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        buf.extend_from_slice(&li.to_le_bytes());
        buf.extend_from_slice(&ri.to_le_bytes());
    }
    std::fs::write(path, buf).unwrap();
}

#[allow(clippy::too_many_arguments)]
pub(super) fn write_flac_via_ffmpeg(
    path: &Path,
    sample_rate: u32,
    duration_ms: u64,
    freq_hz: f32,
    title: &str,
    artist: &str,
    album: &str,
    track_num: u32,
) {
    let tmp_wav = path.with_extension("tmp_src.wav");
    write_wav_file(&tmp_wav, sample_rate, duration_ms, freq_hz);
    let out = Command::new("ffmpeg")
        .args([
            "-y",
            "-v",
            "error",
            "-i",
            tmp_wav.to_str().unwrap(),
            "-metadata",
            &format!("title={title}"),
            "-metadata",
            &format!("artist={artist}"),
            "-metadata",
            &format!("album={album}"),
            "-metadata",
            &format!("track={track_num}"),
            "-c:a",
            "flac",
            path.to_str().unwrap(),
        ])
        .output()
        .expect("ffmpeg must be available to generate real FLAC fixture");
    let _ = std::fs::remove_file(&tmp_wav);
    assert!(
        out.status.success(),
        "ffmpeg FLAC generation failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

pub(super) fn write_mkv_via_ffmpeg(path: &Path, duration_ms: u64, freq_hz: f32) {
    let tmp_wav = path.with_extension("tmp_src.wav");
    write_wav_file(&tmp_wav, 44_100, duration_ms, freq_hz);
    let out = Command::new("ffmpeg")
        .args([
            "-y",
            "-v",
            "error",
            "-i",
            tmp_wav.to_str().unwrap(),
            "-c:a",
            "libopus",
            path.to_str().unwrap(),
        ])
        .output()
        .expect("ffmpeg must be available to generate real MKV fixture");
    let _ = std::fs::remove_file(&tmp_wav);
    assert!(
        out.status.success(),
        "ffmpeg MKV generation failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn make_track(
    path: PathBuf,
    artist: &str,
    album_artist: &str,
    album: &str,
    title: &str,
    genre: &str,
    dur_ms: u64,
    sample_rate: u32,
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
            sample_rate,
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

pub(super) fn seed_tracks_into_app(app: &mut KassetteApp, tracks: Vec<Track>) -> Vec<TrackId> {
    let mut ids = Vec::with_capacity(tracks.len());
    for mut t in tracks {
        let tc = t.clone();
        let tid = app
            .write_db_sync(move |db| db.upsert_single_track(&tc))
            .unwrap();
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

pub(super) fn default_tokens(ctx: &egui::Context, app: &KassetteApp) -> crate::theme::ThemeTokens {
    apply_theme(ctx, &app.appearance.theme, None)
}

