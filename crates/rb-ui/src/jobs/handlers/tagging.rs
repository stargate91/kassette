use crate::SondeApp;
use crate::jobs::messages::TaggingJobMsg;
use rb_core::Track;

pub(super) fn handle(app: &mut SondeApp, msg: TaggingJobMsg) {
    match msg {
        TaggingJobMsg::ReplayGain { track } => handle_replay_gain_done(app, track),
        TaggingJobMsg::AlbumReplayGain { tracks } => {
            handle_album_replay_gain_done(app, tracks);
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
    }
}

fn handle_tag_updates_done(
    app: &mut SondeApp,
    context_label: String,
    saved_tracks: Vec<Track>,
    errors: usize,
    error_samples: Vec<String>,
) {
    app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
    app.modals.properties_saving = false;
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
        app.trigger_facets_rebuild();
        app.refresh_autoplaylists();
        app.rebuild_visible_rows();
    }
    app.lyrics.track_id = None;
    if errors == 0 {
        app.tag_draft = None;
    } else if let Some(ref mut d) = app.tag_draft {
        d.dirty = true;
    }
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

fn handle_replay_gain_done(app: &mut SondeApp, track: Track) {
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

fn handle_album_replay_gain_done(app: &mut SondeApp, tracks: Vec<Track>) {
    app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
    let count = tracks.len();
    for t in tracks {
        if app.catalog.contains(t.id) {
            app.catalog.upsert_track(t, false);
        }
    }
    app.log(format!("Album ReplayGain updated for {count} track(s)."));
}

fn handle_properties_tags_loaded(
    app: &mut SondeApp,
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

