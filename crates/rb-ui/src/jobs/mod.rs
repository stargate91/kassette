mod db_writer;
mod workers;

pub(crate) use db_writer::{DbWriteMsg, spawn_playlist_writer};
pub(crate) use workers::{
    spawn_album_rg_scan, spawn_build_accent_icons, spawn_converter, spawn_cover_embed,
    spawn_dr_analysis, spawn_file_ops, spawn_import_paths, spawn_incremental_library_scan,
    spawn_list_output_devices, spawn_load_local_lyrics, spawn_load_waveform, spawn_lyrics_fetch,
    spawn_mb_apply, spawn_mb_detail, spawn_mb_search, spawn_radio_search, spawn_rebuild_album_cards,
    spawn_rebuild_album_tree, spawn_rebuild_insights, spawn_tag_updates, spawn_track_rg_scan,
};

use crate::RustbarApp;
use crate::album_cards::AlbumCard;
use crate::artwork_cache::ArtworkKey;
use crate::file_dialogs::FileDialogTarget;
use crate::library_tree::LibraryTreeNode;
use crate::musicbrainz::MbReleaseCandidate;
use crate::panes::insights::ListeningInsights;
use eframe::egui;
use egui::ColorImage;
use rb_audio::TrackReplayGainUpdate;
use rb_core::{Track, TrackId};
use rb_library::ScanStats;
use rb_library::ops::apply_replay_gain_to_track;
use std::path::PathBuf;
use std::sync::Arc;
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
        key: Arc<ArtworkKey>,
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
        auto_play_first: bool,
    },
    ImportedPlaylistFile {
        name: String,
        tracks: Vec<Track>,
        track_ids: Vec<TrackId>,
        auto_play_first: bool,
    },
    AccentIconsReady {
        accent: [u8; 3],
        rgba_64: Vec<u8>,
        rgba_32: Vec<u8>,
    },
    AlbumTreeReady {
        gen_id: u64,
        nodes: Arc<Vec<LibraryTreeNode>>,
    },
    AlbumCardsReady {
        gen_id: u64,
        cards: Arc<Vec<AlbumCard>>,
    },
    InsightsReady {
        gen_id: u64,
        insights: Arc<ListeningInsights>,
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

impl RustbarApp {
    pub(crate) fn poll_bg_jobs(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.bg_rx.try_recv() {
            match msg {
                BgJobMsg::ScanDone { stats, tracks } => {
                    self.scanning = false;
                    self.tracks = tracks.into_iter().map(Arc::new).collect();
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
                    if self.waveform_cache.len() >= 128
                        && !self.waveform_cache.contains_key(&track_id)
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
                    self.artwork_cache.borrow_mut().on_thumb_loaded(
                        ctx,
                        Arc::clone(&key),
                        image,
                        dominant_rgb,
                    );
                    if let Some(tid) = self.playback.playing_track_id
                        && let Some(t) = self.get_track(tid)
                        && *key == ArtworkKey::for_track(t)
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
                    self.tracks = tracks.into_iter().map(Arc::new).collect();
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
                    auto_play_first,
                } => {
                    self.active_bg_jobs = self.active_bg_jobs.saturating_sub(1);
                    self.merge_loaded_tracks(tracks);
                    self.apply_imported_track_ids(added_ids, target_playlist_idx, &label);
                    if auto_play_first && !self.visible_track_ids.is_empty() {
                        self.play_visible_row(0);
                    }
                }
                BgJobMsg::ImportedPlaylistFile {
                    name,
                    tracks,
                    track_ids,
                    auto_play_first,
                } => {
                    self.merge_loaded_tracks(tracks);
                    self.create_playlist_with_tracks(name.clone(), track_ids);
                    self.log(format!("Imported playlist '{name}'."));
                    if auto_play_first && !self.visible_track_ids.is_empty() {
                        self.play_visible_row(0);
                    }
                }
                BgJobMsg::AccentIconsReady {
                    accent,
                    rgba_64,
                    rgba_32,
                } => {
                    if self.pending_icon_accent == Some(accent) {
                        self.pending_icon_accent = None;
                    }
                    if accent == self.resolved_effective_accent() {
                        self.window_icon_accent = Some(accent);
                        self.tray.set_accent_rgba(accent, rgba_32);
                        ctx.send_viewport_cmd(egui::ViewportCommand::Icon(Some(Arc::new(
                            egui::IconData {
                                rgba: rgba_64,
                                width: 64,
                                height: 64,
                            },
                        ))));
                    }
                }
                BgJobMsg::AlbumTreeReady { gen_id, nodes } => {
                    if gen_id == self.album_tree_gen {
                        self.cached_album_tree = nodes;
                        self.album_tree_dirty = false;
                        self.album_tree_building = false;
                    }
                }
                BgJobMsg::AlbumCardsReady { gen_id, cards } => {
                    if gen_id == self.album_cards_gen {
                        self.cached_album_cards = cards;
                        self.album_cards_dirty = false;
                        self.album_cards_building = false;
                    }
                }
                BgJobMsg::InsightsReady { gen_id, insights } => {
                    if gen_id == self.insights_gen {
                        self.cached_insights = insights;
                        self.insights_dirty = false;
                        self.insights_building = false;
                    }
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
                            self.tracks[idx] = Arc::new(updated);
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
                        if t.subsong_index.is_none() {
                            self.path_index.insert(t.path.clone(), tid);
                        }
                        if let Some(&idx) = self.track_index.get(&tid) {
                            self.tracks[idx] = Arc::new(t);
                        } else {
                            let idx = self.tracks.len();
                            self.tracks.push(Arc::new(t));
                            self.track_index.insert(tid, idx);
                            added_new = true;
                        }
                    }
                    self.cached_lib_snapshot = None;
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
                    self.tracks[idx] = Arc::new(track.clone());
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
                let mut t = (*self.tracks[idx]).clone();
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
                self.tracks[idx] = Arc::new(t);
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
                    self.lyrics.fetch_status = None;
                }
                self.log("Fetched lyrics from LRCLIB.");
            }
            Ok(None) => {
                self.lyrics.fetch_status =
                    Some((track_id, "No matching lyrics found on LRCLIB.".into()));
                self.log("No matching lyrics found on LRCLIB.");
            }
            Err(e) => {
                warn!("LRCLIB lookup failed: {e}");
                self.lyrics.fetch_status = Some((track_id, format!("Fetch failed: {e}")));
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
                self.tracks[idx] = Arc::new(t);
            }
        }
        self.cached_lib_snapshot = None;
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

