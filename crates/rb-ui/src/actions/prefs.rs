use crate::KassetteApp;
use crate::file_dialogs::{
    FileDialogTarget, spawn_import_autoeq, spawn_pick_files, spawn_pick_folder,
};
use crate::jobs::{self, DbWriteMsg};
use crate::modals::{PrefActions, show_preferences_window};
use crate::panes::playlist::sync_playlist_table_state;
use crate::panes::playlist::compile_columns;
use crate::theme::{ThemeTokens, WorkspaceBackdropMode, apply_theme};
use eframe::egui;
use std::path::PathBuf;
use tracing::warn;

pub(crate) fn process_preferences_window(
    app: &mut KassetteApp,
    ctx: &egui::Context,
    tokens: &ThemeTokens,
) {
    let prev_sort_col = if app.modals.prefs.open {
        app.playlist.sort_col.and_then(|(idx, asc)| {
            app.columns
                .get(idx)
                .map(|c| (c.title.clone(), c.pattern.clone(), asc))
        })
    } else {
        None
    };
    app.ensure_album_cards();
    let artist_art_dir = app.effective_artist_art_folder();
    let total_artists = app.views.track_artist_cards.len();
    let with_art = if total_artists > 0 {
        app.views
            .track_artist_cards
            .iter()
            .filter(|c| app.artist_art.index.get(&c.artist).is_some())
            .count()
    } else {
        app.artist_art.index.len()
    };
    let yt_cache_dir = app.yt_cache_dir();
    let pref_actions = show_preferences_window(
        ctx,
        &mut app.modals.prefs,
        &mut app.audio_cfg,
        &mut app.playback,
        &mut app.columns,
        &mut app.theme,
        &mut app.shortcuts,
        &app.catalog.roots,
        &artist_art_dir,
        (with_art, total_artists),
        app.artist_art.batch_status(),
        &mut app.lastfm,
        &app.lastfm_status,
        &mut app.acoustid,
        &mut app.ytdlp,
        &yt_cache_dir,
        tokens,
    );
    apply_preferences_actions(app, ctx, pref_actions, prev_sort_col);
}

