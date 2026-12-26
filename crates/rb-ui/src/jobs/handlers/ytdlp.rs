use crate::KassetteApp;
use crate::jobs::messages::YtdlpJobMsg;
use eframe::egui;
use rb_core::TrackId;
use tracing::warn;

pub(super) fn handle(app: &mut KassetteApp, ctx: &egui::Context, msg: YtdlpJobMsg) {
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
                    let mut tids = Vec::with_capacity(entries.len());
                    for (idx, entry) in entries.iter().enumerate() {
                        match app.upsert_ytdlp_entry(entry) {
                            Ok(tid) => {
                                if let Some(Some(bytes)) = thumbnails.get(idx) {
                                    match image::load_from_memory(bytes) {
                                        Ok(img) => {
                                            let rgba = img.to_rgba8();
                                            let cimg = egui::ColorImage::from_rgba_unmultiplied(
                                                [rgba.width() as usize, rgba.height() as usize],
                                                rgba.as_raw(),
                                            );
                                            let dom = crate::color_utils::extract_dominant_accent(&cimg);
                                            let key = std::sync::Arc::new(
                                                crate::artwork_cache::ArtworkKey::Track(tid),
                                            );
                                            let mut cache = app.artwork_cache.borrow_mut();
                                            cache.on_thumb_loaded(ctx, key, Some(cimg.clone()), dom);
                                            cache.on_full_loaded(ctx, tid, Some(cimg));
                                        }
                                        Err(e) => {
                                            warn!(
                                                "Failed decoding YouTube thumbnail for {}: {e}",
                                                entry.url
                                            );
                                        }
                                    }
                                }
                                tids.push(tid);
                            }
                            Err(err) => {
                                app.log(err);
                            }
                        }
                    }
                    let insert_tids = |app: &mut KassetteApp, tids: &[TrackId]| {
                        match target_playlist_idx {
                            Some(Some(pl_idx)) => {
                                app.insert_tracks_to_playlist_idx_at(
                                    pl_idx,
                                    tids.to_vec(),
                                    insert_at,
                                    false,
                                );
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
                    };
                    if action.is_download() {
                        let add_to_playlist =
                            action != crate::modals::OpenLocationAction::DownloadAndPlay;
                        if add_to_playlist {
                            insert_tids(app, &tids);
                        }
                        if let Some(dest_dir) =
                            download_dir.or_else(|| app.ytdlp.effective_download_dir())
                        {
                            let tracks: Vec<rb_core::Track> = tids
                                .iter()
                                .filter_map(|tid| app.get_track(*tid).cloned())
                                .filter(|t| {
                                    rb_services::ytdlp::is_youtube_url(&t.path.to_string_lossy())
                                })
                                .collect();
                            let play_req = if action.wants_play() {
                                tracks
                                    .first()
                                    .map(|t| app.yt_session.begin_download_play(t.id))
                            } else {
                                None
                            };
                            if !tracks.is_empty()
                                && let Some(writer) = app.db_writer.clone()
                            {
                                let in_library = add_to_playlist
                                    || app.catalog.roots.iter().any(|r| dest_dir.starts_with(r));
                                app.active_bg_jobs += 1;
                                app.log(format!(
                                    "Downloading {} YouTube clip(s) to {}...",
                                    tracks.len(),
                                    dest_dir.display()
                                ));
                                crate::jobs::spawn_save_youtube_clips(
                                    app.ytdlp.clone(),
                                    app.yt_cache_dir(),
                                    writer,
                                    tracks,
                                    dest_dir,
                                    in_library,
                                    play_req,
                                    std::sync::Arc::clone(&app.job_progress),
                                    app.bg_tx.clone(),
                                );
                            }
                        } else {
                            app.log("Download skipped: no Download Folder configured.");
                        }
                    } else {
                        insert_tids(app, &tids);
                        app.log(format!("Added {} YouTube item(s) to playlist.", tids.len()));
                        if action.wants_play() && let Some(&first_tid) = tids.first() {
                            app.play_track_id(first_tid, None, true);
                        }
                    }
                }
                Err(e) => {
                    warn!("YouTube lookup failed for {url}: {e}");
                    app.log(format!("YouTube lookup failed for {url}: {e}"));
                }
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
                    if app.mpv.is_available() {
                        let source = streams.video_url.as_deref().unwrap_or(&streams.audio_url);
                        let ext_audio = (!streams.is_cached_local
                            && streams.video_url.is_some()
                            && streams.audio_url != source)
                            .then_some(streams.audio_url.as_str());
                        app.start_mpv_track(track_id, row, true, &orig, source, ext_audio);

                        if !streams.is_cached_local
                            && app.ytdlp.effective_cache_limit().is_enabled()
                            && orig.audio.duration_ms > 0
                            && let Some(video_id) = rb_services::ytdlp::extract_youtube_video_id(&url)
                            && app.yt_session.try_start_cache_job(video_id.clone())
                        {
                            let disp_title = rb_titlefmt::resolve_field("title", &orig).text;
                            crate::jobs::spawn_ytdlp_cache_clip(
                                app.ytdlp.clone(),
                                app.yt_cache_dir(),
                                url,
                                video_id,
                                disp_title,
                                std::sync::Arc::clone(&app.job_progress),
                                app.bg_tx.clone(),
                            );
                        }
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
        YtdlpJobMsg::ClipCached { video_id, result } => {
            app.yt_session.finish_cache_job(&video_id);
            app.modals.prefs.cached_yt_cache_stats = None;
            match result {
                Ok(Some(path)) => match path.metadata() {
                    Ok(meta) => {
                        app.log(format!(
                            "Cached YouTube clip ({:.1} MiB) for offline replay.",
                            meta.len() as f64 / (1024.0 * 1024.0)
                        ));
                    }
                    Err(e) => {
                        warn!(
                            "Failed reading cached YouTube clip metadata '{}': {e}",
                            path.display()
                        );
                    }
                },
                Ok(None) => {}
                Err(e) => {
                    warn!("Background YouTube clip cache failed for {video_id}: {e}");
                }
            }
        }
        YtdlpJobMsg::ClipsSaved {
            saved_tracks,
            errors,
            play_track_id,
        } => {
            app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
            app.modals.prefs.cached_yt_cache_stats = None;
            let saved_n = saved_tracks.len();
            let mut saved_play_ready = false;
            if saved_n > 0 {
                for t in saved_tracks {
                    if play_track_id.is_some_and(|(id, _)| id == t.id) {
                        saved_play_ready = true;
                    }
                    app.yt_session.remove_resolved(t.id);
                    app.artwork_cache.borrow_mut().invalidate_track(&t);
                    app.catalog.upsert_track(t, false);
                }
                app.catalog.rebuild_track_index();
                app.invalidate_all_library_views();
                app.views.insights.invalidate();
                app.refresh_autoplaylists();
                app.rebuild_visible_rows();
            }
            app.log(format!(
                "Saved {saved_n} YouTube clip(s) to disk{}.",
                if errors.is_empty() {
                    String::new()
                } else {
                    format!(" ({} error(s))", errors.len())
                }
            ));
            for e in errors.into_iter().take(5) {
                app.log(format!("  [Save Clip] {e}"));
            }
            if let Some(play_req) = play_track_id
                && app.yt_session.take_pending_download_if(play_req)
            {
                if saved_play_ready {
                    app.play_track_id(play_req.0, None, true);
                } else {
                    warn!(
                        "Skipping pending YouTube playback for track #{}: clip save failed",
                        play_req.0.0
                    );
                    app.log("Could not start YouTube playback because saving the clip failed.");
                }
            }
        }
    }
}

