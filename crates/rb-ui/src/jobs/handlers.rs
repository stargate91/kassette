use super::{BgJobMsg, spawn_cover_embed};
use crate::KassetteApp;
use crate::artwork_cache::ArtworkKey;
use crate::file_dialogs::FileDialogTarget;
use eframe::egui;
use rb_core::{Track, TrackId};
use std::path::PathBuf;
use std::sync::Arc;
use tracing::{error, warn};

impl KassetteApp {
    pub(crate) fn poll_bg_jobs(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.bg_rx.try_recv() {
            match msg {
                BgJobMsg::ScanDone { stats, tracks } => {
                    self.scanning = false;
                    self.catalog.replace_all(tracks);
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
                BgJobMsg::AlbumReplayGainDone { tracks } => {
                    self.handle_album_replay_gain_done(tracks);
                }
                BgJobMsg::WaveformDone { track_id, peaks } => {
                    self.caches.waveform_pending.remove(&track_id);
                    if self.caches.waveform.len() >= 128
                        && !self.caches.waveform.contains_key(&track_id)
                    {
                        let playing = self.playback.playing_track_id;
                        if let Some(evict_id) = self
                            .caches
                            .waveform
                            .keys()
                            .copied()
                            .find(|&id| Some(id) != playing)
                        {
                            self.caches.waveform.remove(&evict_id);
                        }
                    }
                    self.caches.waveform.insert(track_id, peaks);
                }
                BgJobMsg::WaveformFailed { track_id } => {
                    self.caches.waveform_pending.remove(&track_id);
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
                    if !tracks.is_empty() {
                        for t in tracks {
                            self.artwork_cache.borrow_mut().invalidate_track(&t);
                            self.catalog.upsert_track(t, true);
                        }
                        self.catalog.rebuild_track_index();
                        self.rebuild_visible_rows();
                    }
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
                    self.modals.dr_report.title = title;
                    self.modals.dr_report.summary = Some(summary);
                    self.modals.dr_report.open = true;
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
                    self.modals.musicbrainz.searching = false;
                    match res {
                        Ok(candidates) => {
                            self.modals.musicbrainz.error = None;
                            self.modals.musicbrainz.candidates = candidates;
                        }
                        Err(e) => self.modals.musicbrainz.error = Some(e),
                    }
                }
                BgJobMsg::MbDetailDone(res) => {
                    self.active_bg_jobs = self.active_bg_jobs.saturating_sub(1);
                    self.modals.musicbrainz.fetching_detail = false;
                    match res {
                        Ok(pair) => {
                            self.modals.musicbrainz.error = None;
                            self.modals.musicbrainz.detail = Some(pair);
                        }
                        Err(e) => self.modals.musicbrainz.error = Some(e),
                    }
                }
                BgJobMsg::MbApplyDone {
                    updated_tracks,
                    linked_count,
                    link_only,
                    errors,
                } => self.handle_mb_apply_done(updated_tracks, linked_count, link_only, errors),
                BgJobMsg::AcoustIdDone {
                    fingerprinted,
                    linked,
                    skipped,
                    errors,
                } => {
                    self.active_bg_jobs = self.active_bg_jobs.saturating_sub(1);
                    if linked > 0 {
                        self.catalog.invalidate_insights();
                    }
                    self.log(format!(
                        "AcoustID identification done: {fingerprinted} fingerprinted, {linked} linked in DB, {skipped} skipped ({} error(s)).",
                        errors.len()
                    ));
                    for e in errors.into_iter().take(5) {
                        self.log(format!("  [AcoustID] {e}"));
                    }
                }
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
                    if auto_play_first && !self.playlist.visible_track_ids.is_empty() {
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
                    if auto_play_first && !self.playlist.visible_track_ids.is_empty() {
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
                    self.catalog.on_album_tree_ready(gen_id, nodes);
                }
                BgJobMsg::AlbumCardsReady { gen_id, cards } => {
                    self.catalog.on_album_cards_ready(gen_id, cards);
                }
                BgJobMsg::InsightsReady { gen_id, insights } => {
                    self.catalog.on_insights_ready(gen_id, insights);
                }
                BgJobMsg::FacetsReady {
                    gen_id,
                    cols,
                    matching_ids,
                } => {
                    if gen_id == self.facets.facets_gen {
                        self.facets.cached_cols = cols;
                        self.facets.matching_ids = matching_ids;
                        self.facets.building = false;
                        self.catalog.facets_dirty = false;
                        if self.facets.has_active_filter() || self.has_library_browse_filter() {
                            self.rebuild_visible_rows();
                        }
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
                BgJobMsg::ArtistImageLoaded { key, image } => {
                    self.artist_art.on_image_loaded(ctx, key, image);
                }
                BgJobMsg::ArtistArtIndexReady { gen_id, index } => {
                    let count = index.len();
                    self.artist_art.on_index_ready(gen_id, index);
                    self.backdrop.invalidate();
                    if count > 0 {
                        self.log(format!("Indexed artist artwork for {count} artist(s)."));
                    }
                }
                BgJobMsg::ArtistArtSaved {
                    artist,
                    saved_paths,
                    errors,
                } => {
                    let n = saved_paths.len();
                    if n > 0 {
                        self.artist_art.on_saved_images(&artist, saved_paths);
                        self.backdrop.invalidate();
                        self.caches.hero_banner = None;
                        self.log(format!("Saved {n} artist image(s) for '{artist}'."));
                    }
                    for err in errors {
                        warn!("Artist image save failed for '{artist}': {err}");
                        self.log(format!("Artist image save failed: {err}"));
                    }
                }
                BgJobMsg::ArtistArtFetched {
                    artist,
                    saved_path,
                    error,
                    auto,
                } => {
                    let got_one = saved_path.is_some();
                    self.artist_art.finish_fetch(&artist, saved_path);
                    if got_one {
                        self.backdrop.invalidate();
                        self.caches.hero_banner = None;
                        self.log(format!("Fetched and saved artist image for '{artist}'."));
                    } else if let Some(err) = error {
                        warn!("Artist image fetch failed for '{artist}': {err}");
                        if !auto {
                            self.log(format!("Artist photo lookup failed for '{artist}': {err}"));
                        }
                    } else if !auto {
                        self.log(format!("No online artist photo found for '{artist}'."));
                    }
                }
                BgJobMsg::AutoEqImported(res) => match res {
                    Ok(parsed) => {
                        self.audio_cfg.set_parametric_eq(parsed, &self.audio);
                        self.modals.prefs.peq_import_error = None;
                    }
                    Err(e) => {
                        self.modals.prefs.peq_import_error = Some(e);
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
                    self.handle_tag_updates_done(context_label, saved_tracks, errors, error_samples);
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
                    self.modals.prefs.available_devices = devices;
                    self.modals.prefs.devices_loaded = true;
                    self.modals.prefs.devices_loading = false;
                }
                BgJobMsg::IncrementalLibraryPathsDone { tracks } => {
                    self.handle_incremental_scan_done(tracks);
                }
                BgJobMsg::LastfmAuthStarted { auth_url } => {
                    self.lastfm_status.auth_pending_url = Some(auth_url.clone());
                    self.lastfm_status.auth_in_progress = true;
                    self.lastfm_status.last_error = None;
                    ctx.open_url(egui::OpenUrl::new_tab(auth_url));
                }
                BgJobMsg::LastfmAuthCompleted {
                    username,
                    session_key,
                } => {
                    self.lastfm.username = Some(username.clone());
                    self.lastfm.session_key = Some(session_key);
                    self.lastfm_status.auth_in_progress = false;
                    self.lastfm_status.auth_pending_url = None;
                    self.lastfm_status.auth_invalid = false;
                    self.lastfm_status.last_error = None;
                    if let Some(ref tx) = self.scrobble_tx {
                        let _ = tx.send(crate::jobs::ScrobbleCmd::UpdateConfig(self.lastfm.clone()));
                    }
                    self.log(format!("Connected Last.fm as '{username}'."));
                }
                BgJobMsg::LastfmAuthFailed(err) => {
                    self.lastfm_status.auth_in_progress = false;
                    self.lastfm_status.auth_pending_url = None;
                    self.lastfm_status.last_error = Some(err.clone());
                    warn!("Last.fm auth failed: {err}");
                    self.log(format!("Last.fm auth failed: {err}"));
                }
                BgJobMsg::LastfmLoveDone {
                    track_id,
                    loved,
                    label,
                } => {
                    self.lastfm_status.loved_cache = Some((track_id, loved));
                    let verb = if loved { "Loved" } else { "Unloved" };
                    let entry = format!("{verb}: {label}");
                    self.lastfm_status.recent_events.insert(0, entry.clone());
                    self.lastfm_status.recent_events.truncate(6);
                    self.log(format!("Last.fm {entry}"));
                }
                BgJobMsg::LastfmStatus {
                    pending_count,
                    last_scrobbled,
                    last_error,
                    auth_invalid,
                } => {
                    self.lastfm_status.pending_count = pending_count;
                    if let Some(ref lbl) = last_scrobbled
                        && self.lastfm_status.last_scrobbled.as_ref() != Some(lbl)
                    {
                        self.lastfm_status
                            .recent_events
                            .insert(0, format!("Scrobbled: {lbl}"));
                        self.lastfm_status.recent_events.truncate(6);
                    }
                    if last_scrobbled.is_some() {
                        self.lastfm_status.last_scrobbled = last_scrobbled;
                    }
                    self.lastfm_status.last_error = last_error;
                    self.lastfm_status.auth_invalid = auth_invalid;
                }
                BgJobMsg::Info(msg) => {
                    self.log(msg);
                }
                BgJobMsg::Warning(msg) => {
                    warn!("{msg}");
                    self.log(format!("Warning: {msg}"));
                }
                BgJobMsg::ScanError(e) => {
                    self.scanning = false;
                    error!("Library scan error: {e}");
                    self.log(format!("Library scan error: {e}"));
                }
                BgJobMsg::TrackedJobError(e) => {
                    self.active_bg_jobs = self.active_bg_jobs.saturating_sub(1);
                    self.converter_progress = None;
                    error!("Background job error: {e}");
                    self.log(format!("Background job error: {e}"));
                }
                BgJobMsg::Error(e) => {
                    error!("Background task error: {e}");
                    self.log(format!("Background task error: {e}"));
                }
            }
        }
    }

    fn handle_tag_updates_done(
        &mut self,
        context_label: String,
        saved_tracks: Vec<Track>,
        errors: usize,
        error_samples: Vec<String>,
    ) {
        self.active_bg_jobs = self.active_bg_jobs.saturating_sub(1);
        let saved = saved_tracks.len();
        for updated in saved_tracks {
            if self.catalog.contains(updated.id) {
                self.artwork_cache.borrow_mut().invalidate_track(&updated);
                self.catalog.upsert_track(updated, false);
            }
        }
        if saved > 0 {
            self.catalog.invalidate_album_views();
            self.trigger_facets_rebuild();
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

    fn handle_incremental_scan_done(&mut self, tracks: Vec<Track>) {
        self.scanning = false;
        if tracks.is_empty() {
            return;
        }
        let count = tracks.len();
        let mut added_new = false;
        for t in tracks {
            self.artwork_cache.borrow_mut().invalidate_track(&t);
            if self.catalog.upsert_track(t, false) {
                added_new = true;
            }
        }
        if added_new {
            self.catalog.refresh_library_ids();
        }
        self.catalog.invalidate_album_views();
        self.invalidate_facets();
        self.refresh_autoplaylists();
        self.rebuild_visible_rows();
        self.log(format!("Incremental scan updated {count} track(s)."));
    }

    fn handle_replay_gain_done(&mut self, track: Track) {
        self.active_bg_jobs = self.active_bg_jobs.saturating_sub(1);
        let tid = track.id;
        let gain_db = track.replay_gain.track_gain_db.unwrap_or(0.0);
        let peak = track.replay_gain.track_peak.unwrap_or(0.0);
        if self.catalog.contains(tid) {
            self.catalog.upsert_track(track, false);
        } else {
            self.catalog.invalidate_cell_cache_for(tid);
        }
        self.log(format!(
            "ReplayGain scanned: {gain_db:+.2} dB (peak {peak:.4})"
        ));
    }

    fn handle_album_replay_gain_done(&mut self, tracks: Vec<Track>) {
        self.active_bg_jobs = self.active_bg_jobs.saturating_sub(1);
        let count = tracks.len();
        for t in tracks {
            if self.catalog.contains(t.id) {
                self.catalog.upsert_track(t, false);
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
                if self.lyrics.track_id == Some(track_id) {
                    let (lines, synced) = crate::lyrics::parse_lyrics(&raw);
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

    fn handle_mb_apply_done(
        &mut self,
        updated_tracks: Vec<Track>,
        linked_count: usize,
        link_only: bool,
        errors: Vec<String>,
    ) {
        self.active_bg_jobs = self.active_bg_jobs.saturating_sub(1);
        let count = updated_tracks.len();
        if !updated_tracks.is_empty() {
            for t in updated_tracks {
                self.artwork_cache.borrow_mut().invalidate_track(&t);
                if self.catalog.contains(t.id) {
                    self.catalog.upsert_track(t, false);
                }
            }
            self.catalog.invalidate_album_views();
            self.rebuild_visible_rows();
            self.tag_draft = None;
        } else if linked_count > 0 {
            self.catalog.invalidate_insights();
        }
        if link_only {
            self.log(format!(
                "MusicBrainz linked {linked_count} track(s) in DB without modifying files ({} error(s)).",
                errors.len()
            ));
        } else {
            self.log(format!(
                "MusicBrainz tagged {count} file(s), linked {linked_count} in DB ({} error(s)).",
                errors.len()
            ));
        }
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
                    self.modals.file_ops.target_dir = dir.to_string_lossy().into_owned();
                }
            }
            FileDialogTarget::ConverterOutputDir => {
                if let Some(dir) = paths.into_iter().next() {
                    self.modals.converter.output_dir = dir.to_string_lossy().into_owned();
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
            FileDialogTarget::PickArtistArtFolder => {
                if let Some(dir) = paths.into_iter().next() {
                    self.theme.artist_art_folder = Some(dir);
                    self.artist_art.invalidate_folder_index();
                    self.backdrop.invalidate();
                    let eff = self.resolved_effective_accent();
                    self.last_effective_accent = eff;
                    self.active_tokens = crate::theme::apply_theme(ctx, &self.theme, Some(eff));
                }
            }
            FileDialogTarget::PickArtistPortrait => {
                if let Some(artist) = self.modals.pending_artist_image_target.take()
                    && !paths.is_empty()
                {
                    self.save_artist_image_files(artist, paths);
                }
            }
            FileDialogTarget::PickFpcalcBinary => {
                if let Some(path) = paths.into_iter().next() {
                    self.acoustid.fpcalc_path = path.to_string_lossy().into_owned();
                }
            }
        }
    }
}

