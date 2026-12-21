use crate::RustbarApp;
use crate::artwork_cache::ArtworkKey;
use crate::file_dialogs::FileDialogTarget;
use crate::musicbrainz::{MbReleaseCandidate, apply_release_to_track};
use crossbeam_channel::{Sender, unbounded};
use eframe::egui;
use egui::ColorImage;
use rayon::prelude::*;
use rb_audio::{
    ConverterFormat, TrackReplayGainUpdate, convert_track_range, scan_album_replay_gain,
    scan_replay_gain,
};
use rb_core::{Playlist, Track, TrackId};
use rb_library::ops::{
    apply_replay_gain_to_track, embed_album_art, move_track_file, preview_target_path,
    sanitize_filename, write_track_tags,
};
use rb_library::{LibraryDb, ScanStats};
use rb_titlefmt::TitleFormat;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::JoinHandle;
use tracing::{error, warn};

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
    BackdropLoaded {
        generation: u64,
        image: Option<ColorImage>,
        accent_rgb: Option<[u8; 3]>,
        error: Option<String>,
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
    TagUpdatesDone {
        context_label: String,
        saved_tracks: Vec<Track>,
        errors: usize,
        error_samples: Vec<String>,
    },
    LocalLyricsLoaded {
        track_id: TrackId,
        lines: Vec<crate::panes::lyrics::LyricLine>,
        is_synced: bool,
    },
    OutputDevicesLoaded(Vec<String>),
    IncrementalLibraryPathsDone {
        tracks: Vec<Track>,
    },
    Info(String),
    Warning(String),
    Error(String),
}

pub(crate) enum DbWriteMsg {
    SavePlaylist(Playlist),
    IncrementPlayCount(TrackId),
    SetTracksRating(Vec<TrackId>, Option<u8>),
}

