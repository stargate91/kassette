use crate::KassetteApp;
use crate::file_dialogs::{
    FileDialogTarget, spawn_import_autoeq, spawn_pick_files, spawn_pick_folder,
};
use crate::i18n::{set_active_locale, t};
use crate::jobs::{self, DbWriteMsg, DiscordCmd, LbCmd, send_discord_cmd, send_lb_cmd};
use crate::modals::prefs::{
    LastfmPrefActions, LibraryPrefActions, PrefActions, PresencePrefActions, ToolsPrefActions,
    UiPrefActions, YtdlpPrefActions,
};
use crate::modals::show_preferences_window;
use crate::panes::playlist::{compile_columns, sync_playlist_table_state};
use crate::theme::{ThemeTokens, apply_theme};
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
        &mut app.locale,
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
        &mut app.listenbrainz,
        &mut app.lb_status,
        &mut app.discord_rpc,
        &mut app.remote,
        &mut app.acoustid,
        &mut app.discogs,
        &mut app.ytdlp,
        &mut app.run_services,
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
    app.audio_cfg.apply_pref_actions(&pref_actions.audio, &app.audio);
    if pref_actions.audio.requeue_next {
        app.queue_next_track();
    }
    if pref_actions.audio.refresh_devices {
        jobs::spawn_list_output_devices(app.bg_tx.clone());
    }
    if pref_actions.audio.import_autoeq {
        spawn_import_autoeq(app.bg_tx.clone());
    }
    apply_ui_pref_actions(app, ctx, pref_actions.ui, prev_sort_col);
    apply_library_pref_actions(app, pref_actions.library);
    apply_lastfm_pref_actions(app, pref_actions.lastfm);
    apply_presence_pref_actions(app, pref_actions.presence);
    if pref_actions.remote_restart {
        app.remote.restart();
    }
    apply_ytdlp_pref_actions(app, pref_actions.ytdlp);
    apply_tools_pref_actions(app, pref_actions.tools);
}

fn apply_presence_pref_actions(app: &mut KassetteApp, actions: PresencePrefActions) {
    if actions.lb_changed {
        send_lb_cmd(app.lb_tx.as_ref(), LbCmd::UpdateConfig(app.listenbrainz.clone()));
    }
    if actions.lb_validate {
        send_lb_cmd(
            app.lb_tx.as_ref(),
            LbCmd::ValidateToken(app.listenbrainz.clone()),
        );
    }
    if actions.lb_flush {
        send_lb_cmd(app.lb_tx.as_ref(), LbCmd::FlushNow);
    }
    if actions.discord_changed {
        send_discord_cmd(
            app.discord_tx.as_ref(),
            DiscordCmd::UpdateConfig(app.discord_rpc.clone()),
        );
        let st = app.active_playback_state();
        let pos = app.active_position_ms();
        app.sync_discord_presence(st, pos, true);
    }
}

