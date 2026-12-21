use crate::RustbarApp;
use crate::artwork_cache::ArtworkKey;
use crate::musicbrainz::{MbReleaseCandidate, apply_release_to_track};
use crossbeam_channel::Sender;
use eframe::egui;
use egui::ColorImage;
use rayon::prelude::*;
use rb_audio::{
    ConverterFormat, TrackReplayGainUpdate, convert_track_range, scan_album_replay_gain,
    scan_replay_gain,
};
use rb_core::{Track, TrackId};
use rb_library::ops::{
    apply_replay_gain_to_track, embed_album_art, export_album_art, move_track_file,
    preview_target_path, write_track_tags,
};
use rb_library::{LibraryDb, ScanStats};
use rb_titlefmt::TitleFormat;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tracing::{error, warn};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileDialogTarget {
    ImportAudioFiles,
    AddLibraryRoot,
    FileOpsTargetDir,
    ConverterOutputDir,
}

static FILE_DIALOG_ACTIVE: AtomicBool = AtomicBool::new(false);

fn run_file_dialog_thread(f: impl FnOnce() + Send + 'static) {
    if FILE_DIALOG_ACTIVE
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    std::thread::spawn(move || {
        f();
        FILE_DIALOG_ACTIVE.store(false, Ordering::Release);
    });
}

