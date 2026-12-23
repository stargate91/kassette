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
use tracing::{error, warn};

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
        let dispatched = if let Some(ref tx) = app.db_writer_tx {
            match tx.send(DbWriteMsg::RemoveLibraryRoot {
                root: r.clone(),
                remaining_roots: app.catalog.roots.clone(),
            }) {
                Ok(()) => true,
                Err(e) => {
                    error!(
                        "DB writer channel disconnected while removing root {}: {e}; executing synchronously",
                        r.display()
                    );
                    false
                }
            }
        } else {
            false
        };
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
    if pref_actions.lastfm_cfg_changed
        && let Some(ref tx) = app.scrobble_tx
    {
        let _ = tx.send(jobs::ScrobbleCmd::UpdateConfig(app.lastfm.clone()));
    }
    if pref_actions.lastfm_start_auth
        && let Some((api_key, api_secret)) = app.lastfm.resolve_api_pair()
        && let Some(ref tx) = app.scrobble_tx
    {
        app.lastfm_status.begin_auth();
        let _ = tx.send(jobs::ScrobbleCmd::StartAuth {
            api_key,
            api_secret,
        });
    }
    if pref_actions.lastfm_poll_auth
        && let Some(ref tx) = app.scrobble_tx
    {
        let _ = tx.send(jobs::ScrobbleCmd::PollAuthOnce);
    }
    if pref_actions.lastfm_cancel_auth
        && let Some(ref tx) = app.scrobble_tx
    {
        app.lastfm_status.cancel_auth();
        let _ = tx.send(jobs::ScrobbleCmd::CancelAuth);
    }
    if pref_actions.lastfm_flush_now
        && let Some(ref tx) = app.scrobble_tx
    {
        let _ = tx.send(jobs::ScrobbleCmd::FlushNow);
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
        if (need_ffmpeg || need_ytdlp) && !app.modals.prefs.tools_installing {
            app.modals.prefs.tools_installing = true;
            app.modals.prefs.tools_install_status = Some("Starting tools download...".to_string());
            app.active_bg_jobs += 1;
            app.log(format!(
                "Downloading external media tools into {}...",
                tools_dir.display()
            ));
            jobs::spawn_install_external_tools(tools_dir, need_ffmpeg, need_ytdlp, app.bg_tx.clone());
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
        let linked = app.db.load_linked_track_ids().unwrap_or_default();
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
        } else {
            app.active_bg_jobs += 1;
            app.log(format!(
                "Identifying {} unlinked library track(s) via Chromaprint / AcoustID...",
                targets.len()
            ));
            jobs::spawn_acoustid_identify(
                app.db_path.clone(),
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
    }
}

