use crate::{KassetteApp, UiCaches};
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
use crate::mini_deck::MiniDeckState;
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
use std::time::Instant;
use tracing::{error, warn};

impl Drop for KassetteApp {
    fn drop(&mut self) {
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

impl KassetteApp {
    pub fn new_with_ipc(
        cc: &eframe::CreationContext<'_>,
        db_path: PathBuf,
        startup_paths: Vec<PathBuf>,
        portable_mode: bool,
        ipc_rx: Option<std::sync::mpsc::Receiver<Vec<PathBuf>>>,
    ) -> Self {
        let os_media = OsMediaControls::new(cc);
        let os_drop = crate::os_drop::OsDropController::attach(cc);
        let tray = SystemTray::new();
        Self::init_with_platform(
            &cc.egui_ctx,
            cc.storage,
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
        storage: Option<&dyn eframe::Storage>,
        db_path: PathBuf,
        startup_paths: Vec<PathBuf>,
        portable_mode: bool,
        ipc_rx: Option<std::sync::mpsc::Receiver<Vec<PathBuf>>>,
    ) -> Self {
        Self::init_with_platform(
            egui_ctx,
            storage,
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
        storage: Option<&dyn eframe::Storage>,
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

        let mut startup_logs = vec!["Kassette initialized.".to_string()];
        let (p, corrupt_ui_state_backup) =
            PersistedUiState::load_from_storage(storage, &mut startup_logs);

        crate::i18n::set_active_locale(p.locale);
        install_fonts(egui_ctx);
        let appearance = AppearanceRuntime::new(egui_ctx, p.theme);
        let mut playback = PlaybackController::new(
            p.replay_gain_mode,
            p.rg_preamp_db,
            p.rg_prevent_clipping,
            p.playback_order,
            p.volume,
            p.muted,
            p.playback_follows_cursor,
            p.cursor_follows_playback,
        );
        playback.skip_query_enabled = p.skip_query_enabled;
        playback.set_skip_query(p.skip_query);
        playback.auto_dj = p.auto_dj;
        audio.send(rb_audio::AudioCommand::SetVolume(playback.effective_volume()));
        p.audio_cfg.send_all(&audio);

        let mpv = crate::mpv::MpvPlayer::try_new(
            egui_ctx.clone(),
            gl_get_proc_address.clone(),
            &p.ytdlp.ytdlp_path,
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
        let watcher = if roots.is_empty() {
            None
        } else {
            match LibraryWatcher::watch(&roots) {
                Ok(w) => Some(w),
                Err(e) => {
                    warn!("Filesystem watcher unavailable: {e}");
                    startup_logs.push(format!("Filesystem watcher unavailable: {e}"));
                    None
                }
            }
        };

        let db_writer = db.clone_writer().expect("db writer started");
        let (art_tx, art_worker_joins) =
            spawn_artwork_workers(db_path.clone(), db_writer.clone(), bg_tx.clone());
        let artwork_cache = RefCell::new(ArtworkCache::new(Some(art_tx)));
        let artist_art_tx = spawn_artist_image_workers(bg_tx.clone());
        let services = ExternalServices::start(
            db_path,
            db_writer,
            bg_tx.clone(),
            p.lastfm,
            p.listenbrainz,
            p.discord_rpc,
            p.acoustid,
            p.discogs,
        );
        let compiled_cols = compile_columns(&p.columns);
        let now = Instant::now();

        let mut app = Self {
            db,
            audio,
            os_media,
            tray,
            window_hidden: false,
            watcher_state: LibraryWatcherState::new(watcher),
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
            text_tool_presets: p.text_tool_presets,
            run_services: p.run_services,
            masstag_scripts: p.masstag_scripts,
            layout_editing_mode: false,
            always_on_top: false,
            playlist_table_id: None,
            tree: p.tree,
            columns: p.columns,
            compiled_cols,
            status_pattern: TitleFormat::compile(
                "[%codec%][ | %bitrate% kbps][ | %samplerate% Hz][ | %channels%]",
            )
            .unwrap(),
            window_title_pattern: TitleFormat::compile(
                "[%artist% - ]$if2(%title%,%filename%)",
            )
            .unwrap(),
            current_window_title: String::new(),
            audio_cfg: p.audio_cfg,
            locale: p.locale,
            appearance,
            artist_art: crate::artist_art::ArtistArtState::new(Some(artist_art_tx)),
            seeking_ms: None,
            last_live_seek: now,
            last_live_seek_ms: 0,
            artwork_cache,
            artwork_follow_selection: false,
            artwork_fullscreen: crate::modals::artwork_fullscreen::ArtworkFullscreenState::new(
                p.theater_layout_mode,
                p.theater_fit_mode,
            ),
            lyrics: LyricsState::new(p.lyrics_backdrop),
            visualizers: VisualizerState::new(p.spectrum_style, p.vu_meter_style),
            video_player: crate::video_player::VideoPlayerState::default(),
            mpv,
            gl_get_proc_address,
            mini_deck: MiniDeckState::default(),
            tag_draft: None,
            modals: ModalState::default(),
            caches: UiCaches::default(),
            radio: RadioState::default(),
            console_log: startup_logs,
            bg_tx,
            bg_rx,
            scanning: false,
            active_bg_jobs: 0,
            job_progress: crate::jobs::TaskProgressTracker::new(egui_ctx.clone()),
            converter_progress: None,
            art_worker_joins,
            services,
            ytdlp: p.ytdlp,
            yt_session: crate::youtube_session::YoutubeSessionState::default(),
            sleep_timer: crate::scheduler::SleepTimerState::default(),
            remote: crate::remote::RemoteRuntime::new(p.http_control),
            ipc_rx,
            corrupt_ui_state_backup,
        };
        app.refresh_autoplaylists();
        app.rebuild_visible_rows();
        if portable_mode {
            app.log("Running in Portable Mode.");
        }
        if !startup_paths.is_empty() {
            app.import_files_with_autoplay(startup_paths, true);
        }
        app
    }

    pub(crate) fn save_persisted_state(&mut self, storage: &mut dyn eframe::Storage) {
        let state = PersistedUiState {
            tree: self.tree.clone(),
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
            skip_query_enabled: self.playback.skip_query_enabled,
            skip_query: self.playback.skip_query.clone(),
            auto_dj: self.playback.auto_dj.clone(),
            group_by_album: self.playlist.group_by_album,
            collapsed_album_groups: self.playlist.collapsed_album_groups.clone(),
            grid_mode: self.browser.grid_mode,
            album_grid_sort: self.browser.album_grid_sort,
            artist_grid_sort: self.browser.artist_grid_sort,
            library_view_mode: self.browser.view_mode,
            spectrum_style: self.visualizers.spectrum_style,
            vu_meter_style: self.visualizers.vu_meter_style,
            lyrics_backdrop: self.lyrics.backdrop,
            theater_layout_mode: self.artwork_fullscreen.layout_mode,
            theater_fit_mode: self.artwork_fullscreen.fit_mode,
            facet_patterns: self.facets.patterns.clone(),
            shortcuts: self.shortcuts.clone(),
            text_tool_presets: self.text_tool_presets.clone(),
            run_services: self.run_services.clone(),
            masstag_scripts: self.masstag_scripts.clone(),
            lastfm: self.services.lastfm.clone(),
            listenbrainz: self.services.listenbrainz.clone(),
            discord_rpc: self.services.discord_rpc.clone(),
            acoustid: self.services.acoustid.clone(),
            discogs: self.services.discogs.clone(),
            ytdlp: self.ytdlp.clone(),
            http_control: self.remote.cfg.clone(),
        };
        state.save_to_storage(storage, &mut self.corrupt_ui_state_backup);
    }
}
