use crate::{SondeApp, UiCaches};
use crate::appearance::AppearanceRuntime;
use crate::artwork_cache::ArtworkCache;
use crate::db_runtime::DbRuntime;
use crate::facets_state::FacetState;
use crate::jobs::{
    spawn_artist_image_workers, spawn_artwork_workers,
};
use crate::library_catalog::LibraryCatalog;
use crate::library_views::{LibraryBrowserState, LibraryViewCaches};
use crate::library_watcher::LibraryWatcherState;
use crate::media_keys::OsMediaControls;
use crate::modals::ModalState;
use crate::panes::lyrics::LyricsState;
use crate::column_spec::compile_columns;
use crate::panes::radio::RadioState;
use crate::playback::PlaybackController;
use crate::playlist_state::PlaylistWorkspace;
use crate::services_runtime::ExternalServices;
use crate::settings::PersistedUiState;
use crate::theme::install_fonts;
use crate::tray::SystemTray;
use crate::visualizers::VisualizerState;
use crossbeam_channel::unbounded;
use rb_audio::AudioEngine;
use rb_core::{Playlist, PlaylistId};
use rb_library::LibraryWatcher;
use rb_titlefmt::TitleFormat;
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use tracing::{error, warn};

impl Drop for SondeApp {
    fn drop(&mut self) {
        self.shutdown_flag.store(true, Ordering::Release);
        self.modals.clear_properties_session();
        self.save_persisted_state();
        self.finalize_active_play_session();
        self.services.shutdown();

        // Shut down artwork workers before joining db_writer so their cloned DbWriter
        // handles are released and the writer channel closes cleanly without deadlocking.
        let _ = self.artwork_cache.borrow_mut().shutdown();
        for j in self.art_worker_joins.drain(..) {
            if j.join().is_err() {
                error!("Artwork worker thread panicked during shutdown");
            }
        }

        self.db.shutdown();
    }
}

impl SondeApp {
    pub fn new_with_ipc(
        cc: &eframe::CreationContext<'_>,
        db_path: PathBuf,
        startup_paths: Vec<PathBuf>,
        portable_mode: bool,
        ipc_rx: Option<std::sync::mpsc::Receiver<Vec<PathBuf>>>,
    ) -> Self {
        let os_media = OsMediaControls::new(cc);
        let os_drop = crate::os_drop::OsDropController::attach(cc);
        let tray = SystemTray::new(Some(cc.egui_ctx.clone()));
        Self::init_with_platform(
            &cc.egui_ctx,
            cc.get_proc_address.clone(),
            os_media,
            os_drop,
            tray,
            db_path,
            startup_paths,
            portable_mode,
            ipc_rx,
        )
    }