pub(crate) fn spawn_pick_files(
    target: FileDialogTarget,
    filter: Option<(&'static str, &'static [&'static str])>,
    tx: Sender<BgJobMsg>,
) {
    run_file_dialog_thread(move || {
        let mut dlg = rfd::FileDialog::new();
        if let Some((name, exts)) = filter {
            dlg = dlg.add_filter(name, exts);
        }
        if let Some(paths) = dlg.pick_files()
            && !paths.is_empty()
        {
            let _ = tx.send(BgJobMsg::FileDialogPaths { target, paths });
        }
    });
}

pub(crate) fn spawn_pick_folder(target: FileDialogTarget, tx: Sender<BgJobMsg>) {
    run_file_dialog_thread(move || {
        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
            let _ = tx.send(BgJobMsg::FileDialogPaths {
                target,
                paths: vec![dir],
            });
        }
    });
}

pub(crate) fn spawn_export_playlist(
    raw_name: String,
    visible_tracks: Vec<Track>,
    tx: Sender<BgJobMsg>,
) {
    let safe_stem: String = raw_name
        .trim()
        .chars()
        .map(|c| match c {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let default_name = if safe_stem.is_empty() {
        "playlist.m3u8".to_string()
    } else {
        format!("{safe_stem}.m3u8")
    };
    run_file_dialog_thread(move || {
        if let Some(dest) = rfd::FileDialog::new()
            .set_file_name(&default_name)
            .add_filter("M3U8 Playlist", &["m3u8"])
            .add_filter("PLS Playlist", &["pls"])
            .save_file()
        {
            let is_pls = dest
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("pls"));
            let res = if is_pls {
                rb_library::m3u::export_pls(&dest, &visible_tracks)
            } else {
                rb_library::m3u::export_m3u8(&dest, &visible_tracks)
            };
            match res {
                Ok(()) => {
                    let _ = tx.send(BgJobMsg::Info(format!(
                        "Saved playlist to {}",
                        dest.display()
                    )));
                }
                Err(e) => {
                    let _ = tx.send(BgJobMsg::Error(format!("Playlist export error: {e}")));
                }
            }
        }
    });
}

pub(crate) fn spawn_import_autoeq(tx: Sender<BgJobMsg>) {
    run_file_dialog_thread(move || {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("AutoEQ / Peace Preset", &["txt"])
            .pick_file()
        {
            let res = std::fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|raw| rb_audio::parse_autoeq_txt(&raw));
            let _ = tx.send(BgJobMsg::AutoEqImported(res));
        }
    });
}

pub(crate) fn spawn_pick_cover_embed(tracks: Vec<Track>, tx: Sender<BgJobMsg>) {
    run_file_dialog_thread(move || {
        if let Some(img_path) = rfd::FileDialog::new()
            .add_filter("Images", &["jpg", "jpeg", "png", "webp", "gif"])
            .pick_file()
        {
            match std::fs::read(&img_path) {
                Ok(img_bytes) => {
                    let _ = tx.send(BgJobMsg::CoverBytesPicked { tracks, img_bytes });
                }
                Err(e) => {
                    let _ = tx.send(BgJobMsg::Error(format!(
                        "Failed to read cover image {}: {e}",
                        img_path.display()
                    )));
                }
            }
        }
    });
}

pub(crate) fn spawn_export_cover(src_path: PathBuf, tx: Sender<BgJobMsg>) {
    run_file_dialog_thread(move || {
        if let Some(dest) = rfd::FileDialog::new()
            .set_file_name("cover.jpg")
            .save_file()
        {
            match export_album_art(&src_path, &dest) {
                Ok(()) => {
                    let _ = tx.send(BgJobMsg::Info(format!(
                        "Exported cover art to {}",
                        dest.display()
                    )));
                }
                Err(e) => {
                    let _ = tx.send(BgJobMsg::Error(format!("Export cover failed: {e}")));
                }
            }
        }
    });
}

pub(crate) fn spawn_save_dr_report(report_text: String, tx: Sender<BgJobMsg>) {
    run_file_dialog_thread(move || {
        if let Some(dest) = rfd::FileDialog::new()
            .set_file_name("dr_report.txt")
            .save_file()
        {
            match std::fs::write(&dest, report_text) {
                Ok(()) => {
                    let _ = tx.send(BgJobMsg::Info(format!(
                        "Saved DR report to {}",
                        dest.display()
                    )));
                }
                Err(e) => {
                    let _ = tx.send(BgJobMsg::Error(format!("Save DR report failed: {e}")));
                }
            }
        }
    });
}

pub(crate) enum BgJobMsg {
    ScanDone {
        stats: ScanStats,
        tracks: Vec<Track>,
    },
    ReplayGainDone {
        track: Track,
    },
    AlbumReplayGainDone {
        updates: Vec<TrackReplayGainUpdate>,
    },
    WaveformDone {
        track_id: TrackId,
        peaks: Vec<f32>,
    },
    WaveformFailed {
        track_id: TrackId,
    },
    ThumbArtworkDone {
        key: ArtworkKey,
        image: Option<ColorImage>,
        dominant_rgb: Option<[u8; 3]>,
    },
    FullArtworkDone {
        track_id: TrackId,
        image: Option<ColorImage>,
    },
    FileOpsDone {
        moved: usize,
        errors: usize,
        error_samples: Vec<String>,
        tracks: Vec<Track>,
    },
    ConverterProgress {
        done: usize,
        total: usize,
    },
    ConverterDone {
        converted: usize,
        errors: usize,
        error_samples: Vec<String>,
    },
    LyricsFetched {
        track_id: TrackId,
        result: Result<Option<String>, String>,
    },
    DrAnalysisDone {
        title: String,
        summary: rb_audio::AlbumDrSummary,
    },
    RadioSearchDone(Result<Vec<crate::radio::RadioStation>, String>),
    CoverEmbedded {
        track_ids: Vec<TrackId>,
        errors: Vec<String>,
    },
    MbSearchDone(Result<Vec<MbReleaseCandidate>, String>),
    MbDetailDone(Result<(MbReleaseCandidate, Option<Vec<u8>>), String>),
    MbApplyDone {
        updated_tracks: Vec<Track>,
        errors: Vec<String>,
    },
    ImportPathsDone {
        target_playlist_idx: Option<usize>,
        tracks: Vec<Track>,
        added_ids: Vec<TrackId>,
        label: String,
    },
    FileDialogPaths {
        target: FileDialogTarget,
        paths: Vec<PathBuf>,
    },
    AutoEqImported(Result<rb_audio::ParametricEqConfig, String>),
    CoverBytesPicked {
        tracks: Vec<Track>,
        img_bytes: Vec<u8>,
    },
    Info(String),
    Warning(String),
    Error(String),
}

pub(crate) fn spawn_album_rg_scan(album_tracks: Vec<Track>, tx: Sender<BgJobMsg>) {
    std::thread::spawn(move || match scan_album_replay_gain(&album_tracks) {
        Ok(updates) => {
            for u in &updates {
                if let Some(orig) = album_tracks.iter().find(|t| t.id == u.track_id)
                    && orig.subsong_index.is_none()
                {
                    let mut updated = orig.clone();
                    apply_replay_gain_to_track(
                        &mut updated,
                        u.track_gain_db,
                        u.track_peak,
                        u.album_gain_db,
                        u.album_peak,
                    );
                    if let Err(e) = write_track_tags(&updated.path, &updated.tags) {
                        warn!(
                            "Failed to write ReplayGain tags to {}: {e}",
                            updated.path.display()
                        );
                        let _ = tx.send(BgJobMsg::Warning(format!(
                            "ReplayGain tag write failed for {}: {e}",
                            updated.path.display()
                        )));
                    }
                }
            }
            let _ = tx.send(BgJobMsg::AlbumReplayGainDone { updates });
        }
        Err(e) => {
            let _ = tx.send(BgJobMsg::Error(e.to_string()));
        }
    });
}

pub(crate) fn spawn_track_rg_scan(mut track: Track, tx: Sender<BgJobMsg>) {
    std::thread::spawn(move || match scan_replay_gain(&track.path) {
        Ok((gain_db, peak)) => {
            apply_replay_gain_to_track(&mut track, gain_db, peak, None, None);
            if track.subsong_index.is_none()
                && let Err(e) = write_track_tags(&track.path, &track.tags)
            {
                warn!(
                    "Failed to write ReplayGain tag to {}: {e}",
                    track.path.display()
                );
                let _ = tx.send(BgJobMsg::Warning(format!(
                    "ReplayGain tag write failed for {}: {e}",
                    track.path.display()
                )));
            }
            let _ = tx.send(BgJobMsg::ReplayGainDone { track });
        }
        Err(e) => {
            let _ = tx.send(BgJobMsg::Error(e.to_string()));
        }
    });
}

pub(crate) fn spawn_dr_analysis(title: String, tracks: Vec<Track>, tx: Sender<BgJobMsg>) {
    std::thread::spawn(move || match rb_audio::analyze_album_dr(&tracks) {
        Ok(summary) => {
            let _ = tx.send(BgJobMsg::DrAnalysisDone { title, summary });
        }
        Err(e) => {
            let _ = tx.send(BgJobMsg::Error(format!("DR analysis failed: {e}")));
        }
    });
}

pub(crate) fn spawn_cover_embed(tracks: Vec<Track>, img_bytes: Vec<u8>, tx: Sender<BgJobMsg>) {
    std::thread::spawn(move || {
        let mut embedded_ids = Vec::new();
        let mut errors = Vec::new();
        for t in &tracks {
            if t.subsong_index.is_some() || t.is_stream() {
                continue;
            }
            match embed_album_art(&t.path, &img_bytes) {
                Ok(()) => embedded_ids.push(t.id),
                Err(e) => errors.push(format!("{}: {e}", t.path.display())),
            }
        }
        let _ = tx.send(BgJobMsg::CoverEmbedded {
            track_ids: embedded_ids,
            errors,
        });
    });
}

pub(crate) fn spawn_lyrics_fetch(tid: TrackId, track: Track, tx: Sender<BgJobMsg>) {
    let artist = rb_titlefmt::resolve_field("artist", &track).text;
    let title = rb_titlefmt::resolve_field("title", &track).text;
    let album = rb_titlefmt::resolve_field("album", &track).text;
    let dur_secs = track.effective_duration_ms() / 1000;
    std::thread::spawn(move || {
        let result = crate::lyrics_fetch::fetch_lyrics_lrclib(&artist, &title, &album, dur_secs);
        let _ = tx.send(BgJobMsg::LyricsFetched {
            track_id: tid,
            result,
        });
    });
}

pub(crate) fn spawn_radio_search(query: String, tag: String, tx: Sender<BgJobMsg>) {
    std::thread::spawn(move || {
        let res = crate::radio::search_radio_stations(&query, &tag);
        let _ = tx.send(BgJobMsg::RadioSearchDone(res));
    });
}

pub(crate) fn spawn_file_ops(
    db_path: PathBuf,
    base_dir: PathBuf,
    pattern: TitleFormat,
    tracks: Vec<Track>,
    tx: Sender<BgJobMsg>,
) {
    std::thread::spawn(move || {
        let mut moved = 0;
        let mut errors = 0;
        let mut error_samples = Vec::new();
        match LibraryDb::open(&db_path) {
            Ok(db) => {
                for t in tracks {
                    let dest = preview_target_path(&t, &base_dir, &pattern);
                    match move_track_file(&t.path, &dest) {
                        Ok(()) => match db.update_track_path(t.id, &dest) {
                            Ok(()) => moved += 1,
                            Err(e) => {
                                errors += 1;
                                warn!("DB path update failed for {}: {e}", dest.display());
                                if error_samples.len() < 5 {
                                    error_samples.push(format!("{}: {e}", dest.display()));
                                }
                            }
                        },
                        Err(e) => {
                            errors += 1;
                            warn!(
                                "Move failed {} -> {}: {e}",
                                t.path.display(),
                                dest.display()
                            );
                            if error_samples.len() < 5 {
                                error_samples.push(format!("{}: {e}", t.path.display()));
                            }
                        }
                    }
                }
                let all = match db.load_all_tracks() {
                    Ok(t) => t,
                    Err(e) => {
                        let _ = tx.send(BgJobMsg::Error(format!(
                            "FileOps reload tracks failed: {e}"
                        )));
                        return;
                    }
                };
                let _ = tx.send(BgJobMsg::FileOpsDone {
                    moved,
                    errors,
                    error_samples,
                    tracks: all,
                });
            }
            Err(e) => {
                let _ = tx.send(BgJobMsg::Error(format!("FileOps failed to open DB: {e}")));
            }
        }
    });
}

pub(crate) fn spawn_converter(
    out_dir: PathBuf,
    fmt: ConverterFormat,
    tracks: Vec<Track>,
    tx: Sender<BgJobMsg>,
) {
    let total = tracks.len();
    let jobs: Vec<(Track, PathBuf)> = {
        let mut used_names: HashMap<String, usize> = HashMap::new();
        tracks
            .into_iter()
            .map(|t| {
                let base_stem = if let Some(sub) = t.subsong_index {
                    let raw_title = t
                        .tags
                        .get_first("TITLE")
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or("track");
                    let safe_title: String = raw_title
                        .chars()
                        .map(|c| match c {
                            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
                            c if c.is_control() => '_',
                            c => c,
                        })
                        .collect();
                    format!("{sub:02} - {}", safe_title.trim())
                } else {
                    t.path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("track")
                        .to_string()
                };
                let key = base_stem.to_lowercase();
                let count = used_names.entry(key).or_insert(0);
                *count += 1;
                let unique_stem = if *count == 1 {
                    base_stem
                } else {
                    format!("{base_stem} ({})", *count)
                };
                let dest = out_dir.join(format!("{unique_stem}.{}", fmt.extension()));
                (t, dest)
            })
            .collect()
    };
    std::thread::spawn(move || {
        let done_counter = AtomicUsize::new(0);
        let results: Vec<(String, Result<(), String>)> = jobs
            .par_iter()
            .map(|(t, dest)| {
                let res = convert_track_range(&t.path, t.start_ms, t.end_ms, dest, fmt)
                    .map_err(|e| e.to_string());
                let done = done_counter.fetch_add(1, Ordering::Relaxed) + 1;
                let _ = tx.send(BgJobMsg::ConverterProgress { done, total });
                let display_name = t
                    .tags
                    .get_first("TITLE")
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| t.path.display().to_string());
                (display_name, res)
            })
            .collect();
        let mut converted = 0;
        let mut errors = 0;
        let mut error_samples = Vec::new();
        for (src_name, res) in results {
            match res {
                Ok(()) => converted += 1,
                Err(e) => {
                    errors += 1;
                    warn!("Convert failed for {src_name}: {e}");
                    if error_samples.len() < 5 {
                        error_samples.push(format!("{src_name}: {e}"));
                    }
                }
            }
        }
        let _ = tx.send(BgJobMsg::ConverterDone {
            converted,
            errors,
            error_samples,
        });
    });
}

