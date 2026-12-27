use crate::KassetteApp;
use crate::jobs::messages::TaggingJobMsg;
use rb_core::Track;

pub(super) fn handle(app: &mut KassetteApp, msg: TaggingJobMsg) {
    match msg {
        TaggingJobMsg::ReplayGain { track } => handle_replay_gain_done(app, track),
        TaggingJobMsg::AlbumReplayGain { tracks } => {
            handle_album_replay_gain_done(app, tracks);
        }
        TaggingJobMsg::FileOps {
            moved,
            errors,
            error_samples,
            tracks,
        } => {
            app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
            if !tracks.is_empty() {
                for t in tracks {
                    app.artwork_cache.borrow_mut().invalidate_track(&t);
                    app.catalog.upsert_track(t, true);
                }
                app.catalog.rebuild_track_index();
                app.invalidate_all_library_views();
                app.rebuild_visible_rows();
            }
            app.log(format!(
                "File Operations finished: {moved} moved/renamed, {errors} error(s)."
            ));
            for msg in error_samples {
                app.log(format!("  [FileOps] {msg}"));
            }
        }
        TaggingJobMsg::TagUpdates {
            context_label,
            saved_tracks,
            errors,
            error_samples,
        } => {
            handle_tag_updates_done(app, context_label, saved_tracks, errors, error_samples);
        }
        TaggingJobMsg::PropertiesTagsLoaded { gen_id, refreshed } => {
            handle_properties_tags_loaded(app, gen_id, refreshed);
        }
        TaggingJobMsg::MbSearch(res) => {
            app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
            app.modals.musicbrainz.on_search_done(res);
        }
        TaggingJobMsg::MbDetail(res) => {
            app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
            app.modals.musicbrainz.on_detail_done(res);
        }
        TaggingJobMsg::MbApply {
            updated_tracks,
            linked_count,
            errors,
        } => handle_mb_apply_done(app, updated_tracks, linked_count, errors),
        TaggingJobMsg::AcoustId {
            updated_tracks,
            fingerprinted,
            tagged,
            skipped,
            errors,
        } => {
            app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
            if !updated_tracks.is_empty() {
                for t in updated_tracks {
                    if app.catalog.contains(t.id) {
                        app.catalog.upsert_track(t, false);
                    }
                }
                app.catalog.rebuild_track_index();
                app.invalidate_all_library_views();
                app.views.insights.invalidate();
                app.trigger_facets_rebuild();
                app.refresh_autoplaylists();
                app.rebuild_visible_rows();
                app.tag_draft = None;
            }
            app.log(format!(
                "AcoustID tagging done: {fingerprinted} fingerprinted, {tagged} file(s) tagged, {skipped} skipped ({} error(s)).",
                errors.len()
            ));
            for e in errors.into_iter().take(5) {
                app.log(format!("  [AcoustID] {e}"));
            }
        }
        TaggingJobMsg::BpmScanDone { tracks, errors } => {
            handle_bpm_scan_done(app, tracks, errors);
        }
        TaggingJobMsg::DiscogsSearch(res) => {
            app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
            app.modals.discogs.on_search_done(res);
        }
        TaggingJobMsg::DiscogsDetail(res) => {
            app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
            app.modals.discogs.on_detail_done(res);
        }
        TaggingJobMsg::DiscogsApply {
            updated_tracks,
            errors,
        } => handle_discogs_apply_done(app, updated_tracks, errors),
    }
}

fn handle_tag_updates_done(
    app: &mut KassetteApp,
    context_label: String,
    saved_tracks: Vec<Track>,
    errors: usize,
    error_samples: Vec<String>,
) {
    app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
    let saved = saved_tracks.len();
    for updated in saved_tracks {
        if app.catalog.contains(updated.id) {
            app.artwork_cache.borrow_mut().invalidate_track(&updated);
            app.catalog.upsert_track(updated, false);
        }
    }
    if saved > 0 {
        app.catalog.rebuild_track_index();
        app.invalidate_all_library_views();
        app.views.insights.invalidate();
        app.trigger_facets_rebuild();
        app.refresh_autoplaylists();
        app.rebuild_visible_rows();
    }
    app.lyrics.track_id = None;
    app.tag_draft = None;
    app.log(format!(
        "{context_label} updated {saved} file(s){}.",
        if errors > 0 {
            format!(" ({errors} error(s))")
        } else {
            String::new()
        }
    ));
    for msg in error_samples {
        app.log(format!("  [{context_label}] {msg}"));
    }
}

