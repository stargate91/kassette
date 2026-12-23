use crate::{KassetteApp, UiCaches};
use crate::album_cards::{AlbumSortMode, ArtistSortMode, GridEntityMode};
use crate::artwork_cache::ArtworkCache;
use crate::audio_config::AudioChainConfig;
use crate::backdrop::BackdropState;
use crate::facets_state::{FacetState, default_facet_patterns};
use crate::library_tree::LibraryViewMode;
use crate::library_watcher::LibraryWatcherState;
use crate::jobs::{spawn_artwork_workers, spawn_playlist_writer, spawn_scrobble_worker};
use crate::library_catalog::LibraryCatalog;
use crate::library_views::{LibraryBrowserState, LibraryViewCaches};
use crate::media_keys::OsMediaControls;
use crate::lastfm_ui::LastfmUiStatus;
use crate::mini_deck::MiniDeckState;
use crate::modals::ModalState;
use crate::panes::{PaneKind, default_layout_tree};
use crate::panes::lyrics::LyricsState;
use crate::panes::playlist::{ColumnSpec, compile_columns};
use crate::panes::radio::RadioState;
use crate::playback::PlaybackController;
use crate::playlist_state::PlaylistWorkspace;
use crate::scrobble::ScrobbleTracker;
use crate::shortcuts::{ShortcutAction, ShortcutCombo, default_shortcuts};
use crate::theme::{ThemeConfig, apply_theme, install_fonts};
use crate::tray::SystemTray;
use crate::visualizers::{SpectrumStyle, VisualizerState, VuMeterStyle};
use crossbeam_channel::unbounded;
use egui_tiles::Tree;
use rb_audio::dsp::{
    CrossfeedConfig, DownmixMode, DspKind, EqConfig, ParametricEqConfig, SkipSilenceConfig,
    TrackCrossfadeConfig,
};
use rb_audio::{AudioEngine, DitherMode, OutputMode};
use rb_core::{PlaybackOrder, Playlist, PlaylistId, ReplayGainMode};
use rb_library::{LibraryDb, LibraryWatcher};
use rb_titlefmt::TitleFormat;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::Instant;
use tracing::{error, warn};

#[derive(Serialize, Deserialize)]
struct PersistedUiState {
    tree: Tree<PaneKind>,
    columns: Vec<ColumnSpec>,
    replay_gain_mode: ReplayGainMode,
    rg_preamp_db: f32,
    rg_prevent_clipping: bool,
    playback_order: PlaybackOrder,
    volume: f32,
    muted: bool,
    eq_config: EqConfig,
    parametric_eq: ParametricEqConfig,
    crossfeed: CrossfeedConfig,
    skip_silence: SkipSilenceConfig,
    downmix_mode: DownmixMode,
    dsp_order: Vec<DspKind>,
    limiter_enabled: bool,
    track_crossfade: TrackCrossfadeConfig,
    output_device: Option<String>,
    output_mode: OutputMode,
    #[serde(default)]
    dither_mode: DitherMode,
    theme: ThemeConfig,
    playback_follows_cursor: bool,
    #[serde(default = "default_true")]
    cursor_follows_playback: bool,
    group_by_album: bool,
    collapsed_album_groups: BTreeSet<String>,
    #[serde(default)]
    grid_mode: GridEntityMode,
    album_grid_sort: AlbumSortMode,
    #[serde(default)]
    artist_grid_sort: ArtistSortMode,
    library_view_mode: LibraryViewMode,
    spectrum_style: SpectrumStyle,
    vu_meter_style: VuMeterStyle,
    lyrics_backdrop: bool,
    facet_patterns: Vec<String>,
    #[serde(default)]
    shortcuts: BTreeMap<ShortcutAction, ShortcutCombo>,
    #[serde(default)]
    lastfm: rb_services::lastfm::LastfmConfig,
    #[serde(default)]
    acoustid: rb_services::acoustid::AcoustIdConfig,
}