pub(crate) fn spawn_playlist_writer(
    db_path: PathBuf,
    bg_tx: Sender<BgJobMsg>,
) -> (Sender<DbWriteMsg>, JoinHandle<()>) {
    let (tx, rx) = unbounded::<DbWriteMsg>();
    let join = std::thread::Builder::new()
        .name("rb-db-writer".into())
        .spawn(move || {
            let mut db = match LibraryDb::open(&db_path) {
                Ok(db) => db,
                Err(e) => {
                    error!("Playlist writer failed to open DB: {e}");
                    let _ = bg_tx.send(BgJobMsg::Warning(format!(
                        "Playlist background writer unavailable: {e}"
                    )));
                    return;
                }
            };
            while let Ok(first) = rx.recv() {
                // Coalesce rapid updates targeting the same playlist ID.
                let mut batch: Vec<DbWriteMsg> = vec![first];
                for next in rx.try_iter() {
                    if let DbWriteMsg::SavePlaylist(ref pl) = next
                        && pl.id.0 > 0
                        && let Some(pos) = batch.iter().position(
                            |m| matches!(m, DbWriteMsg::SavePlaylist(existing) if existing.id == pl.id),
                        )
                    {
                        batch[pos] = next;
                    } else {
                        batch.push(next);
                    }
                }
                for msg in batch {
                    match msg {
                        DbWriteMsg::SavePlaylist(pl) => {
                            if let Err(e) = db.save_playlist(&pl) {
                                error!("Failed to persist playlist '{}': {e}", pl.name);
                                let _ = bg_tx.send(BgJobMsg::Warning(format!(
                                    "Failed to save playlist '{}': {e}",
                                    pl.name
                                )));
                            }
                        }
                        DbWriteMsg::IncrementPlayCount(tid) => {
                            if let Err(e) = db.increment_play_count(tid) {
                                warn!("Failed to increment play_count for track {}: {e}", tid.0);
                            }
                        }
                        DbWriteMsg::SetTracksRating(ids, rating) => {
                            if let Err(e) = db.set_tracks_rating_batch(&ids, rating) {
                                error!("Failed to update rating for {} track(s): {e}", ids.len());
                                let _ = bg_tx.send(BgJobMsg::Warning(format!(
                                    "Failed to save track rating: {e}"
                                )));
                            }
                        }
                    }
                }
            }
        })
        .expect("failed to spawn playlist writer thread");
    (tx, join)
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

pub(crate) fn plan_converter_jobs(
    out_dir: &Path,
    fmt: ConverterFormat,
    tracks: Vec<Track>,
) -> Vec<(Track, PathBuf)> {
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
                let safe_title = sanitize_filename(raw_title);
                let title_part = if safe_title.is_empty() {
                    "track"
                } else {
                    safe_title.as_str()
                };
                format!("{sub:02} - {title_part}")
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
}

pub(crate) fn spawn_converter(
    out_dir: PathBuf,
    fmt: ConverterFormat,
    tracks: Vec<Track>,
    tx: Sender<BgJobMsg>,
) {
    let total = tracks.len();
    let jobs = plan_converter_jobs(&out_dir, fmt, tracks);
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
        let mut db_opt = match LibraryDb::open(&db_path) {
            Ok(db) => Some(db),
            Err(e) => {
                error!("MusicBrainz apply failed to open library DB: {e}");
                errors.push(format!("DB open error: {e}"));
                None
            }
        };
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

pub(crate) fn spawn_load_waveform(
    db_path: PathBuf,
    track: Track,
    tx: Sender<BgJobMsg>,
) {
    let tid = track.id;
    std::thread::spawn(move || {
        match LibraryDb::open(&db_path) {
            Ok(db) => match db.load_waveform(tid) {
                Ok(Some(cached)) => {
                    let _ = tx.send(BgJobMsg::WaveformDone {
                        track_id: tid,
                        peaks: cached,
                    });
                    return;
                }
                Ok(None) => {}
                Err(e) => {
                    warn!("Failed to read cached waveform for track {}: {e}", tid.0);
                }
            },
            Err(e) => {
                warn!("Failed to open library DB for waveform lookup: {e}");
            }
        }
        // Yield briefly and run at lower thread priority so playback startup / seeking gets I/O precedence.
        rb_audio::lower_background_thread_priority();
        std::thread::sleep(std::time::Duration::from_millis(200));
        match rb_audio::compute_waveform_peaks_range(&track.path, track.start_ms, track.end_ms, 400)
        {
            Ok(peaks) => {
                match LibraryDb::open(&db_path) {
                    Ok(db) => {
                        if let Err(e) = db.save_waveform(tid, &peaks) {
                            warn!("Failed to cache waveform peaks for track {}: {e}", tid.0);
                        }
                    }
                    Err(e) => {
                        warn!("Failed to open library DB to save waveform: {e}");
                    }
                }
                let _ = tx.send(BgJobMsg::WaveformDone {
                    track_id: tid,
                    peaks,
                });
            }
            Err(e) => {
                tracing::debug!(
                    "Waveform peak generation skipped for {}: {e}",
                    track.path.display()
                );
                let _ = tx.send(BgJobMsg::WaveformFailed { track_id: tid });
            }
        }
    });
}

pub(crate) fn spawn_load_local_lyrics(
    db_path: PathBuf,
    track: Track,
    tx: Sender<BgJobMsg>,
) {
    let tid = track.id;
    std::thread::spawn(move || {
        let (mut lines, mut is_synced) = crate::panes::lyrics::load_lyrics_for_track(&track);
        if lines.is_empty() {
            match LibraryDb::open(&db_path) {
                Ok(db) => match db.load_lyrics_cache(tid) {
                    Ok(Some(cached)) => {
                        (lines, is_synced) = crate::panes::lyrics::parse_lyrics(&cached);
                    }
                    Ok(None) => {}
                    Err(e) => {
                        warn!("Failed to read cached lyrics for track {}: {e}", tid.0);
                    }
                },
                Err(e) => {
                    warn!("Failed to open library DB for lyrics lookup: {e}");
                }
            }
        }
        let _ = tx.send(BgJobMsg::LocalLyricsLoaded {
            track_id: tid,
            lines,
            is_synced,
        });
    });
}

pub(crate) fn spawn_list_output_devices(tx: Sender<BgJobMsg>) {
    std::thread::spawn(move || {
        let devices = rb_audio::list_output_devices();
        let _ = tx.send(BgJobMsg::OutputDevicesLoaded(devices));
    });
}

pub(crate) fn spawn_incremental_library_scan(
    db_path: PathBuf,
    paths: Vec<PathBuf>,
    tx: Sender<BgJobMsg>,
) {
    std::thread::spawn(move || match LibraryDb::open(&db_path) {
        Ok(mut db) => match db.scan_library_paths_collecting_ids(&paths) {
            Ok(ids) => match db.load_tracks_by_ids(&ids) {
                Ok(tracks) => {
                    let _ = tx.send(BgJobMsg::IncrementalLibraryPathsDone { tracks });
                }
                Err(e) => {
                    let _ = tx.send(BgJobMsg::Error(format!(
                        "Incremental reload failed: {e}"
                    )));
                }
            },
            Err(e) => {
                let _ = tx.send(BgJobMsg::Error(format!(
                    "Incremental scan failed: {e}"
                )));
            }
        },
        Err(e) => {
            let _ = tx.send(BgJobMsg::Error(format!(
                "Failed to open library DB for incremental scan: {e}"
            )));
        }
    });
}

pub(crate) fn spawn_tag_updates(
    db_path: PathBuf,
    updated_tracks: Vec<Track>,
    context_label: String,
    tx: Sender<BgJobMsg>,
) {
    std::thread::spawn(move || {
        let write_results: Vec<Result<Track, String>> = updated_tracks
            .into_par_iter()
            .map(|updated| {
                if updated.subsong_index.is_some() {
                    return Ok(updated);
                }
                match write_track_tags(&updated.path, &updated.tags) {
                    Ok(()) => Ok(updated),
                    Err(e) => Err(format!(
                        "{context_label} tag write failed for {}: {e}",
                        updated.path.display()
                    )),
                }
            })
            .collect();

        let mut ready_for_db = Vec::with_capacity(write_results.len());
        let mut errors = 0_usize;
        let mut error_samples = Vec::new();
        for res in write_results {
            match res {
                Ok(t) => ready_for_db.push(t),
                Err(msg) => {
                    warn!("{msg}");
                    errors += 1;
                    if error_samples.len() < 5 {
                        error_samples.push(msg);
                    }
                }
            }
        }

        let saved_tracks = if ready_for_db.is_empty() {
            Vec::new()
        } else {
            match LibraryDb::open(&db_path) {
                Ok(mut db) => match db.upsert_tracks_batch(&ready_for_db) {
                    Ok(_) => ready_for_db,
                    Err(e) => {
                        errors += ready_for_db.len();
                        error_samples.push(format!(
                            "Tags written to file(s), but DB save failed: {e}"
                        ));
                        Vec::new()
                    }
                },
                Err(e) => {
                    errors += ready_for_db.len();
                    error_samples.push(format!(
                        "Tags written to file(s), but DB open failed: {e}"
                    ));
                    Vec::new()
                }
            }
        };

        let _ = tx.send(BgJobMsg::TagUpdatesDone {
            context_label,
            saved_tracks,
            errors,
            error_samples,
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
                    if stats.tracks_updated > 0 || stats.cue_tracks_added > 0 {
                        self.artwork_cache.borrow_mut().invalidate_all();
                    }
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
                BgJobMsg::ReplayGainDone { track } => self.handle_replay_gain_done(track),
                BgJobMsg::AlbumReplayGainDone { updates } => {
                    self.handle_album_replay_gain_done(updates);
                }
                BgJobMsg::WaveformDone { track_id, peaks } => {
                    self.waveform_pending.remove(&track_id);
                    if self.waveform_cache.len() >= 128 && !self.waveform_cache.contains_key(&track_id)
                    {
                        let playing = self.playback.playing_track_id;
                        if let Some(evict_id) = self
                            .waveform_cache
                            .keys()
                            .copied()
                            .find(|&id| Some(id) != playing)
                        {
                            self.waveform_cache.remove(&evict_id);
                        }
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
                    self.handle_lyrics_fetched(track_id, result);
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
                BgJobMsg::RadioSearchDone(res) => self.handle_radio_search_done(res),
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
                        Err(e) => self.musicbrainz_dlg.error = Some(e),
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
                        Err(e) => self.musicbrainz_dlg.error = Some(e),
                    }
                }
                BgJobMsg::MbApplyDone {
                    updated_tracks,
                    errors,
                } => self.handle_mb_apply_done(updated_tracks, errors),
                BgJobMsg::ImportPathsDone {
                    target_playlist_idx,
                    tracks,
                    added_ids,
                    label,
                } => {
                    self.active_bg_jobs = self.active_bg_jobs.saturating_sub(1);
                    for t in tracks {
                        let tid = t.id;
                        if let Some(&idx) = self.track_index.get(&tid) {
                            self.tracks[idx] = t;
                        } else {
                            let idx = self.tracks.len();
                            self.tracks.push(t);
                            self.track_index.insert(tid, idx);
                        }
                        self.invalidate_cell_cache_for(tid);
                    }
                    self.apply_imported_track_ids(added_ids, target_playlist_idx, &label);
                }
                BgJobMsg::FileDialogPaths { target, paths } => {
                    self.handle_file_dialog_paths(ctx, target, paths);
                }
                BgJobMsg::BackdropLoaded {
                    generation,
                    image,
                    accent_rgb,
                    error,
                } => {
                    self.backdrop.on_loaded(ctx, generation, image, accent_rgb);
                    let eff = self.resolved_effective_accent();
                    self.last_effective_accent = eff;
                    self.active_tokens = crate::theme::apply_theme(ctx, &self.theme, Some(eff));
                    if let Some(msg) = error {
                        warn!("{msg}");
                        self.log(msg);
                    }
                }
                BgJobMsg::AutoEqImported(res) => match res {
                    Ok(parsed) => {
                        self.audio_cfg.set_parametric_eq(parsed, &self.audio);
                        self.prefs_state.peq_import_error = None;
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
                BgJobMsg::TagUpdatesDone {
                    context_label,
                    saved_tracks,
                    errors,
                    error_samples,
                } => {
                    self.active_bg_jobs = self.active_bg_jobs.saturating_sub(1);
                    let saved = saved_tracks.len();
                    for updated in saved_tracks {
                        if let Some(&idx) = self.track_index.get(&updated.id) {
                            self.invalidate_cell_cache_for(updated.id);
                            self.artwork_cache.borrow_mut().invalidate_track(&updated);
                            self.tracks[idx] = updated;
                        }
                    }
                    if saved > 0 {
                        self.rebuild_album_tree();
                        self.rebuild_facets();
                        self.refresh_autoplaylists();
                        self.rebuild_visible_rows();
                    }
                    self.lyrics.track_id = None;
                    self.tag_draft = None;
                    self.log(format!(
                        "{context_label} updated {saved} file(s){}.",
                        if errors > 0 {
                            format!(" ({errors} error(s))")
                        } else {
                            String::new()
                        }
                    ));
                    for msg in error_samples {
                        self.log(format!("  [{context_label}] {msg}"));
                    }
                }
                BgJobMsg::LocalLyricsLoaded {
                    track_id,
                    lines,
                    is_synced,
                } => {
                    if self.lyrics.loading == Some(track_id) {
                        self.lyrics.loading = None;
                    }
                    if self.lyrics.track_id == Some(track_id) {
                        self.lyrics.lines = lines;
                        self.lyrics.is_synced = is_synced;
                        self.lyrics.last_scrolled = None;
                    }
                }
                BgJobMsg::OutputDevicesLoaded(devices) => {
                    self.prefs_state.available_devices = devices;
                    self.prefs_state.devices_loaded = true;
                    self.prefs_state.devices_loading = false;
                }
                BgJobMsg::IncrementalLibraryPathsDone { tracks } => {
                    self.scanning = false;
                    if tracks.is_empty() {
                        return;
                    }
                    let count = tracks.len();
                    let mut added_new = false;
                    for t in tracks {
                        let tid = t.id;
                        self.invalidate_cell_cache_for(tid);
                        self.artwork_cache.borrow_mut().invalidate_track(&t);
                        if let Some(&idx) = self.track_index.get(&tid) {
                            self.tracks[idx] = t;
                        } else {
                            let idx = self.tracks.len();
                            self.tracks.push(t);
                            self.track_index.insert(tid, idx);
                            added_new = true;
                        }
                    }
                    if added_new {
                        let lib_ids: Vec<TrackId> = self
                            .tracks
                            .iter()
                            .filter(|t| t.in_library)
                            .map(|t| t.id)
                            .collect();
                        self.cached_library_count = lib_ids.len();
                        self.cached_all_library_ids = std::sync::Arc::new(lib_ids);
                    }
                    self.rebuild_album_tree();
                    self.invalidate_facets();
                    self.refresh_autoplaylists();
                    self.rebuild_visible_rows();
                    self.log(format!("Incremental scan updated {count} track(s)."));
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

    fn handle_replay_gain_done(&mut self, mut track: Track) {
        self.active_bg_jobs = self.active_bg_jobs.saturating_sub(1);
        match self.db.upsert_single_track(&track) {
            Ok(tid) => {
                track.id = tid;
                if let Some(&idx) = self.track_index.get(&tid) {
                    self.tracks[idx] = track.clone();
                }
                self.invalidate_cell_cache_for(tid);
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

    fn handle_album_replay_gain_done(&mut self, updates: Vec<TrackReplayGainUpdate>) {
        self.active_bg_jobs = self.active_bg_jobs.saturating_sub(1);
        let count = updates.len();
        let mut updated_batch = Vec::with_capacity(count);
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
                updated_batch.push(t);
            }
        }
        if let Err(e) = self.db.upsert_tracks_batch(&updated_batch) {
            error!("Failed to persist Album ReplayGain batch: {e}");
            self.log(format!("DB error saving ReplayGain: {e}"));
        }
        for t in updated_batch {
            if let Some(&idx) = self.track_index.get(&t.id) {
                self.invalidate_cell_cache_for(t.id);
                self.tracks[idx] = t;
            }
        }
        self.log(format!("Album ReplayGain updated for {count} track(s)."));
    }

    fn handle_lyrics_fetched(&mut self, track_id: TrackId, result: Result<Option<String>, String>) {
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

    fn handle_radio_search_done(&mut self, res: Result<Vec<crate::radio::RadioStation>, String>) {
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

    fn handle_mb_apply_done(&mut self, updated_tracks: Vec<Track>, errors: Vec<String>) {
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

    fn handle_file_dialog_paths(
        &mut self,
        ctx: &egui::Context,
        target: FileDialogTarget,
        paths: Vec<PathBuf>,
    ) {
        match target {
            FileDialogTarget::ImportAudioFiles => self.import_files(paths),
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
            FileDialogTarget::PickBackgroundImage => {
                if let Some(path) = paths.into_iter().next() {
                    self.theme.background_image_path = Some(path);
                    self.theme.background_mode = crate::theme::WorkspaceBackdropMode::CustomImage;
                    self.backdrop.invalidate();
                    let eff = self.resolved_effective_accent();
                    self.last_effective_accent = eff;
                    self.active_tokens = crate::theme::apply_theme(ctx, &self.theme, Some(eff));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap};

    fn make_track(id: i64, path: &str, subsong: Option<u32>, title: &str) -> Track {
        let mut tags = TagMap::new();
        if !title.is_empty() {
            tags.set_single("TITLE", title);
        }
        Track {
            id: TrackId(id),
            path: PathBuf::from(path),
            subsong_index: subsong,
            start_ms: None,
            end_ms: None,
            file_size: 0,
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
    }

    #[test]
    fn plan_converter_jobs_deduplicates_stems_and_sanitizes_subsongs() {
        let tracks = vec![
            make_track(1, "/a/song.flac", None, "A"),
            make_track(2, "/b/song.wav", None, "B"),
            make_track(3, "/cue/album.flac", Some(2), "Track: Two?"),
        ];
        let planned = plan_converter_jobs(Path::new("/out"), ConverterFormat::Mp3Lame, tracks);
        assert_eq!(planned[0].1, PathBuf::from("/out/song.mp3"));
        assert_eq!(planned[1].1, PathBuf::from("/out/song (2).mp3"));
        assert_eq!(planned[2].1, PathBuf::from("/out/02 - Track_ Two_.mp3"));
    }
}
