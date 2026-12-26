use crate::{KassetteApp, UiCaches};
use crate::artwork_cache::ArtworkCache;
use crate::backdrop::BackdropState;
use crate::facets_state::FacetState;
use crate::jobs::{
    ScrobbleCmd, send_scrobble_cmd, spawn_artist_image_workers, spawn_artwork_workers,
    spawn_db_writer, spawn_scrobble_worker,
};
use crate::lastfm_ui::LastfmUiStatus;
use crate::library_catalog::LibraryCatalog;
use crate::library_views::{LibraryBrowserState, LibraryViewCaches};
use crate::library_watcher::LibraryWatcherState;
use crate::media_keys::OsMediaControls;
use crate::mini_deck::MiniDeckState;
use crate::modals::ModalState;
use crate::panes::lyrics::LyricsState;
use crate::panes::playlist::compile_columns;
use crate::panes::radio::RadioState;
use crate::playback::PlaybackController;
use crate::playlist_state::PlaylistWorkspace;
use crate::settings::PersistedUiState;
use crate::theme::{apply_theme, install_fonts};
use crate::tray::SystemTray;
use crate::visualizers::VisualizerState;
use crossbeam_channel::unbounded;
use rb_audio::AudioEngine;
use rb_core::{Playlist, PlaylistId};
use rb_library::{LibraryDb, LibraryWatcher};
use rb_services::scrobble::ScrobbleTracker;
use rb_titlefmt::TitleFormat;
use std::cell::RefCell;
use std::path::PathBuf;
use std::time::Instant;
use tracing::{error, warn};

impl Drop for KassetteApp {
    fn drop(&mut self) {
        if let Some(item) = self.scrobble_tracker.on_stop_or_clear(&self.lastfm) {
            send_scrobble_cmd(self.scrobble_tx.as_ref(), ScrobbleCmd::EnqueueAndFlush(item));
        }
        if let Some(done) = self.playback.play_tracker.on_stop_or_clear() {
            self.record_completed_play(done);
        }
        if let Some(ref tx) = self.scrobble_tx {
            let _ = tx.send(ScrobbleCmd::Shutdown);
        }
        self.scrobble_tx.take();
        if let Some(j) = self.scrobble_join.take()
            && j.join().is_err()
        {
            error!("Last.fm scrobble worker thread panicked during shutdown");
        }

        // Shut down artwork workers before joining db_writer so their cloned DbWriter
        // handles are released and the writer channel closes cleanly without deadlocking.
        let _ = self.artwork_cache.borrow_mut().shutdown();
        for j in self.art_worker_joins.drain(..) {
            if j.join().is_err() {
                error!("Artwork worker thread panicked during shutdown");
            }
        }

        self.db_writer.take();
        if let Some(j) = self.db_writer_join.take()
            && j.join().is_err()
        {
            error!("DB writer thread panicked during shutdown");
        }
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

        let mut db = LibraryDb::open(&db_path).expect("failed to open library database");
        let audio = AudioEngine::start().expect("failed to initialize audio engine");

        let mut startup_logs = vec!["Kassette initialized.".to_string()];
        let (p, corrupt_ui_state_backup) =
            PersistedUiState::load_from_storage(storage, &mut startup_logs);

        install_fonts(egui_ctx);
        let active_tokens = apply_theme(egui_ctx, &p.theme, None);
        let last_effective_accent = p.theme.accent_rgb;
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

        let mpv = crate::mpv::MpvPlayer::try_new(
            egui_ctx.clone(),
            gl_get_proc_address.clone(),
            &p.ytdlp.ytdlp_path,
        );
        let tracks = db
            .load_all_tracks()
            .expect("failed to load library tracks from SQLite database");
        let mut playlists = db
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
            match db.save_playlist(&pl) {
                Ok(pid) => pl.id = pid,
                Err(e) => {
                    error!("Failed to persist default playlist: {e}");
                    startup_logs.push(format!("Warning: failed to persist default playlist: {e}"));
                }
            }
            playlists.push(pl);
        }

        let roots = match db.roots() {
            Ok(r) => r,
            Err(e) => {
                warn!("Failed to read library roots: {e}");
                startup_logs.push(format!("Warning: failed to load library roots: {e}"));
                Vec::new()
            }
        };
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

        let (bg_tx, bg_rx) = unbounded();
        let (db_writer, db_writer_join) = spawn_db_writer(db_path.clone(), bg_tx.clone());
        let (art_tx, art_worker_joins) =
            spawn_artwork_workers(db_path.clone(), db_writer.clone(), bg_tx.clone());
        let artwork_cache = RefCell::new(ArtworkCache::new(Some(art_tx)));
        let artist_art_tx = spawn_artist_image_workers(bg_tx.clone());
        let (scrobble_tx, scrobble_join) =
            spawn_scrobble_worker(db_path.clone(), db_writer.clone(), p.lastfm.clone(), bg_tx.clone());
        let compiled_cols = compile_columns(&p.columns);
        let now = Instant::now();

        let mut app = Self {
            db_path,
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
            layout_editing_mode: false,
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
            theme: p.theme,
            active_tokens,
            last_effective_accent,
            accent_transition: crate::color_utils::AccentTransition::new(last_effective_accent),
            window_icon_accent: None,
            pending_icon_accent: None,
            adaptive_accent_rgb: None,
            backdrop: BackdropState::default(),
            artist_art: crate::artist_art::ArtistArtState::new(Some(artist_art_tx)),
            backdrop_rendered: false,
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
            db_writer: Some(db_writer),
            db_writer_join: Some(db_writer_join),
            art_worker_joins,
            lastfm: p.lastfm,
            lastfm_status: LastfmUiStatus::default(),
            acoustid: p.acoustid,
            ytdlp: p.ytdlp,
            resolved_youtube: std::collections::HashMap::new(),
            pending_youtube_play: None,
            pending_download_play: None,
            active_yt_cache_ids: std::collections::HashSet::new(),
            youtube_resolve_gen: 0,
            scrobble_tracker: ScrobbleTracker::default(),
            scrobble_tx: Some(scrobble_tx),
            scrobble_join: Some(scrobble_join),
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
            theme: self.theme.clone(),
            playback_follows_cursor: self.playback.follows_cursor,
            cursor_follows_playback: self.playback.cursor_follows_playback,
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
            lastfm: self.lastfm.clone(),
            acoustid: self.acoustid.clone(),
            ytdlp: self.ytdlp.clone(),
        };
        state.save_to_storage(storage, &mut self.corrupt_ui_state_backup);
    }
}