fn apply_preferences_actions(
    app: &mut KassetteApp,
    ctx: &egui::Context,
    pref_actions: PrefActions,
    prev_sort_col: Option<(String, String, bool)>,
) {
    app.audio_cfg.apply_pref_actions(&pref_actions, &app.audio);
    if pref_actions.refresh_devices {
        jobs::spawn_list_output_devices(app.bg_tx.clone());
    }
    if pref_actions.columns_changed {
        app.playlist.sort_col = prev_sort_col.and_then(|(t, p, asc)| {
            app.columns
                .iter()
                .position(|c| c.title == t && c.pattern == p)
                .map(|idx| (idx, asc))
        });
        app.compiled_cols = compile_columns(&app.columns);
        app.catalog.clear_cell_caches();
        if let Some(tid) = app.playlist_table_id {
            sync_playlist_table_state(ctx, tid, &app.columns);
        }
    }
    if pref_actions.theme_changed {
        let eff = app.resolved_effective_accent();
        app.last_effective_accent = eff;
        app.accent_transition.snap(eff);
        app.active_tokens = apply_theme(ctx, &app.theme, Some(eff));
        app.rebuild_display_rows();
    }
    if pref_actions.import_autoeq {
        spawn_import_autoeq(app.bg_tx.clone());
    }
    if pref_actions.pick_add_root {
        spawn_pick_folder(FileDialogTarget::AddLibraryRoot, app.bg_tx.clone());
    }
    if pref_actions.pick_background_image {
        spawn_pick_files(
            FileDialogTarget::PickBackgroundImage,
            Some(("Images", &["png", "jpg", "jpeg", "webp"])),
            app.bg_tx.clone(),
        );
    }
    if pref_actions.pick_artist_art_folder {
        spawn_pick_folder(FileDialogTarget::PickArtistArtFolder, app.bg_tx.clone());
    }
    if pref_actions.open_artist_art_folder {
        app.open_artist_art_folder_in_os();
    }
    if pref_actions.fetch_missing_artist_art {
        app.trigger_batch_fetch_missing_artist_art(false);
    }
    if pref_actions.cancel_artist_art_batch {
        app.cancel_batch_fetch_artist_art();
    }
    if let Some(r) = pref_actions.remove_root {
        app.catalog.roots.retain(|root| root != &r);
        app.catalog.demote_outside_roots();
        let dispatched = app.db_writer.as_ref().is_some_and(|w| {
            w.send(DbWriteMsg::RemoveLibraryRoot {
                root: r.clone(),
                remaining_roots: app.catalog.roots.clone(),
            })
        });
        if !dispatched {
            if let Err(e) = app.db.remove_root(&r) {
                warn!("Failed to remove root {}: {e}", r.display());
                app.log(format!("DB error removing root {}: {e}", r.display()));
            }
            if let Err(e) = app.db.demote_tracks_outside_roots(&app.catalog.roots) {
                warn!("Failed to update library membership after root removal: {e}");
            }
        }
        app.catalog.rebuild_track_index();
        app.invalidate_all_library_views();
        app.refresh_autoplaylists();
        app.rebuild_visible_rows();
    }
    if pref_actions.rescan_now {
        app.trigger_rescan(Vec::new());
    }
    if pref_actions.lastfm_cfg_changed {
        jobs::send_scrobble_cmd(
            app.scrobble_tx.as_ref(),
            jobs::ScrobbleCmd::UpdateConfig(app.lastfm.clone()),
        );
    }
    if pref_actions.lastfm_start_auth
        && let Some((api_key, api_secret)) = app.lastfm.resolve_api_pair()
    {
        match app.scrobble_tx.as_ref() {
            Some(tx) => match tx.send(jobs::ScrobbleCmd::StartAuth {
                api_key,
                api_secret,
            }) {
                Ok(()) => app.lastfm_status.begin_auth(),
                Err(e) => {
                    tracing::warn!("Last.fm worker command channel closed: {e}");
                    app.lastfm_status.cancel_auth();
                    app.log(format!("Last.fm auth unavailable (worker closed): {e}"));
                }
            },
            None => {
                app.lastfm_status.cancel_auth();
                app.log("Last.fm auth unavailable: background scrobble worker is not running.");
            }
        }
    }
    if pref_actions.lastfm_poll_auth {
        jobs::send_scrobble_cmd(app.scrobble_tx.as_ref(), jobs::ScrobbleCmd::PollAuthOnce);
    }
    if pref_actions.lastfm_cancel_auth {
        app.lastfm_status.cancel_auth();
        jobs::send_scrobble_cmd(app.scrobble_tx.as_ref(), jobs::ScrobbleCmd::CancelAuth);
    }
    if pref_actions.lastfm_flush_now {
        jobs::send_scrobble_cmd(app.scrobble_tx.as_ref(), jobs::ScrobbleCmd::FlushNow);
    }
    if pref_actions.pick_fpcalc_binary {
        #[cfg(target_os = "windows")]
        let filter = Some(("Executable", &["exe"][..]));
        #[cfg(not(target_os = "windows"))]
        let filter = None;
        spawn_pick_files(FileDialogTarget::PickFpcalcBinary, filter, app.bg_tx.clone());
    }
    if pref_actions.pick_ytdlp_binary {
        #[cfg(target_os = "windows")]
        let filter = Some(("Executable", &["exe"][..]));
        #[cfg(not(target_os = "windows"))]
        let filter = None;
        spawn_pick_files(FileDialogTarget::PickYtdlpBinary, filter, app.bg_tx.clone());
    }
    if pref_actions.pick_ytdlp_download_dir {
        spawn_pick_folder(FileDialogTarget::PickYoutubeDownloadDir, app.bg_tx.clone());
    }
    if pref_actions.open_ytdlp_download_dir
        && let Some(dir) = app.ytdlp.effective_download_dir()
    {
        if let Err(e) = std::fs::create_dir_all(&dir) {
            app.log(format!("Failed creating download folder: {e}"));
        } else if let Err(e) = crate::file_dialogs::open_dir_in_os(&dir) {
            app.log(format!("Failed opening download folder: {e}"));
        }
    }
    if pref_actions.pick_ytdlp_cache_dir {
        spawn_pick_folder(FileDialogTarget::PickYoutubeCacheDir, app.bg_tx.clone());
    }
    if pref_actions.open_ytdlp_cache_dir {
        let dir = app.yt_cache_dir();
        if let Err(e) = std::fs::create_dir_all(&dir) {
            app.log(format!("Failed creating cache folder: {e}"));
        } else if let Err(e) = crate::file_dialogs::open_dir_in_os(&dir) {
            app.log(format!("Failed opening cache folder: {e}"));
        }
    }
    if pref_actions.clear_ytdlp_cache {
        let dir = app.yt_cache_dir();
        match rb_services::ytdlp::clear_ytdlp_cache(&dir) {
            Ok((deleted, freed)) => {
                app.modals.prefs.cached_yt_cache_stats = Some((0, 0));
                app.resolved_youtube.retain(|_, (_, _, s)| !s.is_cached_local);
                app.log(format!(
                    "Cleared YouTube cache ({deleted} clip(s), {:.1} MiB freed).",
                    freed as f64 / (1024.0 * 1024.0)
                ));
            }
            Err(e) => app.log(format!("Failed clearing YouTube cache: {e}")),
        }
    }
    if pref_actions.enforce_ytdlp_cache_limit {
        let limit = app.ytdlp.effective_cache_limit();
        if matches!(limit, rb_services::ytdlp::YtdlpCacheLimit::MaxMb(_)) {
            let dir = app.yt_cache_dir();
            rb_services::ytdlp::evict_cache_if_needed(&dir, None, limit);
            app.modals.prefs.cached_yt_cache_stats = None;
        }
    }
    if pref_actions.install_missing_tools || pref_actions.update_ytdlp {
        let tools_dir = rb_core::tools::managed_tools_dir().unwrap_or_else(|| {
            app.db_path
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."))
                .join("tools")
        });
        let status = rb_services::tools_install::detect_external_tools(&app.ytdlp.ytdlp_path, &tools_dir);
        let need_ffmpeg = !status.has_ffmpeg_pair() || pref_actions.update_ytdlp;
        let need_ytdlp = status.ytdlp.is_none() || pref_actions.update_ytdlp;
        let need_mpv = !status.has_mpv() || pref_actions.update_ytdlp;
        if (need_ffmpeg || need_ytdlp || need_mpv) && !app.modals.prefs.tools_installing {
            app.modals.prefs.tools_installing = true;
            app.modals.prefs.tools_install_status = Some("Starting tools download...".to_string());
            app.active_bg_jobs += 1;
            app.log(format!(
                "Downloading external media tools into {}...",
                tools_dir.display()
            ));
            jobs::spawn_install_external_tools(
                tools_dir,
                need_ffmpeg,
                need_ytdlp,
                need_mpv,
                app.bg_tx.clone(),
            );
        }
    }
    if pref_actions.open_tools_folder {
        let tools_dir = rb_core::tools::managed_tools_dir().unwrap_or_else(|| {
            app.db_path
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."))
                .join("tools")
        });
        if let Err(e) = std::fs::create_dir_all(&tools_dir) {
            app.log(format!("Failed creating tools folder: {e}"));
        } else if let Err(e) = crate::file_dialogs::open_dir_in_os(&tools_dir) {
            app.log(format!("Failed opening tools folder: {e}"));
        }
    }
    if pref_actions.identify_unlinked_library {
        let linked = match app.db.load_linked_track_ids() {
            Ok(ids) => ids,
            Err(e) => {
                tracing::error!("Failed loading linked track IDs before AcoustID run: {e}");
                app.log(format!("AcoustID failed reading DB links: {e}"));
                return;
            }
        };
        let targets: Vec<rb_core::Track> = app
            .catalog
            .tracks
            .iter()
            .filter(|t| {
                t.in_library
                    && t.id.0 > 0
                    && t.subsong_index.is_none()
                    && !t.is_stream()
                    && !linked.contains(&t.id)
            })
            .map(|t| (**t).clone())
            .collect();
        if targets.is_empty() {
            app.log("All library tracks are already entity-linked.");
        } else if let Some(writer) = app.db_writer.clone() {
            app.active_bg_jobs += 1;
            app.log(format!(
                "Identifying {} unlinked library track(s) via Chromaprint / AcoustID...",
                targets.len()
            ));
            jobs::spawn_acoustid_identify(
                app.db_path.clone(),
                writer,
                app.acoustid.clone(),
                targets,
                app.bg_tx.clone(),
            );
        }
    }
}