fn apply_ui_pref_actions(
    app: &mut KassetteApp,
    ctx: &egui::Context,
    actions: UiPrefActions,
    prev_sort_col: Option<(String, String, bool)>,
) {
    if let Some(new_locale) = actions.locale_changed {
        app.locale = new_locale;
        set_active_locale(new_locale);
        app.tray.refresh_labels();
        app.modals.command_palette.cached_query = None;
        app.caches.hero_banner = None;
        app.caches.properties = None;
        app.caches.dock_meta = None;
        ctx.request_repaint();
    }
    if actions.columns_changed {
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
    if actions.theme_changed {
        let eff = app.resolved_effective_accent();
        app.last_effective_accent = eff;
        app.accent_transition.snap(eff);
        app.active_tokens = apply_theme(ctx, &app.theme, Some(eff));
        app.rebuild_display_rows();
    }
    if actions.pick_background_image {
        spawn_pick_files(
            FileDialogTarget::PickBackgroundImage,
            Some((t("menu.images_filter"), &["png", "jpg", "jpeg", "webp"])),
            app.bg_tx.clone(),
        );
    }
    if actions.pick_artist_art_folder {
        spawn_pick_folder(FileDialogTarget::PickArtistArtFolder, app.bg_tx.clone());
    }
    if actions.open_artist_art_folder {
        app.open_artist_art_folder_in_os();
    }
    if actions.fetch_missing_artist_art {
        app.trigger_batch_fetch_missing_artist_art(false);
    }
    if actions.cancel_artist_art_batch {
        app.cancel_batch_fetch_artist_art();
    }
}

fn apply_library_pref_actions(app: &mut KassetteApp, actions: LibraryPrefActions) {
    if actions.pick_add_root {
        spawn_pick_folder(FileDialogTarget::AddLibraryRoot, app.bg_tx.clone());
    }
    if let Some(r) = actions.remove_root {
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
                app.log(format!(
                    "DB error updating library membership after root removal: {e}"
                ));
            }
        }
        app.catalog.rebuild_track_index();
        app.invalidate_all_library_views();
        app.refresh_autoplaylists();
        app.rebuild_visible_rows();
    }
    if actions.rescan_now {
        app.trigger_rescan(Vec::new());
    }
    if actions.pick_fpcalc_binary {
        spawn_pick_executable(FileDialogTarget::PickFpcalcBinary, app);
    }
    if actions.identify_unlinked_library {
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

fn apply_lastfm_pref_actions(app: &mut KassetteApp, actions: LastfmPrefActions) {
    if actions.cfg_changed {
        jobs::send_scrobble_cmd(
            app.scrobble_tx.as_ref(),
            jobs::ScrobbleCmd::UpdateConfig(app.lastfm.clone()),
        );
    }
    if actions.start_auth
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
    if actions.poll_auth {
        jobs::send_scrobble_cmd(app.scrobble_tx.as_ref(), jobs::ScrobbleCmd::PollAuthOnce);
    }
    if actions.cancel_auth {
        app.lastfm_status.cancel_auth();
        jobs::send_scrobble_cmd(app.scrobble_tx.as_ref(), jobs::ScrobbleCmd::CancelAuth);
    }
    if actions.flush_now {
        jobs::send_scrobble_cmd(app.scrobble_tx.as_ref(), jobs::ScrobbleCmd::FlushNow);
    }
}

fn apply_ytdlp_pref_actions(app: &mut KassetteApp, actions: YtdlpPrefActions) {
    if actions.pick_binary {
        spawn_pick_executable(FileDialogTarget::PickYtdlpBinary, app);
    }
    if actions.pick_download_dir {
        spawn_pick_folder(FileDialogTarget::PickYoutubeDownloadDir, app.bg_tx.clone());
    }
    if actions.open_download_dir
        && let Some(dir) = app.ytdlp.effective_download_dir()
    {
        open_dir_ensuring_exists(app, &dir, "download");
    }
    if actions.pick_cache_dir {
        spawn_pick_folder(FileDialogTarget::PickYoutubeCacheDir, app.bg_tx.clone());
    }
    if actions.open_cache_dir {
        let dir = app.yt_cache_dir();
        open_dir_ensuring_exists(app, &dir, "cache");
    }
    if actions.clear_cache {
        let dir = app.yt_cache_dir();
        match rb_services::ytdlp::clear_ytdlp_cache(&dir) {
            Ok((deleted, freed)) => {
                app.modals.prefs.cached_yt_cache_stats = Some((0, 0));
                app.yt_session.clear_local_cache_entries();
                app.log(format!(
                    "Cleared YouTube cache ({deleted} clip(s), {:.1} MiB freed).",
                    freed as f64 / (1024.0 * 1024.0)
                ));
            }
            Err(e) => app.log(format!("Failed clearing YouTube cache: {e}")),
        }
    }
    if actions.enforce_cache_limit {
        let limit = app.ytdlp.effective_cache_limit();
        if matches!(limit, rb_services::ytdlp::YtdlpCacheLimit::MaxMb(_)) {
            let dir = app.yt_cache_dir();
            rb_services::ytdlp::evict_cache_if_needed(&dir, None, limit);
            app.modals.prefs.cached_yt_cache_stats = None;
        }
    }
}

fn apply_tools_pref_actions(app: &mut KassetteApp, actions: ToolsPrefActions) {
    if actions.install_missing || actions.update_all {
        let tools_dir = resolved_tools_dir(app);
        let status = rb_services::tools_install::detect_external_tools(&app.ytdlp.ytdlp_path, &tools_dir);
        let need_ffmpeg = !status.has_ffmpeg_pair() || actions.update_all;
        let need_ytdlp = status.ytdlp.is_none() || actions.update_all;
        let need_mpv = !status.has_mpv() || actions.update_all;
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
    if actions.open_folder {
        let tools_dir = resolved_tools_dir(app);
        open_dir_ensuring_exists(app, &tools_dir, "tools");
    }
}

fn resolved_tools_dir(app: &KassetteApp) -> PathBuf {
    rb_core::tools::managed_tools_dir().unwrap_or_else(|| {
        app.db_path
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."))
            .join("tools")
    })
}

fn open_dir_ensuring_exists(app: &mut KassetteApp, dir: &std::path::Path, label: &str) {
    if let Err(e) = std::fs::create_dir_all(dir) {
        app.log(format!("Failed creating {label} folder: {e}"));
    } else if let Err(e) = crate::file_dialogs::open_dir_in_os(dir) {
        app.log(format!("Failed opening {label} folder: {e}"));
    }
}

fn spawn_pick_executable(target: FileDialogTarget, app: &KassetteApp) {
    #[cfg(target_os = "windows")]
    let filter = Some(("Executable", &["exe"][..]));
    #[cfg(not(target_os = "windows"))]
    let filter = None;
    spawn_pick_files(target, filter, app.bg_tx.clone());
}
