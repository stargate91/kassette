use crate::KassetteApp;
use crate::jobs::messages::LibraryJobMsg;
use tracing::error;

pub(super) fn handle(app: &mut KassetteApp, msg: LibraryJobMsg) {
    match msg {
        LibraryJobMsg::ScanDone { stats, tracks } => {
            app.scanning = false;
            app.catalog.replace_all(tracks);
            app.invalidate_all_library_views();
            if stats.tracks_updated > 0 || stats.cue_tracks_added > 0 {
                app.artwork_cache.borrow_mut().invalidate_all();
            }
            app.refresh_autoplaylists();
            app.rebuild_visible_rows();
            app.log(format!(
                "Scan done: {} files, {} updated, {} skipped, {} CUE tracks.",
                stats.files_seen,
                stats.tracks_updated,
                stats.tracks_skipped,
                stats.cue_tracks_added
            ));
            if app.appearance.theme.auto_fetch_artist_art {
                app.trigger_batch_fetch_missing_artist_art(true);
            }
            app.flush_queued_watcher_sync();
        }
        LibraryJobMsg::IncrementalLibraryPathsDone { tracks, demoted_ids } => {
            app.scanning = false;
            if tracks.is_empty() && demoted_ids.is_empty() {
                app.flush_queued_watcher_sync();
                return;
            }
            let demoted_count = if !demoted_ids.is_empty() {
                for &tid in &demoted_ids {
                    if let Some(t) = app.get_track(tid).cloned() {
                        app.artwork_cache.borrow_mut().invalidate_track(&t);
                    }
                }
                app.catalog.demote_track_ids(&demoted_ids)
            } else {
                0
            };
            let count = tracks.len();
            for t in tracks {
                app.artwork_cache.borrow_mut().invalidate_track(&t);
                app.catalog.upsert_track(t, false);
            }
            app.catalog.refresh_library_ids();
            app.invalidate_all_library_views();
            app.refresh_autoplaylists();
            app.rebuild_visible_rows();
            app.log(format!(
                "Incremental scan: {count} updated, {demoted_count} removed."
            ));
            if app.appearance.theme.auto_fetch_artist_art
                && count > 0
                && app.artist_art.batch_status().is_none()
            {
                app.trigger_batch_fetch_missing_artist_art(true);
            }
            app.flush_queued_watcher_sync();
        }
        LibraryJobMsg::ImportPathsDone {
            target_playlist_idx,
            insert_at,
            tracks,
            added_ids,
            label,
            auto_play_first,
        } => {
            app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
            app.merge_loaded_tracks(tracks);
            app.apply_imported_track_ids_at(added_ids, target_playlist_idx, insert_at, &label);
            if auto_play_first && !app.playlist.visible_track_ids.is_empty() {
                app.play_visible_row(0);
            }
        }
        LibraryJobMsg::ImportedPlaylistFile {
            name,
            tracks,
            track_ids,
            auto_play_first,
        } => {
            app.merge_loaded_tracks(tracks);
            app.create_playlist_with_tracks(name.clone(), track_ids);
            app.log(format!("Imported playlist '{name}'."));
            if auto_play_first && !app.playlist.visible_track_ids.is_empty() {
                app.play_visible_row(0);
            }
        }
        LibraryJobMsg::ScanError(e) => {
            app.scanning = false;
            error!("Library scan error: {e}");
            app.log(format!("Library scan error: {e}"));
            app.flush_queued_watcher_sync();
        }
    }
}

