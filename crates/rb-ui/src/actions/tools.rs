use crate::KassetteApp;
use crate::jobs::{
    spawn_acoustid_identify, spawn_album_rg_scan, spawn_bit_compare, spawn_bpm_scan,
    spawn_cover_embed, spawn_dr_analysis, spawn_lyrics_fetch, spawn_radio_search,
    spawn_remove_picture_slot, spawn_spectrogram, spawn_tag_updates, spawn_track_rg_scan,
    spawn_verify_tracks,
};
use crate::modals::PrefTab;
use crate::panes::PaneKind;
use crate::tag_draft::TagEditDraft;
use crate::run_services::{RunServiceEntry, execute_run_service};
use crate::text_tools::{TextToolPreset, format_tracks_with_preset};
use rb_core::{Track, TrackId};
use rb_library::cover_art::PictureSlot;

#[derive(Default)]
pub(crate) struct ToolActions {
    pub(crate) open_prefs_tab: Option<PrefTab>,
    pub(crate) scan_album_rg_tracks: Option<Vec<Track>>,
    pub(crate) scan_rg_tracks: Vec<Track>,
    pub(crate) analyze_dr_tracks: Option<(String, Vec<Track>)>,
    pub(crate) verify_tracks: Option<(String, Vec<Track>, bool)>,
    pub(crate) bit_compare_tracks: Option<(Track, Track)>,
    pub(crate) scan_bpm_tracks: Option<(Vec<Track>, rb_audio::BpmRange)>,
    pub(crate) open_spectrogram: Option<Track>,
    pub(crate) copy_text_preset: Option<(TextToolPreset, Vec<Track>)>,
    pub(crate) open_text_tools: Option<Vec<Track>>,
    pub(crate) open_masstagger: Option<Vec<Track>>,
    pub(crate) run_service: Option<(RunServiceEntry, Vec<Track>)>,
    pub(crate) discard_tags: bool,
    pub(crate) set_rating: Option<(Vec<TrackId>, Option<u8>)>,
    pub(crate) reset_play_count: Option<Vec<TrackId>>,
    pub(crate) save_tags: Option<TagEditDraft>,
    pub(crate) open_file_ops: Option<Vec<Track>>,
    pub(crate) open_converter: Option<Vec<Track>>,
    pub(crate) open_properties: Option<Option<Vec<usize>>>,
    pub(crate) open_musicbrainz: Option<Vec<Track>>,
    pub(crate) open_discogs: Option<Vec<Track>>,
    pub(crate) identify_acoustid_tracks: Option<Vec<Track>>,
    pub(crate) pick_embed_cover: Option<(Vec<Track>, PictureSlot)>,
    pub(crate) export_cover: Option<(std::path::PathBuf, PictureSlot)>,
    pub(crate) embed_cover: Option<(Vec<Track>, PictureSlot, Vec<u8>)>,
    pub(crate) remove_artwork_slot: Option<(Vec<Track>, PictureSlot)>,
    pub(crate) open_abx: Option<(Track, Track)>,
    pub(crate) fetch_lyrics: Option<TrackId>,
    pub(crate) search_radio: Option<(String, String, String)>,
    pub(crate) close_pane: Option<PaneKind>,
    pub(crate) pick_artist_image: Option<String>,
    pub(crate) drop_artist_image: Option<(String, Vec<std::path::PathBuf>)>,
    pub(crate) fetch_artist_art: Option<String>,
    pub(crate) save_youtube_clips: Option<Vec<TrackId>>,
}

impl ToolActions {
    #[cfg(test)]
    pub(crate) fn apply(self, app: &mut KassetteApp) {
        self.apply_with_ctx(app, None);
    }

