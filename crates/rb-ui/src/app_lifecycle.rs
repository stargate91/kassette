use crate::RustbarApp;
use crate::abx::AbxState;
use crate::artwork_cache::ArtworkCache;
use crate::audio_config::AudioChainConfig;
use crate::backdrop::BackdropState;
use crate::command_palette::CommandPaletteState;
use crate::jobs::spawn_playlist_writer;
use crate::media_keys::OsMediaControls;
use crate::modals::{
    AutoplaylistDialog, ConverterDialog, DrReportDialog, FileOpsDialog, MusicBrainzDialog,
    OpenLocationDialog, PreferencesState, RenamePlaylistDialog,
};
use crate::panes::insights::ListeningInsights;
use crate::panes::lyrics::LyricsState;
use crate::panes::radio::RadioState;
use crate::panes::spectrum::SpectrumVisualState;
use crate::panes::vumeter::VuBallistics;
use crate::playback::PlaybackController;
use crate::shortcuts::default_shortcuts;
use crate::state::{self, FacetState, PersistedUiState, TrackedSelection, compile_columns};
use crate::theme::{apply_theme, install_fonts};
use crate::tray::SystemTray;
use crossbeam_channel::unbounded;
use rb_audio::{AudioEngine, SpectrumAnalyzer};
use rb_core::{Playlist, PlaylistId, Track};
use rb_library::{LibraryDb, LibraryWatcher};
use rb_titlefmt::TitleFormat;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use tracing::{error, warn};

impl Drop for RustbarApp {
    fn drop(&mut self) {
        self.db_writer_tx.take();
        if let Some(j) = self.db_writer_join.take()
            && j.join().is_err()
        {
            error!("DB writer thread panicked during shutdown");
        }
    }
}

impl RustbarApp {
    pub fn new(cc: &eframe::CreationContext<'_>, db_path: PathBuf) -> Self {
        Self::new_with_startup(cc, db_path, Vec::new(), false)
    }

    pub fn new_with_startup(
        cc: &eframe::CreationContext<'_>,
        db_path: PathBuf,
        startup_paths: Vec<PathBuf>,
        portable_mode: bool,
    ) -> Self {
        Self::new_with_ipc(cc, db_path, startup_paths, portable_mode, None)
    }

