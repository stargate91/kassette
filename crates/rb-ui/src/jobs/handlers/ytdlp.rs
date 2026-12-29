use crate::SondeApp;
use crate::jobs::messages::YtdlpJobMsg;
use eframe::egui;
use rb_core::TrackId;
use tracing::warn;

pub(super) fn handle(app: &mut SondeApp, ctx: &egui::Context, msg: YtdlpJobMsg) {
    match msg {
        YtdlpJobMsg::MetadataLoaded {
            url,
            result,
            thumbnails,
            action,
            download_dir,
            target_playlist_idx,
            insert_at,
        } => {
            app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
            match result {
                Ok(entries) => {
                    handle_resolved_ytdlp_entries(
                        app,
                        ctx,
                        entries,
                        thumbnails,
                        action,
                        download_dir,
                        target_playlist_idx,
                        insert_at,
                    );
                }
                Err(e) => {
                    warn!("YouTube lookup failed for {url}: {e}");
                    app.log(format!("YouTube lookup failed for {url}: {e}"));
                }
            }
        }
        YtdlpJobMsg::BatchMetadataLoaded {
            entries,
            thumbnails,
            failed,
            action,
            download_dir,
            target_playlist_idx,
            insert_at,
        } => {
            app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
            for (url, err) in failed {
                warn!("YouTube lookup failed for {url}: {err}");
                app.log(format!("YouTube lookup failed for {url}: {err}"));
            }
            if !entries.is_empty() {
                handle_resolved_ytdlp_entries(
                    app,
                    ctx,
                    entries,
                    thumbnails,
                    action,
                    download_dir,
                    target_playlist_idx,
                    insert_at,
                );
            }
        }
        YtdlpJobMsg::StreamsResolved {
            track_id,
            gen_id,
            url,
            result,
        } => match result {
            Ok(streams) => {
                app.yt_session
                    .insert_resolved(track_id, url.clone(), streams.clone());
                if app.yt_session.is_pending_play(track_id, gen_id)
                    && let Some(orig) = app.get_track(track_id).cloned()
                {
                    let row = app.playback.playing_row_idx;
                    if app.mpv.is_available()
                        && app.ytdlp.effective_media_mode(true)
                            == rb_services::ytdlp::YtdlpMediaMode::VideoAndAudio
                    {
                        let source = streams.video_url.as_deref().unwrap_or(&streams.audio_url);
                        let ext_audio = (streams.video_url.is_some()
                            && streams.audio_url != source)
                            .then_some(streams.audio_url.as_str());
                        app.start_mpv_track(track_id, row, true, &orig, source, ext_audio);
                    } else {
                        app.play_resolved_youtube_track(track_id, row, true, &orig, &streams);
                    }
                }
            }
            Err(e) => {
                app.yt_session.clear_pending_play_if(track_id, gen_id);
                if app.playback.playing_track_id == Some(track_id) {
                    app.playback.playing_track_id = None;
                    app.playback.playing_row_idx = None;
                }
                warn!("YouTube stream resolve failed: {e}");
                app.log(format!("YouTube playback failed: {e}"));
            }
        },
        YtdlpJobMsg::ClipSaved { track } => {
            let tid = track.id;
            app.yt_session.finish_downloading_one(tid);
            app.yt_session.remove_resolved(tid);
            app.artwork_cache.borrow_mut().invalidate_track(&track);
            app.catalog.upsert_track(track, false);
            app.catalog.rebuild_track_index();
            app.invalidate_all_library_views();
            app.refresh_autoplaylists();
            app.rebuild_visible_rows();
            if app.yt_session.take_pending_download_for_track(tid) {
                app.play_track_id(tid, None, true);
            }
        }
        YtdlpJobMsg::ClipsDownloadDone {
            track_ids,
            saved_count,
            errors,
        } => {
            app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
            app.yt_session.finish_downloading_batch(&track_ids);
            let total_err = errors.len();
            app.log(format!(
                "Saved {saved_count} YouTube clip(s) to disk{}.",
                if total_err == 0 {
                    String::new()
                } else {
                    format!(" ({total_err} error(s))")
                }
            ));
            for e in errors.into_iter().take(5) {
                app.log(format!("  [Save Clip] {e}"));
            }
            if total_err > 5 {
                app.log(format!(
                    "  [Save Clip] ...and {} more error(s) (see log file)",
                    total_err - 5
                ));
            }
            if let Some(pending_tid) = app.yt_session.clear_pending_download_if_in(&track_ids) {
                warn!(
                    "Skipping pending YouTube playback for track #{}: clip save failed",
                    pending_tid.0
                );
                app.log("Could not start YouTube playback because saving the clip failed.");
            }
        }
    }
}

fn handle_resolved_ytdlp_entries(
    app: &mut SondeApp,
    ctx: &egui::Context,
    entries: Vec<rb_services::ytdlp::YtdlpTrackEntry>,
    thumbnails: Vec<Option<(egui::ColorImage, Option<[u8; 3]>)>>,
    action: crate::modals::OpenLocationAction,
    download_dir: Option<std::path::PathBuf>,
    target_playlist_idx: Option<Option<usize>>,
    insert_at: Option<usize>,
) {
    let mut tids = Vec::with_capacity(entries.len());
    let mut thumbs_iter = thumbnails.into_iter();
    for entry in &entries {
        let thumb_opt = thumbs_iter.next().flatten();
        match app.upsert_ytdlp_entry(entry) {
            Ok(tid) => {
                if let Some((cimg, dom)) = thumb_opt {
                    let key =
                        std::sync::Arc::new(crate::artwork_cache::ArtworkKey::Track(tid));
                    let mut cache = app.artwork_cache.borrow_mut();
                    cache.on_thumb_loaded(ctx, key, Some(cimg.clone()), dom);
                    cache.on_full_loaded(ctx, tid, Some(cimg));
                }
                tids.push(tid);
            }
            Err(err) => {
                app.log(err);
            }
        }
    }
    if tids.is_empty() {
        return;
    }
    if action.is_download() {
        insert_ytdlp_track_ids(app, &tids, target_playlist_idx, insert_at);
        if let Some(dest_dir) = download_dir.or_else(|| app.ytdlp.effective_download_dir()) {
            app.start_youtube_clip_downloads(&tids, dest_dir, true, action.wants_play());
        } else {
            app.log("Download skipped: no Download Folder configured.");
        }
    } else {
        insert_ytdlp_track_ids(app, &tids, target_playlist_idx, insert_at);
        app.log(format!("Added {} YouTube item(s) to playlist.", tids.len()));
        if action.wants_play() && let Some(&first_tid) = tids.first() {
            app.play_track_id(first_tid, None, true);
        }
    }
}

fn insert_ytdlp_track_ids(
    app: &mut SondeApp,
    tids: &[TrackId],
    target_playlist_idx: Option<Option<usize>>,
    insert_at: Option<usize>,
) {
    match target_playlist_idx {
        Some(Some(pl_idx)) => {
            app.insert_tracks_to_playlist_idx_at(pl_idx, tids.to_vec(), insert_at, false);
        }
        Some(None) => {
            let name = app.playlist.next_default_playlist_name();
            app.create_playlist_with_tracks(name, tids.to_vec());
        }
        None => {
            app.insert_track_ids_into_manual_playlist(tids, "YouTube Clips");
            app.rebuild_visible_rows();
        }
    }
}