pub(crate) fn spawn_mb_search(artist: String, album: String, tx: Sender<BgJobMsg>) {
    std::thread::spawn(move || {
        let res = crate::musicbrainz::search_releases(&artist, &album);
        let _ = tx.send(BgJobMsg::MbSearchDone(res));
    });
}

pub(crate) fn spawn_mb_detail(mbid: String, fetch_cover: bool, tx: Sender<BgJobMsg>) {
    std::thread::spawn(move || {
        let res = crate::musicbrainz::fetch_release_details_and_cover(&mbid, fetch_cover);
        let _ = tx.send(BgJobMsg::MbDetailDone(res));
    });
}

pub(crate) fn spawn_mb_apply(
    db_path: PathBuf,
    mut tracks: Vec<Track>,
    release: MbReleaseCandidate,
    cover_bytes: Option<Vec<u8>>,
    tx: Sender<BgJobMsg>,
) {
    std::thread::spawn(move || {
        let mut updated_tracks = Vec::new();
        let mut errors = Vec::new();
        let mut db_opt = LibraryDb::open(&db_path).ok();
        for (idx, t) in tracks.iter_mut().enumerate() {
            if t.subsong_index.is_some() || t.is_stream() {
                continue;
            }
            apply_release_to_track(t, &release, idx);
            if let Err(e) = write_track_tags(&t.path, &t.tags) {
                errors.push(format!("{}: {e}", t.path.display()));
                continue;
            }
            if let Some(ref cov) = cover_bytes
                && let Err(e) = embed_album_art(&t.path, cov)
            {
                errors.push(format!("cover {}: {e}", t.path.display()));
            }
            if let Some(ref mut db) = db_opt
                && let Err(e) = db.upsert_single_track(t)
            {
                errors.push(format!("DB {}: {e}", t.path.display()));
            }
            updated_tracks.push(t.clone());
        }
        let _ = tx.send(BgJobMsg::MbApplyDone {
            updated_tracks,
            errors,
        });
    });
}

