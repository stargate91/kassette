use super::BgJobMsg;
use crate::album_cards::build_album_cards;
use crate::cassette_icon::build_cassette_icon_rgba;
use crate::library_tree::{LibraryViewMode, build_library_tree};
use crate::musicbrainz::{MbReleaseCandidate, apply_release_to_track};
use crate::panes::insights::compute_listening_insights;
use crossbeam_channel::Sender;
use rayon::prelude::*;
use rb_audio::{ConverterFormat, convert_track_range, scan_album_replay_gain, scan_replay_gain};
use rb_core::{AudioProperties, ReplayGainInfo, TagMap, Track, TrackId};
use rb_library::LibraryDb;
use rb_library::m3u::load_playlist_file;
use rb_library::ops::{
    apply_replay_gain_to_track, embed_album_art, move_track_file, preview_target_path,
    sanitize_filename, write_track_tags,
};
use rb_titlefmt::TitleFormat;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tracing::{error, warn};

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
        let result = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            crate::lyrics_fetch::fetch_lyrics_lrclib(&artist, &title, &album, dur_secs)
        })) {
            Ok(res) => res,
            Err(_) => Err("Lyrics fetch worker panicked unexpectedly".into()),
        };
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

pub(crate) fn spawn_load_waveform(db_path: PathBuf, track: Track, tx: Sender<BgJobMsg>) {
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

pub(crate) fn spawn_load_local_lyrics(db_path: PathBuf, track: Track, tx: Sender<BgJobMsg>) {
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

pub(crate) fn spawn_build_accent_icons(accent: [u8; 3], tx: Sender<BgJobMsg>) {
    std::thread::spawn(move || {
        let rgba_64 = build_cassette_icon_rgba(accent, 64);
        let rgba_32 = build_cassette_icon_rgba(accent, 32);
        let _ = tx.send(BgJobMsg::AccentIconsReady {
            accent,
            rgba_64,
            rgba_32,
        });
    });
}

pub(crate) fn spawn_rebuild_album_tree(
    gen_id: u64,
    tracks: Arc<Vec<Arc<Track>>>,
    mode: LibraryViewMode,
    roots: Vec<PathBuf>,
    tx: Sender<BgJobMsg>,
) {
    std::thread::spawn(move || {
        let nodes = Arc::new(build_library_tree(&tracks, mode, &roots));
        let _ = tx.send(BgJobMsg::AlbumTreeReady { gen_id, nodes });
    });
}

pub(crate) fn spawn_rebuild_album_cards(
    gen_id: u64,
    tracks: Arc<Vec<Arc<Track>>>,
    tx: Sender<BgJobMsg>,
) {
    std::thread::spawn(move || {
        let cards = Arc::new(build_album_cards(&tracks));
        let _ = tx.send(BgJobMsg::AlbumCardsReady { gen_id, cards });
    });
}

pub(crate) fn spawn_rebuild_insights(
    gen_id: u64,
    tracks: Arc<Vec<Arc<Track>>>,
    tx: Sender<BgJobMsg>,
) {
    std::thread::spawn(move || {
        let insights = Arc::new(compute_listening_insights(&tracks));
        let _ = tx.send(BgJobMsg::InsightsReady { gen_id, insights });
    });
}

pub(crate) fn spawn_import_paths(
    db_path: PathBuf,
    playlist_files: Vec<PathBuf>,
    media_paths: Vec<PathBuf>,
    target_playlist_idx: Option<usize>,
    auto_play_first: bool,
    tx: Sender<BgJobMsg>,
) {
    let label = media_paths
        .first()
        .and_then(|p| p.file_name().or_else(|| p.file_stem()))
        .and_then(|s| s.to_str())
        .unwrap_or("Imported Files")
        .to_string();

    std::thread::spawn(move || {
        let mut db = match LibraryDb::open(&db_path) {
            Ok(db) => db,
            Err(e) => {
                let _ = tx.send(BgJobMsg::Error(format!(
                    "Failed to open library DB for import: {e}"
                )));
                return;
            }
        };

        for p in playlist_files {
            match load_playlist_file(&p) {
                Ok(entries) => {
                    let mut local_paths = Vec::new();
                    let mut stream_entries = Vec::new();
                    for entry in entries {
                        let s = entry.path.to_string_lossy();
                        if s.starts_with("http://") || s.starts_with("https://") {
                            stream_entries.push(entry);
                        } else {
                            local_paths.push(entry.path);
                        }
                    }

                    let mut pl_ids = Vec::new();
                    let mut loaded_tracks = Vec::new();
                    if !local_paths.is_empty() {
                        match db.scan_paths_collecting_ids(&local_paths) {
                            Ok(ids) => match db.load_tracks_by_ids(&ids) {
                                Ok(tracks) => {
                                    pl_ids.extend(ids);
                                    loaded_tracks.extend(tracks);
                                }
                                Err(e) => {
                                    let _ = tx.send(BgJobMsg::Warning(format!(
                                        "Failed to load imported playlist tracks: {e}"
                                    )));
                                }
                            },
                            Err(e) => {
                                let _ = tx.send(BgJobMsg::Warning(format!(
                                    "Failed to scan playlist entries in {}: {e}",
                                    p.display()
                                )));
                            }
                        }
                    }
                    for entry in stream_entries {
                        let path_str = entry.path.to_string_lossy().into_owned();
                        let mut tags = TagMap::new();
                        let title = entry
                            .title
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .unwrap_or(&path_str);
                        tags.set_single("TITLE", title);
                        let mut track = Track {
                            id: TrackId(0),
                            path: entry.path,
                            subsong_index: None,
                            start_ms: None,
                            end_ms: None,
                            file_size: 0,
                            modified_unix_secs: 0,
                            added_unix_secs: 0,
                            last_played_unix_secs: None,
                            audio: AudioProperties {
                                codec: "HTTP Stream".into(),
                                ..Default::default()
                            },
                            replay_gain: ReplayGainInfo::default(),
                            tags,
                            rating: None,
                            play_count: 0,
                            in_library: false,
                        };
                        match db.upsert_single_track(&track) {
                            Ok(tid) => {
                                track.id = tid;
                                pl_ids.push(tid);
                                loaded_tracks.push(track);
                            }
                            Err(e) => {
                                let _ = tx.send(BgJobMsg::Warning(format!(
                                    "DB error importing stream {}: {e}",
                                    path_str
                                )));
                            }
                        }
                    }
                    if !pl_ids.is_empty() {
                        let pl_name = p
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("Imported Playlist")
                            .to_string();
                        let _ = tx.send(BgJobMsg::ImportedPlaylistFile {
                            name: pl_name,
                            tracks: loaded_tracks,
                            track_ids: pl_ids,
                            auto_play_first,
                        });
                    }
                }
                Err(e) => {
                    let _ = tx.send(BgJobMsg::Warning(format!(
                        "Failed to load playlist {}: {e}",
                        p.display()
                    )));
                }
            }
        }

        if media_paths.is_empty() {
            let _ = tx.send(BgJobMsg::ImportPathsDone {
                target_playlist_idx,
                tracks: Vec::new(),
                added_ids: Vec::new(),
                label,
                auto_play_first: false,
            });
            return;
        }

        match db.scan_paths_collecting_ids(&media_paths) {
            Ok(added_ids) => match db.load_tracks_by_ids(&added_ids) {
                Ok(tracks) => {
                    let _ = tx.send(BgJobMsg::ImportPathsDone {
                        target_playlist_idx,
                        tracks,
                        added_ids,
                        label,
                        auto_play_first,
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgJobMsg::Error(format!(
                        "Failed to load imported tracks: {e}"
                    )));
                }
            },
            Err(e) => {
                let _ = tx.send(BgJobMsg::Error(format!("Import failed: {e}")));
            }
        }
    });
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