    #[cfg(test)]
    pub(crate) fn new_for_test(
        egui_ctx: &egui::Context,
        db_path: PathBuf,
        startup_paths: Vec<PathBuf>,
        portable_mode: bool,
        ipc_rx: Option<std::sync::mpsc::Receiver<Vec<PathBuf>>>,
    ) -> Self {
        Self::init_with_platform(
            egui_ctx,
            None,
            OsMediaControls::new_headless(),
            crate::os_drop::OsDropController::default(),
            SystemTray::new_headless(),
            db_path,
            startup_paths,
            portable_mode,
            ipc_rx,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn init_with_platform(
        egui_ctx: &egui::Context,
        gl_get_proc_address: Option<crate::mpv::gl_renderer::GlGetProcAddress>,
        os_media: OsMediaControls,
        os_drop: crate::os_drop::OsDropController,
        tray: SystemTray,
        db_path: PathBuf,
        startup_paths: Vec<PathBuf>,
        portable_mode: bool,
        ipc_rx: Option<std::sync::mpsc::Receiver<Vec<PathBuf>>>,
    ) -> Self {
        // Reserve CPU headroom for real-time audio threads during parallel background scans/RG/DR.
        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        let bg_threads = cores.saturating_sub(1).max(1);
        if let Err(e) = rayon::ThreadPoolBuilder::new()
            .num_threads(bg_threads)
            .build_global()
        {
            tracing::debug!("Rayon global thread pool already initialized: {e}");
        }

        let tools_dir = db_path
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."))
            .join("tools");
        rb_core::tools::set_managed_tools_dir(tools_dir);

        let (bg_tx, bg_rx) = unbounded();
        let mut db = DbRuntime::open(db_path.clone(), bg_tx.clone());
        let audio = AudioEngine::start().expect("failed to initialize audio engine");

        let mut startup_logs = vec!["Sonde initialized.".to_string()];
        let (p, corrupt_ui_state_backup, ui_state_load_failed) =
            match PersistedUiState::load_from_db_checked(&db.conn, &mut startup_logs) {
                Ok((s, bak)) => (s, bak, false),
                Err(e) => {
                    error!("Failed loading persisted UI state from SQLite: {e}");
                    startup_logs.push(format!(
                        "Error reading persisted UI state from DB ({e}); auto-save disabled to protect stored settings."
                    ));
                    (PersistedUiState::default(), None, true)
                }
            };

        rb_core::tools::apply_external_tools_config(&p.tools);

        crate::i18n::set_active_locale(p.locale);
        install_fonts(egui_ctx);
        let appearance = AppearanceRuntime::new(egui_ctx, p.theme);
        let playback = PlaybackController::new(
            p.replay_gain_mode,
            p.rg_preamp_db,
            p.rg_prevent_clipping,
            p.playback_order,
            p.volume,
            p.muted,
            p.playback_follows_cursor,
            p.cursor_follows_playback,
        );
        audio.send(rb_audio::AudioCommand::SetVolume(playback.effective_volume()));
        p.audio_cfg.send_all(&audio);

        let p_ytdlp_path = p.ytdlp.ytdlp_path.clone();
        let mpv = crate::mpv::MpvPlayer::try_new(
            egui_ctx.clone(),
            gl_get_proc_address.clone(),
            &p_ytdlp_path,
        );
        let tracks = db
            .conn
            .load_all_tracks()
            .expect("failed to load library tracks from SQLite database");
        let mut playlists = db
            .conn
            .load_playlists()
            .expect("failed to load playlists from SQLite database");
        if playlists.is_empty() {
            let mut pl = Playlist {
                id: PlaylistId(0),
                name: "Playlist 1".into(),
                tracks: Vec::new(),
                active_index: None,
                auto_query: None,
            };
            pl.id = db
                .conn
                .save_playlist(&pl)
                .expect("failed to persist initial default playlist");
            playlists.push(pl);
        }

        let roots = db
            .conn
            .roots()
            .expect("failed to load library roots from SQLite database");
        let mut startup_watcher_err: Option<String> = None;
        let watcher = if roots.is_empty() {
            None
        } else {
            match LibraryWatcher::watch(&roots) {
                Ok(w) => Some(w),
                Err(e) => {
                    let msg = format!("Filesystem watcher unavailable: {e}");
                    warn!("{msg}");
                    startup_logs.push(msg.clone());
                    startup_watcher_err = Some(msg);
                    None
                }
            }
        };

        let db_writer = db.clone_writer().expect("db writer started");
        let (art_tx, art_worker_joins) =
            spawn_artwork_workers(db_path.clone(), db_writer.clone(), bg_tx.clone());
        let artwork_cache = RefCell::new(ArtworkCache::new(Some(art_tx)));
        let (artist_img_tx, artist_comp_tx) = spawn_artist_image_workers(bg_tx.clone());
        let services = ExternalServices::start(
            db_path,
            db_writer,
            bg_tx.clone(),
            p.lastfm,
            p.discord_rpc,
        );
        let neg_now_unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let neg_artist_art = match db.conn.load_negative_lookup_keys(
            "artist_art",
            30 * 86_400,
            neg_now_unix,
        ) {
            Ok(set) => set,
            Err(e) => {
                warn!("Failed loading negative artist_art cache keys: {e}");
                Default::default()
            }
        };
        let neg_lrclib = match db.conn.load_negative_lookup_keys(
            "lrclib",
            30 * 86_400,
            neg_now_unix,
        ) {
            Ok(set) => set,
            Err(e) => {
                warn!("Failed loading negative lrclib cache keys: {e}");
                Default::default()
            }
        };
        let active_playlist_id = p.active_playlist_id;
        let saved_sort_col = p.playlist_sort_col;
        let resume_track_id = p.resume_track_id;
        let resume_position_ms = p.resume_position_ms;

        let compiled_cols = compile_columns(&p.columns);
        let now = Instant::now();

        let mut app = Self {
            db,
            audio,
            os_media,
            tray,
            window_hidden: false,
            watcher_state: LibraryWatcherState::new(watcher, roots.clone()),
            catalog: LibraryCatalog::new(tracks, roots),
            views: LibraryViewCaches::new(),
            playlist: PlaylistWorkspace::new(
                playlists,
                p.group_by_album,
                p.collapsed_album_groups,
            ),
            playback,
            portable_mode,
            browser: LibraryBrowserState::new(
                p.library_pane_mode,
                p.grid_mode,
                p.album_grid_sort,
                p.artist_grid_sort,
                p.library_view_mode,
            ),
            os_drop,
            os_drop_frame: crate::os_drop::OsDropFrame::default(),
            os_drop_consumed: false,
            facets: FacetState::new(p.facet_patterns),
            shortcuts: p.shortcuts,
            layout_editing_mode: false,
            visualizer_suspended_for_video: false,
            last_video_playback_active: false,
            always_on_top: false,
            playlist_table_id: None,
            active_pane: crate::library_views::ActivePane::Playlist,
            tree: p.tree,
            columns: p.columns,
            compiled_cols,
            status_pattern: TitleFormat::compile(
                "[%codec%][ | %bitrate% kbps][ | %samplerate% Hz][ | %channels%]",
            )
            .unwrap(),
            window_title_pattern: crate::playback_sync::compile_window_title_pattern(
                &appearance.theme.window_title_format,
            ),
            current_window_title: String::new(),
            audio_cfg: p.audio_cfg,
            locale: p.locale,
            appearance,
            artist_art: crate::artist_art::ArtistArtState::new(
                Some(artist_img_tx),
                Some(artist_comp_tx),
            ),
            seeking_ms: None,
            last_live_seek: now,
            last_live_seek_ms: 0,
            artwork_cache,
            artwork_fullscreen: crate::modals::artwork_fullscreen::ArtworkFullscreenState::new(
                p.theater_layout_mode,
            ),
            lyrics: LyricsState::default(),
            visualizers: VisualizerState::new(p.visualizer_mode),
            mpv,
            gl_get_proc_address,
            startup_window_clamped: false,
            tag_draft: None,
            modals: ModalState::default(),
            caches: UiCaches::default(),
            radio: RadioState::default(),
            console_log: startup_logs,
            bg_tx,
            bg_rx,
            scanning: false,
            active_bg_jobs: 0,
            shutdown_flag: Arc::new(AtomicBool::new(false)),
            job_progress: crate::jobs::TaskProgressTracker::new(egui_ctx.clone()),
            art_worker_joins,
            services,
            ytdlp: p.ytdlp,
            tools: p.tools,
            yt_session: crate::youtube_session::YoutubeSessionState::default(),
            sleep_timer: crate::scheduler::SleepTimerState::default(),
            ipc_rx,
            corrupt_ui_state_backup,
            ui_state_load_failed,
            queued_watcher_batches: Vec::new(),
            watcher_error: startup_watcher_err,
            needs_full_reconcile: false,
        };
        app.artist_art.catalog.seed_auto_attempted(neg_artist_art);
        app.lyrics.seed_auto_attempted(neg_lrclib);
        if let Some(pid) = active_playlist_id
            && let Some(idx) = app.playlist.playlists.iter().position(|pl| pl.id.0 == pid)
        {
            app.playlist.active_idx = idx;
        }
        app.refresh_autoplaylists();
        app.rebuild_visible_rows();
        if let Some((ref title, ref pattern, asc)) = saved_sort_col
            && let Some(col_idx) = app
                .columns
                .iter()
                .position(|c| &c.title == title && &c.pattern == pattern)
        {
            app.playlist.sort_col = Some((col_idx, asc));
            app.apply_sort(col_idx, asc);
        }
        if startup_paths.is_empty()
            && let Some(tid) = resume_track_id.map(rb_core::TrackId)
            && app.catalog.contains(tid)
        {
            app.playback.playing_track_id = Some(tid);
            app.playback.playing_row_idx = app
                .playlist
                .visible_track_ids
                .iter()
                .position(|&id| id == tid);
            if let Some(row) = app.playback.playing_row_idx {
                app.select_single_row(row);
                app.playlist.scroll_to_row = Some((row, Some(egui::Align::Center)));
            }
            app.playback.pending_resume = Some((tid, resume_position_ms));
        }
        if portable_mode {
            app.log("Running in Portable Mode.");
        }
        if !startup_paths.is_empty() {
            app.import_files_with_autoplay(startup_paths, true);
        }
        app.maybe_install_external_tools(false, true);
        app
    }

    pub(crate) fn save_persisted_state(&mut self) {
        if self.ui_state_load_failed {
            warn!("Skipping save_persisted_state because initial UI state DB load failed");
            return;
        }
        let playlist_sort_col = self.playlist.sort_col.and_then(|(idx, asc)| {
            self.columns
                .get(idx)
                .map(|c| (c.title.clone(), c.pattern.clone(), asc))
        });
        let mut saved_tree = self.tree.clone();
        if self.visualizer_suspended_for_video && !self.has_pane(crate::PaneKind::Visualizer) {
            crate::panes::add_pane_in_tree(&mut saved_tree, crate::PaneKind::Visualizer);
        }
        let state = PersistedUiState {
            tree: saved_tree,
            columns: self.columns.clone(),
            replay_gain_mode: self.playback.replay_gain_mode,
            rg_preamp_db: self.playback.rg_preamp_db,
            rg_prevent_clipping: self.playback.rg_prevent_clipping,
            playback_order: self.playback.order,
            volume: self.playback.volume,
            muted: self.playback.muted,
            audio_cfg: self.audio_cfg.clone(),
            locale: self.locale,
            theme: self.appearance.theme.clone(),
            playback_follows_cursor: self.playback.follows_cursor,
            cursor_follows_playback: self.playback.cursor_follows_playback,
            group_by_album: self.playlist.group_by_album,
            collapsed_album_groups: self.playlist.collapsed_album_groups.clone(),
            library_pane_mode: self.browser.pane_mode,
            grid_mode: self.browser.grid_mode,
            album_grid_sort: self.browser.album_grid_sort,
            artist_grid_sort: self.browser.artist_grid_sort,
            library_view_mode: self.browser.view_mode,
            visualizer_mode: self.visualizers.mode,
            theater_layout_mode: self.artwork_fullscreen.layout_mode,
            facet_patterns: self.facets.patterns.clone(),
            shortcuts: self.shortcuts.clone(),
            lastfm: self.services.lastfm.clone(),
            discord_rpc: self.services.discord_rpc.clone(),
            ytdlp: self.ytdlp.clone(),
            tools: self.tools.clone(),
            active_playlist_id: self.playlist.active_playlist().map(|p| p.id.0),
            playlist_sort_col,
            resume_track_id: self.playback.playing_track_id.map(|t| t.0),
            resume_position_ms: self.active_position_ms(),
        };
        let corrupt_backup = self.corrupt_ui_state_backup.take();
        if !self.db.enqueue(crate::jobs::DbWriteMsg::SaveUiState {
            state: Box::new(state),
            corrupt_backup: corrupt_backup.clone(),
        }) {
            self.corrupt_ui_state_backup = corrupt_backup;
            warn!("Skipped persisting UI state to SQLite: DB writer unavailable");
        }
    }
}