pub(crate) fn apply_file_dialog_paths(
    app: &mut KassetteApp,
    ctx: &egui::Context,
    target: FileDialogTarget,
    paths: Vec<PathBuf>,
) {
    match target {
        FileDialogTarget::ImportAudioFiles => app.import_files(paths),
        FileDialogTarget::AddLibraryRoot => {
            if let Some(dir) = paths.into_iter().next() {
                app.trigger_rescan(vec![dir]);
            }
        }
        FileDialogTarget::FileOpsTargetDir => {
            if let Some(dir) = paths.into_iter().next() {
                app.modals.file_ops.target_dir = dir.to_string_lossy().into_owned();
            }
        }
        FileDialogTarget::ConverterOutputDir => {
            if let Some(dir) = paths.into_iter().next() {
                app.modals.converter.output_dir = dir.to_string_lossy().into_owned();
            }
        }
        FileDialogTarget::PickBackgroundImage => {
            if let Some(path) = paths.into_iter().next() {
                app.theme.background_image_path = Some(path);
                app.theme.background_mode = WorkspaceBackdropMode::CustomImage;
                app.backdrop.invalidate();
                let eff = app.resolved_effective_accent();
                app.last_effective_accent = eff;
                app.active_tokens = apply_theme(ctx, &app.theme, Some(eff));
            }
        }
        FileDialogTarget::PickArtistArtFolder => {
            if let Some(dir) = paths.into_iter().next() {
                app.theme.artist_art_folder = Some(dir);
                app.artist_art.invalidate_folder_index();
                app.backdrop.invalidate();
                let eff = app.resolved_effective_accent();
                app.last_effective_accent = eff;
                app.active_tokens = apply_theme(ctx, &app.theme, Some(eff));
            }
        }
        FileDialogTarget::PickArtistPortrait => {
            if let Some(artist) = app.modals.pending_artist_image_target.take()
                && !paths.is_empty()
            {
                app.save_artist_image_files(artist, paths);
            }
        }
        FileDialogTarget::PickFpcalcBinary => {
            if let Some(path) = paths.into_iter().next() {
                app.acoustid.fpcalc_path = path.to_string_lossy().into_owned();
            }
        }
        FileDialogTarget::PickYtdlpBinary => {
            if let Some(path) = paths.into_iter().next() {
                app.ytdlp.ytdlp_path = path.to_string_lossy().into_owned();
                app.modals.prefs.cached_tools_status = None;
            }
        }
        FileDialogTarget::PickYoutubeDownloadDir => {
            if let Some(dir) = paths.into_iter().next() {
                app.ytdlp.download_dir = dir.to_string_lossy().into_owned();
                if let Some((url, action)) = app.modals.pending_url_download.take() {
                    app.add_youtube_url(&url, action, Some(dir));
                }
            } else {
                app.modals.pending_url_download = None;
            }
        }
        FileDialogTarget::PickYoutubeCacheDir => {
            if let Some(dir) = paths.into_iter().next() {
                app.ytdlp.cache_dir = dir.to_string_lossy().into_owned();
                app.modals.prefs.cached_yt_cache_stats = None;
            }
        }
        FileDialogTarget::SaveYoutubeClips => {
            let tids = std::mem::take(&mut app.modals.pending_save_clips_ids);
            if let Some(dest_dir) = paths.into_iter().next() {
                let tracks: Vec<rb_core::Track> = tids
                    .iter()
                    .filter_map(|tid| app.get_track(*tid).cloned())
                    .filter(|t| rb_services::ytdlp::is_youtube_url(&t.path.to_string_lossy()))
                    .collect();
                if !tracks.is_empty()
                    && let Some(writer) = app.db_writer.clone()
                {
                    app.active_bg_jobs += 1;
                    app.log(format!(
                        "Saving {} YouTube clip(s) permanently to {}...",
                        tracks.len(),
                        dest_dir.display()
                    ));
                    jobs::spawn_save_youtube_clips(
                        app.ytdlp.clone(),
                        app.yt_cache_dir(),
                        writer,
                        tracks,
                        dest_dir,
                        true,
                        None,
                        std::sync::Arc::clone(&app.job_progress),
                        app.bg_tx.clone(),
                    );
                }
            }
        }
    }
}