impl RustbarApp {
    pub(crate) fn poll_bg_jobs(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.bg_rx.try_recv() {
            match msg {
                BgJobMsg::ScanDone { stats, tracks } => {
                    self.scanning = false;
                    self.tracks = tracks;
                    self.rebuild_track_index();
                    self.artwork_cache.borrow_mut().invalidate_all();
                    self.refresh_autoplaylists();
                    self.rebuild_visible_rows();
                    self.log(format!(
                        "Scan done: {} files, {} updated, {} skipped, {} CUE tracks.",
                        stats.files_seen,
                        stats.tracks_updated,
                        stats.tracks_skipped,
                        stats.cue_tracks_added
                    ));
                }
                BgJobMsg::ReplayGainDone { mut track } => {
                    self.active_bg_jobs = self.active_bg_jobs.saturating_sub(1);
                    match self.db.upsert_single_track(&track) {
                        Ok(tid) => {
                            track.id = tid;
                            if let Some(&idx) = self.track_index.get(&tid) {
                                self.tracks[idx] = track.clone();
                            }
                            self.cell_cache.borrow_mut().remove(&tid);
                            self.log(format!(
                                "ReplayGain scanned: {:+.2} dB (peak {:.4})",
                                track.replay_gain.track_gain_db.unwrap_or(0.0),
                                track.replay_gain.track_peak.unwrap_or(0.0),
                            ));
                        }
                        Err(e) => {
                            error!("Failed to persist ReplayGain in DB: {e}");
                            self.log(format!("DB error saving ReplayGain: {e}"));
                        }
                    }
                }
                BgJobMsg::AlbumReplayGainDone { updates } => {
                    self.active_bg_jobs = self.active_bg_jobs.saturating_sub(1);
                    let count = updates.len();
                    for u in updates {
                        if let Some(&idx) = self.track_index.get(&u.track_id) {
                            let mut t = self.tracks[idx].clone();
                            apply_replay_gain_to_track(
                                &mut t,
                                u.track_gain_db,
                                u.track_peak,
                                u.album_gain_db,
                                u.album_peak,
                            );
                            if let Err(e) = self.db.upsert_single_track(&t) {
                                error!(
                                    "Failed to persist Album ReplayGain for track {}: {e}",
                                    t.id.0
                                );
                                self.log(format!("DB error saving ReplayGain: {e}"));
                            }
                            self.cell_cache.borrow_mut().remove(&t.id);
                            self.tracks[idx] = t;
                        }
                    }
                    self.log(format!("Album ReplayGain updated for {count} track(s)."));
                }
                BgJobMsg::WaveformDone { track_id, peaks } => {
                    self.waveform_pending.remove(&track_id);
                    if let Err(e) = self.db.save_waveform(track_id, &peaks) {
                        warn!(
                            "Failed to cache waveform peaks for track {}: {e}",
                            track_id.0
                        );
                    }
                    self.waveform_cache.insert(track_id, peaks);
                }
                BgJobMsg::WaveformFailed { track_id } => {
                    self.waveform_pending.remove(&track_id);
                }
                BgJobMsg::ThumbArtworkDone {
                    key,
                    image,
                    dominant_rgb,
                } => {
                    self.artwork_cache
                        .borrow_mut()
                        .on_thumb_loaded(ctx, key.clone(), image, dominant_rgb);
                    if let Some(tid) = self.playback.playing_track_id
                        && let Some(t) = self.get_track(tid)
                        && ArtworkKey::for_track(t) == key
                    {
                        self.adaptive_accent_rgb = dominant_rgb;
                    }
                }
                BgJobMsg::FullArtworkDone { track_id, image } => {
                    self.artwork_cache
                        .borrow_mut()
                        .on_full_loaded(ctx, track_id, image);
                }
                BgJobMsg::FileOpsDone {
                    moved,
                    errors,
                    error_samples,
                    tracks,
                } => {
                    self.active_bg_jobs = self.active_bg_jobs.saturating_sub(1);
                    self.tracks = tracks;
                    self.rebuild_track_index();
                    self.rebuild_visible_rows();
                    self.log(format!(
                        "File Operations finished: {moved} moved/renamed, {errors} error(s)."
                    ));
                    for msg in error_samples {
                        self.log(format!("  [FileOps] {msg}"));
                    }
                }
                BgJobMsg::ConverterProgress { done, total } => {
                    self.converter_progress = Some((done, total));
                }
                BgJobMsg::ConverterDone {
                    converted,
                    errors,
                    error_samples,
                } => {
                    self.active_bg_jobs = self.active_bg_jobs.saturating_sub(1);
                    self.converter_progress = None;
                    self.log(format!(
                        "Converter finished: {converted} converted, {errors} error(s)."
                    ));
                    for msg in error_samples {
                        self.log(format!("  [Converter] {msg}"));
                    }
                }
                BgJobMsg::LyricsFetched { track_id, result } => {
                    self.active_bg_jobs = self.active_bg_jobs.saturating_sub(1);
                    if self.lyrics.fetching == Some(track_id) {
                        self.lyrics.fetching = None;
                    }
                    match result {
                        Ok(Some(raw)) => {
                            if let Err(e) = self.db.save_lyrics_cache(track_id, &raw) {
                                warn!("Failed to cache lyrics in DB: {e}");
                            }
                            if let Some(t) = self.get_track(track_id)
                                && !t.is_stream()
                            {
                                let lrc_path = t.path.with_extension("lrc");
                                if !lrc_path.exists()
                                    && let Err(e) = std::fs::write(&lrc_path, &raw)
                                {
                                    warn!("Failed to write {}: {e}", lrc_path.display());
                                }
                            }
                            if self.lyrics.track_id == Some(track_id) {
                                let (lines, synced) = crate::panes::lyrics::parse_lyrics(&raw);
                                self.lyrics.lines = lines;
                                self.lyrics.is_synced = synced;
                                self.lyrics.last_scrolled = None;
                            }
                            self.log("Fetched lyrics from LRCLIB.");
                        }
                        Ok(None) => {
                            self.log("No matching lyrics found on LRCLIB.");
                        }
                        Err(e) => {
                            warn!("LRCLIB lookup failed: {e}");
                            self.log(format!("Lyrics fetch failed: {e}"));
                        }
                    }
                }
                BgJobMsg::DrAnalysisDone { title, summary } => {
                    self.active_bg_jobs = self.active_bg_jobs.saturating_sub(1);
                    self.log(format!(
                        "Dynamic Range analysis finished ({title}): DR{} ({:.2} dB across {} track(s)).",
                        summary.album_dr,
                        summary.album_dr_exact,
                        summary.tracks.len()
                    ));
                    self.dr_report_dlg.title = title;
                    self.dr_report_dlg.summary = Some(summary);
                    self.dr_report_dlg.open = true;
                }
                BgJobMsg::RadioSearchDone(res) => {
                    self.active_bg_jobs = self.active_bg_jobs.saturating_sub(1);
                    self.radio.searching = false;
                    match res {
                        Ok(stations) => {
                            self.radio.error = None;
                            self.log(format!(
                                "Radio Browser returned {} station(s).",
                                stations.len()
                            ));
                            self.radio.stations = stations;
                        }
                        Err(e) => {
                            warn!("Radio Browser search failed: {e}");
                            self.radio.error = Some(e.clone());
                            self.log(format!("Radio Browser search failed: {e}"));
                        }
                    }
                }
                BgJobMsg::CoverEmbedded { track_ids, errors } => {
                    self.active_bg_jobs = self.active_bg_jobs.saturating_sub(1);
                    let count = track_ids.len();
                    for tid in track_ids {
                        if let Some(t) = self.get_track(tid) {
                            self.artwork_cache.borrow_mut().invalidate_track(t);
                        }
                    }
                    self.log(format!(
                        "Embedded cover art into {count} file(s) ({} error(s)).",
                        errors.len()
                    ));
                    for e in errors.into_iter().take(5) {
                        self.log(format!("  [Cover] {e}"));
                    }
                }
                BgJobMsg::MbSearchDone(res) => {
                    self.active_bg_jobs = self.active_bg_jobs.saturating_sub(1);
                    self.musicbrainz_dlg.searching = false;
                    match res {
                        Ok(candidates) => {
                            self.musicbrainz_dlg.error = None;
                            self.musicbrainz_dlg.candidates = candidates;
                        }
                        Err(e) => {
                            self.musicbrainz_dlg.error = Some(e);
                        }
                    }
                }
                BgJobMsg::MbDetailDone(res) => {
                    self.active_bg_jobs = self.active_bg_jobs.saturating_sub(1);
                    self.musicbrainz_dlg.fetching_detail = false;
                    match res {
                        Ok(pair) => {
                            self.musicbrainz_dlg.error = None;
                            self.musicbrainz_dlg.detail = Some(pair);
                        }
                        Err(e) => {
                            self.musicbrainz_dlg.error = Some(e);
                        }
                    }
                }
                BgJobMsg::MbApplyDone {
                    updated_tracks,
                    errors,
                } => {
                    self.active_bg_jobs = self.active_bg_jobs.saturating_sub(1);
                    let count = updated_tracks.len();
                    for t in updated_tracks {
                        self.cell_cache.borrow_mut().remove(&t.id);
                        self.artwork_cache.borrow_mut().invalidate_track(&t);
                        if let Some(&idx) = self.track_index.get(&t.id) {
                            self.tracks[idx] = t;
                        }
                    }
                    self.rebuild_album_tree();
                    self.rebuild_visible_rows();
                    self.tag_draft = None;
                    self.log(format!(
                        "MusicBrainz tagged {count} file(s) ({} error(s)).",
                        errors.len()
                    ));
                    for e in errors.into_iter().take(5) {
                        self.log(format!("  [MusicBrainz] {e}"));
                    }
                }
                BgJobMsg::ImportPathsDone {
                    target_playlist_idx,
                    tracks,
                    added_ids,
                    label,
                } => {
                    self.active_bg_jobs = self.active_bg_jobs.saturating_sub(1);
                    self.tracks = tracks;
                    self.rebuild_track_index();
                    self.apply_imported_track_ids(added_ids, target_playlist_idx, &label);
                }
                BgJobMsg::FileDialogPaths { target, paths } => match target {
                    FileDialogTarget::ImportAudioFiles => {
                        self.import_files(paths);
                    }
                    FileDialogTarget::AddLibraryRoot => {
                        if let Some(dir) = paths.into_iter().next() {
                            self.trigger_rescan(vec![dir]);
                        }
                    }
                    FileDialogTarget::FileOpsTargetDir => {
                        if let Some(dir) = paths.into_iter().next() {
                            self.file_ops_dlg.target_dir = dir.to_string_lossy().into_owned();
                        }
                    }
                    FileDialogTarget::ConverterOutputDir => {
                        if let Some(dir) = paths.into_iter().next() {
                            self.converter_dlg.output_dir = dir.to_string_lossy().into_owned();
                        }
                    }
                },
                BgJobMsg::AutoEqImported(res) => match res {
                    Ok(parsed) => {
                        self.parametric_eq = parsed;
                        self.prefs_state.peq_import_error = None;
                        self.audio
                            .send(rb_audio::AudioCommand::SetParametricEq(self.parametric_eq.clone()));
                    }
                    Err(e) => {
                        self.prefs_state.peq_import_error = Some(e);
                    }
                },
                BgJobMsg::CoverBytesPicked { tracks, img_bytes } => {
                    if !tracks.is_empty() {
                        self.active_bg_jobs += 1;
                        self.log(format!("Embedding cover art into {} file(s)...", tracks.len()));
                        spawn_cover_embed(tracks, img_bytes, self.bg_tx.clone());
                    }
                }
                BgJobMsg::Info(msg) => {
                    self.log(msg);
                }
                BgJobMsg::Warning(msg) => {
                    warn!("{msg}");
                    self.log(format!("Warning: {msg}"));
                }
                BgJobMsg::Error(e) => {
                    if self.scanning {
                        self.scanning = false;
                    } else {
                        self.active_bg_jobs = self.active_bg_jobs.saturating_sub(1);
                        self.converter_progress = None;
                    }
                    error!("Background job error: {e}");
                    self.log(format!("Background job error: {e}"));
                }
            }
        }
    }
}
