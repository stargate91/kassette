use crate::RustbarApp;
use crate::artwork_cache::ArtworkKey;
use crate::musicbrainz::MbReleaseCandidate;
use crossbeam_channel::Sender;
use eframe::egui;
use egui::ColorImage;
use rayon::prelude::*;
use rb_audio::{
    TrackReplayGainUpdate, compute_waveform_peaks_range, scan_album_replay_gain, scan_replay_gain,
};
use rb_core::{AudioProperties, Playlist, PlaylistId, ReplayGainInfo, TagMap, Track, TrackId};
use rb_library::m3u::{is_playlist_file, load_playlist_file};
use rb_library::ops::{
    ConverterFormat, convert_track_range, embed_album_art, move_track_file, preview_target_path,
    write_track_tags,
};
use rb_library::{LibraryDb, LibraryWatcher, ScanStats, read_track_metadata};
use rb_titlefmt::TitleFormat;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use tracing::{debug, error, warn};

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
                    let mut tags = orig.tags.clone();
                    tags.set_single(
                        "REPLAYGAIN_TRACK_GAIN",
                        format!("{:+.2} dB", u.track_gain_db),
                    );
                    tags.set_single(
                        "REPLAYGAIN_TRACK_PEAK",
                        format!("{:.6}", u.track_peak),
                    );
                    if let Some(ag) = u.album_gain_db {
                        tags.set_single("REPLAYGAIN_ALBUM_GAIN", format!("{ag:+.2} dB"));
                    }
                    if let Some(ap) = u.album_peak {
                        tags.set_single("REPLAYGAIN_ALBUM_PEAK", format!("{ap:.6}"));
                    }
                    if let Err(e) = write_track_tags(&orig.path, &tags) {
                        warn!(
                            "Failed to write ReplayGain tags to {}: {e}",
                            orig.path.display()
                        );
                        let _ = tx.send(BgJobMsg::Warning(format!(
                            "ReplayGain tag write failed for {}: {e}",
                            orig.path.display()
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
            track.replay_gain.track_gain_db = Some(gain_db);
            track.replay_gain.track_peak = Some(peak);
            track
                .tags
                .set_single("REPLAYGAIN_TRACK_GAIN", format!("{gain_db:+.2} dB"));
            track
                .tags
                .set_single("REPLAYGAIN_TRACK_PEAK", format!("{peak:.6}"));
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
            if !release.artist.trim().is_empty() {
                t.tags.set_single("ARTIST", release.artist.trim());
                t.tags.set_single("ALBUM ARTIST", release.artist.trim());
            }
            if !release.title.trim().is_empty() {
                t.tags.set_single("ALBUM", release.title.trim());
            }
            if !release.date.trim().is_empty() {
                t.tags.set_single("DATE", release.date.trim());
            }
            if !release.label.trim().is_empty() {
                t.tags.set_single("PUBLISHER", release.label.trim());
            }
            if let Some(mb_trk) = release.tracks.get(idx) {
                if !mb_trk.title.trim().is_empty() {
                    t.tags.set_single("TITLE", mb_trk.title.trim());
                }
                if !mb_trk.number.trim().is_empty() {
                    t.tags.set_single("TRACKNUMBER", mb_trk.number.trim());
                }
                t.tags.set_single("DISCNUMBER", mb_trk.disc.to_string());
            }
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
    pub(crate) fn trigger_rescan(&mut self, extra_roots: Vec<PathBuf>) {
        if self.scanning {
            return;
        }
        for r in &extra_roots {
            if let Err(e) = self.db.add_root(r) {
                warn!("Failed to persist library root {}: {e}", r.display());
                self.log(format!("DB error adding root {}: {e}", r.display()));
            }
        }
        self.library_roots = match self.db.roots() {
            Ok(r) => r,
            Err(e) => {
                warn!("Failed to load library roots: {e}");
                self.log(format!("DB error reading roots: {e}"));
                extra_roots
            }
        };
        let roots = self.library_roots.clone();
        if roots.is_empty() {
            self.log("No library folders configured.");
            return;
        }
        self.watcher = match LibraryWatcher::watch(&roots) {
            Ok(w) => Some(w),
            Err(e) => {
                warn!("Failed to start library watcher: {e}");
                self.log(format!("Filesystem watcher unavailable: {e}"));
                None
            }
        };
        self.scanning = true;
        self.log(format!("Scanning {} root folder(s)...", roots.len()));
        let db_path = self.db_path.clone();
        let tx = self.bg_tx.clone();
        std::thread::spawn(move || match LibraryDb::open(&db_path) {
            Ok(mut db) => match db.scan_directories(&roots) {
                Ok(stats) => match db.load_all_tracks() {
                    Ok(tracks) => {
                        let _ = tx.send(BgJobMsg::ScanDone { stats, tracks });
                    }
                    Err(e) => {
                        let _ = tx.send(BgJobMsg::Error(format!(
                            "Failed to reload tracks after scan: {e}"
                        )));
                    }
                },
                Err(e) => {
                    let _ = tx.send(BgJobMsg::Error(e.to_string()));
                }
            },
            Err(e) => {
                let _ = tx.send(BgJobMsg::Error(e.to_string()));
            }
        });
    }

    pub(crate) fn upsert_imported_track(
        &mut self,
        path: &Path,
        stream_title: Option<&str>,
    ) -> Option<TrackId> {
        if let Some(existing) = self.tracks.iter().find(|t| t.path == path) {
            return Some(existing.id);
        }
        let path_str = path.to_string_lossy();
        let track_res = if path_str.starts_with("http://") || path_str.starts_with("https://") {
            let mut tags = TagMap::new();
            let title = stream_title.filter(|s| !s.is_empty()).unwrap_or(&path_str);
            tags.set_single("TITLE", title);
            Ok(Track {
                id: TrackId(0),
                path: path.to_path_buf(),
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
            })
        } else {
            read_track_metadata(path)
        };
        match track_res {
            Ok(mut track) => match self.db.upsert_single_track(&track) {
                Ok(tid) => {
                    track.id = tid;
                    if let Some(&idx) = self.track_index.get(&tid) {
                        self.tracks[idx] = track;
                    } else {
                        let idx = self.tracks.len();
                        self.tracks.push(track);
                        self.track_index.insert(tid, idx);
                    }
                    self.cell_cache.borrow_mut().remove(&tid);
                    Some(tid)
                }
                Err(e) => {
                    self.log(format!("DB error: {e}"));
                    None
                }
            },
            Err(e) => {
                self.log(format!("Metadata error ({}): {e}", path.display()));
                None
            }
        }
    }

    pub(crate) fn import_files(&mut self, paths: Vec<PathBuf>) {
        let target = if self
            .playlists
            .get(self.active_playlist_idx)
            .is_some_and(|pl| pl.auto_query.is_none())
        {
            Some(self.active_playlist_idx)
        } else {
            None
        };
        self.import_files_to_playlist(paths, target);
    }

    pub(crate) fn import_files_to_playlist(
        &mut self,
        paths: Vec<PathBuf>,
        target_playlist_idx: Option<usize>,
    ) {
        let has_dir_or_cue = paths.iter().any(|p| {
            p.is_dir()
                || p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("cue"))
        });

        if has_dir_or_cue {
            let db_path = self.db_path.clone();
            let tx = self.bg_tx.clone();
            let label = paths
                .first()
                .and_then(|p| p.file_name().or_else(|| p.file_stem()))
                .and_then(|s| s.to_str())
                .unwrap_or("Imported Folder")
                .to_string();
            let scan_paths: Vec<PathBuf> = paths
                .into_iter()
                .filter(|p| !is_playlist_file(p))
                .collect();
            if scan_paths.is_empty() {
                return;
            }
            self.active_bg_jobs += 1;
            self.log(format!("Importing {} path(s) ('{label}')...", scan_paths.len()));
            std::thread::spawn(move || match LibraryDb::open(&db_path) {
                Ok(mut db) => match db.scan_paths_collecting_ids(&scan_paths) {
                    Ok(added_ids) => match db.load_all_tracks() {
                        Ok(tracks) => {
                            let _ = tx.send(BgJobMsg::ImportPathsDone {
                                target_playlist_idx,
                                tracks,
                                added_ids,
                                label,
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(BgJobMsg::Error(format!(
                                "Failed to reload library after import: {e}"
                            )));
                        }
                    },
                    Err(e) => {
                        let _ = tx.send(BgJobMsg::Error(format!("Folder import failed: {e}")));
                    }
                },
                Err(e) => {
                    let _ = tx.send(BgJobMsg::Error(format!(
                        "Failed to open library DB for import: {e}"
                    )));
                }
            });
            return;
        }

        let mut added_ids = Vec::new();
        for p in paths {
            if is_playlist_file(&p) {
                match load_playlist_file(&p) {
                    Ok(entries) => {
                        let mut pl_ids = Vec::new();
                        for entry in entries {
                            if let Some(tid) =
                                self.upsert_imported_track(&entry.path, entry.title.as_deref())
                            {
                                pl_ids.push(tid);
                            }
                        }
                        if !pl_ids.is_empty() {
                            let pl_name = p
                                .file_stem()
                                .and_then(|s| s.to_str())
                                .unwrap_or("Imported Playlist")
                                .to_string();
                            let mut pl = Playlist {
                                id: PlaylistId(0),
                                name: pl_name.clone(),
                                tracks: pl_ids.clone(),
                                active_index: None,
                                auto_query: None,
                            };
                            if let Ok(pid) = self.db.save_playlist(&pl) {
                                pl.id = pid;
                            }
                            self.playlists.push(pl);
                            self.active_playlist_idx = self.playlists.len() - 1;
                            let _ = pl_ids;
                            self.rebuild_album_tree();
                            self.refresh_autoplaylists();
                            self.rebuild_visible_rows();
                            self.log(format!("Imported playlist '{pl_name}'."));
                        }
                    }
                    Err(e) => self.log(format!("Failed to load playlist {}: {e}", p.display())),
                }
                continue;
            }
            if let Some(tid) = self.upsert_imported_track(&p, None) {
                added_ids.push(tid);
            }
        }
        if !added_ids.is_empty() {
            self.apply_imported_track_ids(added_ids, target_playlist_idx, "Imported Files");
        }
    }

    pub(crate) fn apply_imported_track_ids(
        &mut self,
        added_ids: Vec<TrackId>,
        target_playlist_idx: Option<usize>,
        fallback_name: &str,
    ) {
        if added_ids.is_empty() {
            return;
        }
        self.rebuild_album_tree();

        match target_playlist_idx {
            Some(idx)
                if self
                    .playlists
                    .get(idx)
                    .is_some_and(|pl| pl.auto_query.is_none()) =>
            {
                if idx == self.active_playlist_idx {
                    self.push_undo_snapshot();
                }
                let pl_name = self.playlists[idx].name.clone();
                let added_count = added_ids.len();
                self.playlists[idx].tracks.extend(&added_ids);
                self.save_playlist_persist(idx);
                self.log(format!(
                    "Added {added_count} track(s) to playlist '{pl_name}'."
                ));
            }
            None => {
                let mut pl = Playlist {
                    id: PlaylistId(0),
                    name: fallback_name.to_string(),
                    tracks: added_ids.clone(),
                    active_index: None,
                    auto_query: None,
                };
                if let Ok(pid) = self.db.save_playlist(&pl) {
                    pl.id = pid;
                }
                self.playlists.push(pl);
                self.active_playlist_idx = self.playlists.len() - 1;
                self.log(format!(
                    "Created playlist '{fallback_name}' with {} track(s).",
                    added_ids.len()
                ));
            }
            Some(_) => {}
        }
        self.refresh_autoplaylists();
        self.rebuild_visible_rows();
    }

    pub(crate) fn ensure_waveform(&mut self, tid: TrackId) {
        if self.waveform_cache.contains_key(&tid) || self.waveform_pending.contains(&tid) {
            return;
        }
        if let Err(e) = self.db.load_waveform(tid).map(|opt| {
            if let Some(cached) = opt {
                self.waveform_cache.insert(tid, cached);
                true
            } else {
                false
            }
        }) {
            warn!("Failed to read cached waveform for track {}: {e}", tid.0);
        } else if self.waveform_cache.contains_key(&tid) {
            return;
        }
        let Some(track) = self.get_track(tid).cloned() else {
            return;
        };
        self.waveform_pending.insert(tid);
        let tx = self.bg_tx.clone();
        std::thread::spawn(move || {
            match compute_waveform_peaks_range(&track.path, track.start_ms, track.end_ms, 400) {
                Ok(peaks) => {
                    let _ = tx.send(BgJobMsg::WaveformDone {
                        track_id: tid,
                        peaks,
                    });
                }
                Err(e) => {
                    debug!(
                        "Waveform peak generation skipped for {}: {e}",
                        track.path.display()
                    );
                    let _ = tx.send(BgJobMsg::WaveformFailed { track_id: tid });
                }
            }
        });
    }

    pub(crate) fn ensure_dock_artwork(&mut self, tid: TrackId) {
        if let Some(t) = self.get_track(tid) {
            let key = ArtworkKey::for_track(t);
            let dom = self
                .artwork_cache
                .borrow_mut()
                .get_or_request_thumb(&key, &t.path)
                .and_then(|(_, d)| d);
            self.adaptive_accent_rgb = dom;
        }
    }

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
                            t.replay_gain.track_gain_db = Some(u.track_gain_db);
                            t.replay_gain.track_peak = Some(u.track_peak);
                            t.replay_gain.album_gain_db = u.album_gain_db;
                            t.replay_gain.album_peak = u.album_peak;
                            t.tags.set_single(
                                "REPLAYGAIN_TRACK_GAIN",
                                format!("{:+.2} dB", u.track_gain_db),
                            );
                            t.tags.set_single(
                                "REPLAYGAIN_TRACK_PEAK",
                                format!("{:.6}", u.track_peak),
                            );
                            if let Some(ag) = u.album_gain_db {
                                t.tags
                                    .set_single("REPLAYGAIN_ALBUM_GAIN", format!("{ag:+.2} dB"));
                            }
                            if let Some(ap) = u.album_peak {
                                t.tags
                                    .set_single("REPLAYGAIN_ALBUM_PEAK", format!("{ap:.6}"));
                            }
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
                    if self.lyrics_fetching == Some(track_id) {
                        self.lyrics_fetching = None;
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
                            if self.lyrics_track_id == Some(track_id) {
                                let (lines, synced) = crate::panes::lyrics::parse_lyrics(&raw);
                                self.lyrics_lines = lines;
                                self.lyrics_is_synced = synced;
                                self.lyrics_last_scrolled = None;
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
                    self.radio_searching = false;
                    match res {
                        Ok(stations) => {
                            self.radio_error = None;
                            self.log(format!(
                                "Radio Browser returned {} station(s).",
                                stations.len()
                            ));
                            self.radio_stations = stations;
                        }
                        Err(e) => {
                            warn!("Radio Browser search failed: {e}");
                            self.radio_error = Some(e.clone());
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