    pub fn new_with_ipc(
        cc: &eframe::CreationContext<'_>,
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

        let mut db = LibraryDb::open(&db_path).expect("failed to open library database");
        let audio = AudioEngine::start().expect("failed to initialize audio engine");
        let os_media = OsMediaControls::new(cc);
        let tray = SystemTray::new();

        let mut startup_logs = vec!["Kassette initialized.".to_string()];
        let mut corrupt_ui_state_backup: Option<String> = None;

        let mut p: PersistedUiState = cc
            .storage
            .and_then(|s| {
                let loaded = eframe::get_value::<PersistedUiState>(s, "kassette_ui_state");
                if loaded.is_none()
                    && let Some(raw) = s.get_string("kassette_ui_state")
                {
                    error!(
                        "Failed to deserialize persisted UI state ('kassette_ui_state'); backing up payload and resetting to defaults"
                    );
                    startup_logs.push(
                        "Warning: persisted UI state could not be parsed; saved backup and reset UI layout/settings to defaults.".to_string(),
                    );
                    corrupt_ui_state_backup = Some(raw);
                }
                loaded
            })
            .unwrap_or_default();

        for (act, combo) in default_shortcuts() {
            p.shortcuts.entry(act).or_insert(combo);
        }

        install_fonts(&cc.egui_ctx);
        let active_tokens = apply_theme(&cc.egui_ctx, &p.theme, None);
        let last_effective_accent = p.theme.accent_rgb;
        let audio_cfg = AudioChainConfig::new(
            p.eq_config,
            p.parametric_eq,
            p.crossfeed,
            p.skip_silence,
            p.downmix_mode,
            p.dsp_order,
            p.limiter_enabled,
            p.track_crossfade,
            p.output_device,
            p.output_mode,
        );
        let playback = PlaybackController::new(
            p.replay_gain_mode,
            p.rg_preamp_db,
            p.rg_prevent_clipping,
            p.playback_order,
            p.volume,
            p.muted,
            p.playback_follows_cursor,
        );
        audio.send(rb_audio::AudioCommand::SetVolume(playback.effective_volume()));
        audio_cfg.send_all(&audio);

        let tracks: Vec<Arc<Track>> = db
            .load_all_tracks()
            .expect("failed to load library tracks from SQLite database")
            .into_iter()
            .map(Arc::new)
            .collect();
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
        let artwork_cache = RefCell::new(ArtworkCache::new(bg_tx.clone()));
        let (db_writer_tx, db_writer_join) =
            spawn_playlist_writer(db_path.clone(), bg_tx.clone());
        let compiled_cols = compile_columns(&p.columns);
        let now = Instant::now();

        let mut app = Self {
            db_path,
            db,
            audio,
            os_media,
            tray,
            window_hidden: false,
            watcher,
            last_fs_event: None,
            pending_fs_paths: HashSet::new(),
            fs_full_rescan_needed: false,
            suppress_fs_watcher_until: None,
            tracks,
            cached_lib_snapshot: None,
            track_index: HashMap::new(),
            path_index: HashMap::new(),
            playlists,
            active_playlist_idx: 0,
            visible_track_ids: Vec::new(),
            selected_rows: TrackedSelection::default(),
            primary_row: None,
            selection_anchor: None,
            sel_duration_cache: Cell::new((0, 0, 0)),
            metadata_rev: Cell::new(1),
            stale_autoplaylists: HashSet::new(),
            playback,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            portable_mode,
            sort_col: None,
            scroll_to_row: None,
            dragging_row: None,
            dragging_tab: None,
            dragging_col: None,
            search_query: String::new(),
            cached_search_query: None,
            pending_playlist_filter_at: None,
            focus_search_requested: false,
            album_filter: None,
            library_node_filter: None,
            library_search_query: String::new(),
            applied_library_search_query: String::new(),
            pending_library_filter_at: None,
            selected_library_key: None,
            selected_library_track_id: None,
            os_drop_consumed: false,
            library_roots: roots,
            cached_album_tree: Arc::new(Vec::new()),
            album_tree_dirty: true,
            album_tree_building: false,
            album_tree_gen: 1,
            cached_album_cards: Arc::new(Vec::new()),
            album_cards_dirty: true,
            album_cards_building: false,
            album_cards_gen: 1,
            cached_insights: Arc::new(ListeningInsights::default()),
            insights_dirty: true,
            insights_building: false,
            insights_gen: 1,
            facets_dirty: true,
            cached_all_library_ids: Arc::new(Vec::new()),
            cached_library_count: 0,
            album_grid_cache: state::AlbumGridCache::default(),
            library_tree_cache: state::LibraryTreeCache::default(),
            album_grid_sort: p.album_grid_sort,
            library_view_mode: p.library_view_mode,
            facets: FacetState::new(p.facet_patterns),
            group_by_album: p.group_by_album,
            collapsed_album_groups: p.collapsed_album_groups,
            display_rows: Vec::new(),
            display_row_offsets: Vec::new(),
            shortcuts: p.shortcuts,
            cell_cache: RefCell::new(state::CellCache::default()),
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
            audio_cfg,
            signal_path_open: false,
            queue_popover_open: false,
            theme: p.theme,
            active_tokens,
            last_effective_accent,
            window_icon_accent: None,
            pending_icon_accent: None,
            adaptive_accent_rgb: None,
            backdrop: BackdropState::default(),
            backdrop_rendered: false,
            seeking_ms: None,
            last_live_seek: now,
            last_live_seek_ms: 0,
            waveform_cache: HashMap::new(),
            waveform_pending: BTreeSet::new(),
            artwork_cache,
            artwork_follow_selection: false,
            artwork_fullscreen: false,
            artwork_fullscreen_os: false,
            artwork_fullscreen_prev_maximized: false,
            lyrics: LyricsState::new(p.lyrics_backdrop),
            spectrum_style: p.spectrum_style,
            spectrum_visual: SpectrumVisualState::default(),
            spectrum_analyzer: SpectrumAnalyzer::new(),
            spectrum_cursor: 0,
            spectrum_scratch: Vec::with_capacity(2048),
            vu_meter_style: p.vu_meter_style,
            vu_ballistics: VuBallistics::default(),
            mini_mode: false,
            normal_window_size: None,
            normal_window_pos: None,
            startup_window_clamped: false,
            reel_angle: 0.0,
            mini_last_frame: None,
            tag_draft: None,
            prefs_state: PreferencesState::default(),
            autoplaylist_dlg: AutoplaylistDialog::default(),
            rename_playlist_dlg: RenamePlaylistDialog::default(),
            file_ops_dlg: FileOpsDialog::default(),
            converter_dlg: ConverterDialog::default(),
            musicbrainz_dlg: MusicBrainzDialog::default(),
            open_location_dlg: OpenLocationDialog::default(),
            dr_report_dlg: DrReportDialog::default(),
            abx_state: AbxState::default(),
            command_palette: CommandPaletteState::default(),
            properties_modal_open: false,
            properties_modal_ids: Vec::new(),
            status_text_cache: None,
            dock_meta_cache: None,
            hero_banner_cache: None,
            properties_cache: None,
            radio: RadioState::default(),
            console_log: startup_logs,
            bg_tx,
            bg_rx,
            scanning: false,
            active_bg_jobs: 0,
            converter_progress: None,
            last_os_media_state: None,
            last_os_media_pos_ms: 0,
            last_os_media_sync: now,
            db_writer_tx: Some(db_writer_tx),
            db_writer_join: Some(db_writer_join),
            ipc_rx,
            corrupt_ui_state_backup,
        };
        app.rebuild_track_index();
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
        if let Some(bak) = self.corrupt_ui_state_backup.take() {
            storage.set_string("kassette_ui_state_corrupt_backup", bak);
        }
        let state = PersistedUiState {
            tree: self.tree.clone(),
            columns: self.columns.clone(),
            replay_gain_mode: self.playback.replay_gain_mode,
            rg_preamp_db: self.playback.rg_preamp_db,
            rg_prevent_clipping: self.playback.rg_prevent_clipping,
            playback_order: self.playback.order,
            volume: self.playback.volume,
            muted: self.playback.muted,
            eq_config: self.audio_cfg.eq_config.clone(),
            parametric_eq: self.audio_cfg.parametric_eq.clone(),
            crossfeed: self.audio_cfg.crossfeed.clone(),
            skip_silence: self.audio_cfg.skip_silence.clone(),
            downmix_mode: self.audio_cfg.downmix_mode,
            dsp_order: self.audio_cfg.dsp_order.clone(),
            limiter_enabled: self.audio_cfg.limiter_enabled,
            track_crossfade: self.audio_cfg.track_crossfade.clone(),
            output_device: self.audio_cfg.output_device.clone(),
            output_mode: self.audio_cfg.output_mode,
            theme: self.theme.clone(),
            playback_follows_cursor: self.playback.follows_cursor,
            group_by_album: self.group_by_album,
            collapsed_album_groups: self.collapsed_album_groups.clone(),
            album_grid_sort: self.album_grid_sort,
            library_view_mode: self.library_view_mode,
            spectrum_style: self.spectrum_style,
            vu_meter_style: self.vu_meter_style,
            lyrics_backdrop: self.lyrics.backdrop,
            facet_patterns: self.facets.patterns.clone(),
            shortcuts: self.shortcuts.clone(),
        };
        eframe::set_value(storage, "kassette_ui_state", &state);
    }
}

