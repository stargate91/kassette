mod artwork;
mod audio_tools;
mod lastfm;
mod library;
mod tagging;

use super::messages::{BgJobMsg, MediaJobMsg, UiCacheJobMsg};
use crate::KassetteApp;
use crate::actions::apply_file_dialog_paths;
use eframe::egui;
use rb_core::TrackId;
use tracing::{error, warn};

impl KassetteApp {
    pub(crate) fn poll_bg_jobs(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.bg_rx.try_recv() {
            match msg {
                BgJobMsg::Library(m) => library::handle(self, m),
                BgJobMsg::Artwork(m) => artwork::handle(self, ctx, m),
                BgJobMsg::Tagging(m) => tagging::handle(self, m),
                BgJobMsg::AudioTools(m) => audio_tools::handle(self, m),
                BgJobMsg::UiCache(m) => handle_ui_cache(self, m),
                BgJobMsg::Lastfm(m) => lastfm::handle(self, ctx, m),
                BgJobMsg::Media(m) => handle_media(self, ctx, m),
                BgJobMsg::FileDialogPaths { target, paths } => {
                    apply_file_dialog_paths(self, ctx, target, paths);
                }
                BgJobMsg::Info(msg) => self.log(msg),
                BgJobMsg::Warning(msg) => {
                    warn!("{msg}");
                    self.log(format!("Warning: {msg}"));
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
}

fn handle_ui_cache(app: &mut KassetteApp, msg: UiCacheJobMsg) {
    match msg {
        UiCacheJobMsg::AlbumTree { gen_id, nodes } => {
            app.views.on_album_tree_ready(gen_id, nodes);
        }
        UiCacheJobMsg::AlbumCards {
            gen_id,
            cards,
            track_artists,
        } => {
            app.views.on_album_cards_ready(gen_id, cards, track_artists);
        }
        UiCacheJobMsg::Insights { gen_id, insights } => {
            app.views.on_insights_ready(gen_id, insights);
        }
        UiCacheJobMsg::Facets {
            gen_id,
            cols,
            matching_ids,
        } => {
            if app.facets.on_ready(gen_id, cols, matching_ids) {
                app.views.facets_dirty = false;
                if app.facets.has_active_filter() || app.has_library_browse_filter() {
                    app.rebuild_visible_rows();
                }
            }
        }
    }
}

fn handle_media(app: &mut KassetteApp, ctx: &egui::Context, msg: MediaJobMsg) {
    match msg {
        MediaJobMsg::LyricsFetched { track_id, result } => {
            handle_lyrics_fetched(app, track_id, result);
        }
        MediaJobMsg::LocalLyricsLoaded {
            track_id,
            lines,
            is_synced,
        } => {
            app.lyrics.on_local_loaded(track_id, lines, is_synced);
        }
        MediaJobMsg::RadioSearchDone(res) => {
            app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
            match app.radio.on_search_done(res) {
                Ok(count) => app.log(format!("Radio Browser returned {count} station(s).")),
                Err(e) => {
                    warn!("Radio Browser search failed: {e}");
                    app.log(format!("Radio Browser search failed: {e}"));
                }
            }
        }
        MediaJobMsg::YtdlpMetadataLoaded {
            url,
            result,
            thumbnails,
            action,
            download_dir,
            target_playlist_idx,
        } => {
            app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
            match result {
                Ok(entries) => {
                    let mut tids = Vec::with_capacity(entries.len());
                    for (idx, entry) in entries.iter().enumerate() {
                        if let Some(tid) = app.upsert_ytdlp_entry(entry) {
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
                                        warn!("Failed decoding YouTube thumbnail for {}: {e}", entry.url);
                                    }
                                }
                            }
                            tids.push(tid);
                        }
                    }
                    let insert_tids = |app: &mut crate::KassetteApp, tids: &[rb_core::TrackId]| {
                        match target_playlist_idx {
                            Some(Some(pl_idx)) => {
                                app.add_tracks_to_playlist_idx(pl_idx, tids.to_vec(), false);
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
                        if let Some(dest_dir) = download_dir.or_else(|| app.ytdlp.effective_download_dir())
                        {
                            let tracks: Vec<rb_core::Track> = tids
                                .iter()
                                .filter_map(|tid| app.get_track(*tid).cloned())
                                .filter(|t| {
                                    rb_services::ytdlp::is_youtube_url(&t.path.to_string_lossy())
                                })
                                .collect();
                            let play_req = if action.wants_play() {
                                tracks.first().map(|t| {
                                    app.youtube_resolve_gen = app.youtube_resolve_gen.wrapping_add(1);
                                    let req = (t.id, app.youtube_resolve_gen);
                                    app.pending_download_play = Some(req);
                                    req
                                })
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
        MediaJobMsg::YtdlpStreamsResolved {
            track_id,
            gen_id,
            url,
            result,
        } => match result {
            Ok(streams) => {
                app.resolved_youtube
                    .insert(track_id, (url.clone(), std::time::Instant::now(), streams.clone()));
                if app.pending_youtube_play == Some((track_id, gen_id))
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
                            && app.active_yt_cache_ids.insert(video_id.clone())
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
                if app.pending_youtube_play == Some((track_id, gen_id)) {
                    app.pending_youtube_play = None;
                }
                if app.playback.playing_track_id == Some(track_id) {
                    app.playback.playing_track_id = None;
                    app.playback.playing_row_idx = None;
                }
                warn!("YouTube stream resolve failed: {e}");
                app.log(format!("YouTube playback failed: {e}"));
            }
        },
        MediaJobMsg::YtdlpClipCached { video_id, result } => {
            app.active_yt_cache_ids.remove(&video_id);
            app.modals.prefs.cached_yt_cache_stats = None;
            match result {
                Ok(Some(path)) => {
                    if let Ok(meta) = path.metadata() {
                        app.log(format!(
                            "Cached YouTube clip ({:.1} MiB) for offline replay.",
                            meta.len() as f64 / (1024.0 * 1024.0)
                        ));
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    warn!("Background YouTube clip cache failed for {video_id}: {e}");
                }
            }
        }
        MediaJobMsg::YoutubeClipsSaved {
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
                    app.resolved_youtube.remove(&t.id);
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
                && app.pending_download_play == Some(play_req)
            {
                app.pending_download_play = None;
                if saved_play_ready {
                    app.play_track_id(play_req.0, None, true);
                }
            }
        }
        MediaJobMsg::ToolsInstallProgress(status) => {
            app.modals.prefs.tools_install_status = Some(status);
        }
        MediaJobMsg::ToolsInstallDone(res) => {
            app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
            app.modals.prefs.tools_installing = false;
            app.modals.prefs.cached_tools_status = None;
            match res {
                Ok(installed) => {
                    let summary = if installed.is_empty() {
                        "External tools are up to date.".to_string()
                    } else {
                        format!("Installed: {}", installed.join(", "))
                    };
                    app.modals.prefs.tools_install_status = Some(summary.clone());
                    app.log(summary);
                    if !app.mpv.is_available() {
                        app.mpv = crate::mpv::MpvPlayer::try_new(
                            ctx.clone(),
                            app.gl_get_proc_address.clone(),
                            &app.ytdlp.ytdlp_path,
                        );
                        if app.mpv.is_available() {
                            app.log("libmpv video engine initialized.");
                        }
                    }
                }
                Err(e) => {
                    warn!("External tool installation failed: {e}");
                    app.modals.prefs.tools_install_status = Some(format!("Error: {e}"));
                    app.log(format!("External tool install failed: {e}"));
                }
            }
        }
    }
}

fn handle_lyrics_fetched(
    app: &mut KassetteApp,
    track_id: TrackId,
    result: Result<Option<String>, String>,
) {
    app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
    match app.lyrics.on_fetched(track_id, result) {
        Ok(true) => app.log("Fetched lyrics from LRCLIB."),
        Ok(false) => app.log("No matching lyrics found on LRCLIB."),
        Err(e) => {
            warn!("LRCLIB lookup failed: {e}");
            app.log(format!("Lyrics fetch failed: {e}"));
        }
    }
}