impl Default for PersistedUiState {
    fn default() -> Self {
        Self {
            tree: default_layout_tree(),
            columns: ColumnSpec::defaults(),
            replay_gain_mode: ReplayGainMode::Track,
            rg_preamp_db: 0.0,
            rg_prevent_clipping: true,
            playback_order: PlaybackOrder::Default,
            volume: 1.0,
            muted: false,
            eq_config: EqConfig::default(),
            parametric_eq: ParametricEqConfig::default(),
            crossfeed: CrossfeedConfig::default(),
            skip_silence: SkipSilenceConfig::default(),
            downmix_mode: DownmixMode::Off,
            dsp_order: default_dsp_order(),
            limiter_enabled: false,
            track_crossfade: TrackCrossfadeConfig::default(),
            output_device: None,
            output_mode: OutputMode::Shared,
            dither_mode: DitherMode::Tpdf,
            theme: ThemeConfig::default(),
            playback_follows_cursor: false,
            cursor_follows_playback: true,
            group_by_album: false,
            collapsed_album_groups: BTreeSet::new(),
            grid_mode: GridEntityMode::Albums,
            album_grid_sort: AlbumSortMode::Artist,
            artist_grid_sort: ArtistSortMode::Name,
            library_view_mode: LibraryViewMode::default(),
            spectrum_style: SpectrumStyle::default(),
            vu_meter_style: VuMeterStyle::default(),
            lyrics_backdrop: true,
            facet_patterns: default_facet_patterns(),
            shortcuts: default_shortcuts(),
            lastfm: rb_services::lastfm::LastfmConfig::default(),
            acoustid: rb_services::acoustid::AcoustIdConfig::default(),
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_dsp_order() -> Vec<DspKind> {
    DspKind::DEFAULT_ORDER.to_vec()
}

impl Drop for KassetteApp {
    fn drop(&mut self) {
        self.scrobble_tracker
            .on_stop_or_clear(&self.lastfm, self.scrobble_tx.as_ref());
        if let Some(done) = self.playback.play_tracker.on_stop_or_clear() {
            self.record_completed_play(done);
        }
        if let Some(ref tx) = self.scrobble_tx {
            let _ = tx.send(crate::jobs::ScrobbleCmd::Shutdown);
        }
        self.scrobble_tx.take();
        if let Some(j) = self.scrobble_join.take()
            && j.join().is_err()
        {
            error!("Last.fm scrobble worker thread panicked during shutdown");
        }

        self.db_writer_tx.take();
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
            p.dither_mode,
        );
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
        audio_cfg.send_all(&audio);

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
        let art_tx = spawn_artwork_workers(db_path.clone(), bg_tx.clone());
        let artwork_cache = RefCell::new(ArtworkCache::new(Some(art_tx)));
        let (db_writer_tx, db_writer_join) =
            spawn_playlist_writer(db_path.clone(), bg_tx.clone());
        let (scrobble_tx, scrobble_join) =
            spawn_scrobble_worker(db_path.clone(), p.lastfm.clone(), bg_tx.clone());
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
            audio_cfg,
            theme: p.theme,
            active_tokens,
            last_effective_accent,
            window_icon_accent: None,
            pending_icon_accent: None,
            adaptive_accent_rgb: None,
            backdrop: BackdropState::default(),
            artist_art: crate::artist_art::ArtistArtState::default(),
            backdrop_rendered: false,
            seeking_ms: None,
            last_live_seek: now,
            last_live_seek_ms: 0,
            artwork_cache,
            artwork_follow_selection: false,
            artwork_fullscreen: crate::modals::artwork_fullscreen::ArtworkFullscreenState::default(),
            lyrics: LyricsState::new(p.lyrics_backdrop),
            visualizers: VisualizerState::new(p.spectrum_style, p.vu_meter_style),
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
            converter_progress: None,
            db_writer_tx: Some(db_writer_tx),
            db_writer_join: Some(db_writer_join),
            lastfm: p.lastfm,
            lastfm_status: LastfmUiStatus::default(),
            acoustid: p.acoustid,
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
            dither_mode: self.audio_cfg.dither_mode,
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
            facet_patterns: self.facets.patterns.clone(),
            shortcuts: self.shortcuts.clone(),
            lastfm: self.lastfm.clone(),
            acoustid: self.acoustid.clone(),
        };
        eframe::set_value(storage, "kassette_ui_state", &state);
    }
}