fn handle_replay_gain_done(app: &mut KassetteApp, track: Track) {
    app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
    let tid = track.id;
    let gain_db = track.replay_gain.track_gain_db.unwrap_or(0.0);
    let peak = track.replay_gain.track_peak.unwrap_or(0.0);
    if app.catalog.contains(tid) {
        app.catalog.upsert_track(track, false);
    } else {
        app.catalog.invalidate_cell_cache_for(tid);
    }
    app.log(format!(
        "ReplayGain scanned: {gain_db:+.2} dB (peak {peak:.4})"
    ));
}

fn handle_album_replay_gain_done(app: &mut KassetteApp, tracks: Vec<Track>) {
    app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
    let count = tracks.len();
    for t in tracks {
        if app.catalog.contains(t.id) {
            app.catalog.upsert_track(t, false);
        }
    }
    app.log(format!("Album ReplayGain updated for {count} track(s)."));
}

fn handle_bpm_scan_done(app: &mut KassetteApp, tracks: Vec<Track>, errors: Vec<String>) {
    app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
    let count = tracks.len();
    if count > 0 {
        for t in tracks {
            if app.catalog.contains(t.id) {
                app.catalog.upsert_track(t, false);
            }
        }
        app.refresh_autoplaylists();
        app.rebuild_visible_rows();
    }
    app.log(format!(
        "BPM scan finished: updated {count} track(s) ({} error(s)).",
        errors.len()
    ));
    for e in errors.into_iter().take(5) {
        app.log(format!("  [BPM] {e}"));
    }
}

fn handle_mb_apply_done(
    app: &mut KassetteApp,
    updated_tracks: Vec<Track>,
    linked_count: usize,
    errors: Vec<String>,
) {
    app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
    let count = updated_tracks.len();
    if !updated_tracks.is_empty() {
        for t in updated_tracks {
            app.artwork_cache.borrow_mut().invalidate_track(&t);
            if app.catalog.contains(t.id) {
                app.catalog.upsert_track(t, false);
            }
        }
        app.views.invalidate_album_views();
        app.rebuild_visible_rows();
        app.tag_draft = None;
    } else if linked_count > 0 {
        app.views.insights.invalidate();
    }
    app.log(format!(
        "MusicBrainz tagged {count} file(s), linked {linked_count} in library ({} error(s)).",
        errors.len()
    ));
    for e in errors.into_iter().take(5) {
        app.log(format!("  [MusicBrainz] {e}"));
    }
}

fn handle_discogs_apply_done(
    app: &mut KassetteApp,
    updated_tracks: Vec<Track>,
    errors: Vec<String>,
) {
    app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
    let count = updated_tracks.len();
    if !updated_tracks.is_empty() {
        for t in updated_tracks {
            app.artwork_cache.borrow_mut().invalidate_track(&t);
            if app.catalog.contains(t.id) {
                app.catalog.upsert_track(t, false);
            }
        }
        app.views.invalidate_album_views();
        app.rebuild_visible_rows();
        app.tag_draft = None;
    }
    app.log(format!(
        "Discogs tagged {count} file(s) ({} error(s)).",
        errors.len()
    ));
    for e in errors.into_iter().take(5) {
        app.log(format!("  [Discogs] {e}"));
    }
}

fn handle_properties_tags_loaded(
    app: &mut KassetteApp,
    gen_id: u64,
    refreshed: Vec<(rb_core::TrackId, rb_core::TagMap)>,
) {
    if gen_id != app.modals.properties_tags_gen_id || !app.modals.properties_open {
        return;
    }
    let mut to_persist = Vec::new();
    for (tid, fresh_tags) in refreshed {
        let Some(existing) = app.catalog.get(tid) else {
            continue;
        };
        if existing.tags == fresh_tags {
            continue;
        }
        let mut updated = existing.clone();
        updated.tags = fresh_tags;
        to_persist.push(updated.clone());
        app.catalog.upsert_track(updated, false);
    }
    if !to_persist.is_empty() {
        app.db
            .enqueue(crate::jobs::DbWriteMsg::Exec(Box::new(move |db| {
                if let Err(e) = db.upsert_tracks_batch(&to_persist) {
                    tracing::warn!("Failed to persist refreshed properties tags: {e}");
                }
            })));
        app.catalog.rebuild_track_index();
        app.invalidate_all_library_views();
        app.views.insights.invalidate();
        app.trigger_facets_rebuild();
        app.refresh_autoplaylists();
        app.rebuild_visible_rows();
        if !app.tag_draft.as_ref().is_some_and(|d| d.dirty)
            && app.modals.properties_ids == app.modals.properties_tags_target_ids
        {
            let target_tracks: Vec<Track> = app
                .modals
                .properties_ids
                .iter()
                .filter_map(|&tid| app.get_track(tid).cloned())
                .collect();
            app.tag_draft = Some(crate::tag_draft::TagEditDraft::from_tracks(&target_tracks));
        }
    }
}