    pub(crate) fn apply_with_ctx(self, app: &mut KassetteApp, ctx: Option<&eframe::egui::Context>) {
        if let Some(tab) = self.open_prefs_tab {
            app.modals.prefs.tab = tab;
            app.modals.prefs.open = true;
        }
        if let Some(album_tracks) = self.scan_album_rg_tracks
            && let Some(writer) = app.db.clone_writer()
        {
            app.active_bg_jobs += 1;
            app.log(format!(
                "Scanning Album ReplayGain for {} track(s)...",
                album_tracks.len()
            ));
            spawn_album_rg_scan(writer, album_tracks, app.bg_tx.clone());
        }
        for track in self.scan_rg_tracks {
            if let Some(writer) = app.db.clone_writer() {
                app.active_bg_jobs += 1;
                app.log(format!("Scanning ReplayGain for {}...", track.path.display()));
                spawn_track_rg_scan(writer, track, app.bg_tx.clone());
            }
        }
        if let Some((dr_title, dr_tracks)) = self.analyze_dr_tracks {
            app.active_bg_jobs += 1;
            app.log(format!(
                "Analyzing Dynamic Range for {} track(s)...",
                dr_tracks.len()
            ));
            spawn_dr_analysis(dr_title, dr_tracks, app.bg_tx.clone());
        }
        if let Some((verify_title, verify_tracks, check_transcodes)) = self.verify_tracks
            && !verify_tracks.is_empty()
        {
            app.active_bg_jobs += 1;
            app.log(format!(
                "Verifying integrity{} for {} track(s)...",
                if check_transcodes { " + transcodes" } else { "" },
                verify_tracks.len()
            ));
            spawn_verify_tracks(verify_title, verify_tracks, check_transcodes, app.bg_tx.clone());
        }
        if let Some((track_a, track_b)) = self.bit_compare_tracks {
            app.active_bg_jobs += 1;
            app.log("Running bit-compare on 2 selected tracks...");
            spawn_bit_compare(track_a, track_b, app.bg_tx.clone());
        }
        if let Some((bpm_tracks, range)) = self.scan_bpm_tracks
            && !bpm_tracks.is_empty()
            && let Some(writer) = app.db.clone_writer()
        {
            app.active_bg_jobs += 1;
            app.log(format!(
                "Detecting BPM ({range:?}) for {} track(s)...",
                bpm_tracks.len()
            ));
            spawn_bpm_scan(writer, bpm_tracks, range, app.bg_tx.clone());
        }
        if let Some(track) = self.open_spectrogram {
            app.active_bg_jobs += 1;
            app.log(format!("Computing spectrogram for {}...", track.path.display()));
            spawn_spectrogram(track, app.bg_tx.clone());
        }
        if let Some((preset, tracks)) = self.copy_text_preset {
            match format_tracks_with_preset(&preset, &tracks) {
                Ok(text) => {
                    if let Some(c) = ctx {
                        c.copy_text(text);
                    }
                    app.log(format!("Copied formatted text using '{}'.", preset.name));
                }
                Err(e) => app.log(format!("Text Tools error: {e}")),
            }
        }
        if let Some(tracks) = self.open_text_tools {
            app.modals.text_tools.open_with(tracks, &app.text_tool_presets);
        }
        if let Some(tracks) = self.open_masstagger {
            app.modals.masstagger.open_with(tracks, &app.masstag_scripts);
        }
        if let Some((entry, tracks)) = self.run_service {
            match execute_run_service(&entry, &tracks) {
                Ok(n) => app.log(format!("Run '{}': launched {n} command(s).", entry.name)),
                Err(e) => app.log(format!("Run '{}' failed: {e}", entry.name)),
            }
        }
        if self.discard_tags {
            app.tag_draft = None;
        }
        if let Some((ids, rating)) = self.set_rating {
            app.set_tracks_rating(&ids, rating);
        }
        if let Some(ids) = self.reset_play_count {
            app.reset_tracks_play_count(&ids);
        }
        if let Some(draft) = self.save_tags {
            let updated: Vec<Track> = draft
                .track_ids
                .iter()
                .filter_map(|tid| {
                    let mut t = app.get_track(*tid)?.clone();
                    draft.apply_to_tag_map(&mut t.tags);
                    Some(t)
                })
                .collect();
            if let Some(ref mut d) = app.tag_draft {
                d.dirty = false;
            }
            if !updated.is_empty()
                && let Some(writer) = app.db.clone_writer()
            {
                app.active_bg_jobs += 1;
                app.watcher_state
                    .suppress_for(std::time::Duration::from_secs(3));
                app.log(format!(
                    "Tag Editor: saving tags for {} file(s)...",
                    updated.len()
                ));
                spawn_tag_updates(
                    writer,
                    updated,
                    "Tag Editor".to_string(),
                    app.bg_tx.clone(),
                );
            }
        }
        if let Some(tracks) = self.open_file_ops {
            app.modals.file_ops.tracks = tracks;
            app.modals.file_ops.open = true;
        }
        if let Some(tracks) = self.open_converter {
            app.modals.converter.tracks = tracks;
            app.modals.converter.open = true;
        }
        if let Some(rows_opt) = self.open_properties {
            app.open_properties_modal(rows_opt);
        }
        if let Some(tracks) = self.open_musicbrainz {
            app.modals.musicbrainz.open_for_tracks(tracks);
        }
        if let Some(tracks) = self.open_discogs {
            app.modals.discogs.open_for_tracks(tracks);
        }
        if let Some(tracks) = self.identify_acoustid_tracks
            && !tracks.is_empty()
            && let Some(writer) = app.db.clone_writer()
        {
            app.active_bg_jobs += 1;
            app.log(format!(
                "Identifying {} track(s) via Chromaprint / AcoustID...",
                tracks.len()
            ));
            spawn_acoustid_identify(
                app.db.path.clone(),
                writer,
                app.services.acoustid.clone(),
                tracks,
                app.bg_tx.clone(),
            );
        }
        if let Some((tracks, slot)) = self.pick_embed_cover
            && !tracks.is_empty()
        {
            crate::file_dialogs::spawn_pick_cover_embed(tracks, slot, app.bg_tx.clone());
        }
        if let Some((path, slot)) = self.export_cover {
            crate::file_dialogs::spawn_export_cover(path, slot, app.bg_tx.clone());
        }
        if let Some((tracks, slot, img_bytes)) = self.embed_cover
            && !tracks.is_empty()
        {
            app.active_bg_jobs += 1;
            app.log(format!(
                "Embedding {slot:?} artwork into {} file(s)...",
                tracks.len()
            ));
            spawn_cover_embed(tracks, slot, img_bytes, app.bg_tx.clone());
        }
        if let Some((tracks, slot)) = self.remove_artwork_slot
            && !tracks.is_empty()
        {
            app.active_bg_jobs += 1;
            app.log(format!(
                "Removing {slot:?} artwork from {} file(s)...",
                tracks.len()
            ));
            spawn_remove_picture_slot(tracks, slot, app.bg_tx.clone());
        }
        if let Some((a, b)) = self.open_abx {
            app.modals.abx.open_with_tracks(a, b);
        }
        if let Some(tid) = self.fetch_lyrics
            && app.lyrics.fetching != Some(tid)
            && let Some(t) = app.get_track(tid).cloned()
            && let Some(writer) = app.db.clone_writer()
        {
            app.lyrics.fetching = Some(tid);
            app.lyrics.fetch_status = None;
            app.active_bg_jobs += 1;
            let artist = rb_titlefmt::resolve_field("artist", &t).text;
            let title = rb_titlefmt::resolve_field("title", &t).text;
            app.log(format!("Looking up lyrics on LRCLIB for {artist} - {title}..."));
            spawn_lyrics_fetch(writer, tid, t, app.bg_tx.clone());
        }
        if let Some((query, tag, countrycode)) = self.search_radio
            && !app.radio.searching
        {
            app.radio.searching = true;
            app.radio.error = None;
            app.active_bg_jobs += 1;
            spawn_radio_search(query, tag, countrycode, app.bg_tx.clone());
        }
        if let Some(kind) = self.close_pane {
            app.close_pane_kind(kind);
        }
        if let Some(artist) = self.pick_artist_image {
            app.modals.pending_artist_image_target = Some(artist);
            crate::file_dialogs::spawn_pick_files(
                crate::file_dialogs::FileDialogTarget::PickArtistPortrait,
                Some(("Images", &["png", "jpg", "jpeg", "webp"])),
                app.bg_tx.clone(),
            );
        }
        if let Some((artist, files)) = self.drop_artist_image {
            app.os_drop_consumed = true;
            app.save_artist_image_files(artist, files);
        }
        if let Some(artist) = self.fetch_artist_art {
            app.trigger_fetch_artist_art(artist, false);
        }
        if let Some(tids) = self.save_youtube_clips {
            let tracks: Vec<rb_core::Track> = tids
                .iter()
                .filter_map(|tid| app.get_track(*tid).cloned())
                .filter(|t| rb_services::ytdlp::is_youtube_url(&t.path.to_string_lossy()))
                .collect();
            if !tracks.is_empty() {
                if let Some(dest_dir) = app.ytdlp.effective_download_dir()
                    && let Some(writer) = app.db.clone_writer()
                {
                    app.active_bg_jobs += 1;
                    app.log(format!(
                        "Saving {} YouTube clip(s) permanently to {}...",
                        tracks.len(),
                        dest_dir.display()
                    ));
                    crate::jobs::spawn_save_youtube_clips(
                        app.ytdlp.clone(),
                        app.mpv.is_available(),
                        writer,
                        tracks,
                        dest_dir,
                        true,
                        None,
                        std::sync::Arc::clone(&app.job_progress),
                        app.bg_tx.clone(),
                    );
                } else {
                    app.modals.pending_save_clips_ids = tracks.into_iter().map(|t| t.id).collect();
                    crate::file_dialogs::spawn_pick_folder(
                        crate::file_dialogs::FileDialogTarget::SaveYoutubeClips,
                        app.bg_tx.clone(),
                    );
                }
            }
        }
    }
}

