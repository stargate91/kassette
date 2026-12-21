mod abx;
mod actions;
mod artwork_cache;
mod command_palette;
mod events;
mod icons;
mod jobs;
mod library_import;
mod library_tree;
mod lyrics_fetch;
mod media_keys;
mod menu_bar;
mod mini_deck;
mod modals;
mod musicbrainz;
mod panes;
mod playback;
mod playback_order;
mod player_bar;
mod playlist_state;
mod radio;
mod shortcuts;
mod state;
mod tag_draft;
mod theme;
mod tray;
mod widgets;
mod window_chrome;

pub use panes::PaneKind;
pub use state::ColumnSpec;
pub use theme::{PlayerDockPosition, ThemeConfig, ThemePreset};

use abx::AbxState;
use actions::PendingAction;
use artwork_cache::ArtworkCache;
use command_palette::{CommandPaletteState, show_command_palette};
use panes::insights::ListeningInsights;
use crossbeam_channel::{Receiver, Sender, unbounded};
use eframe::egui;
use egui::RichText;
use egui_tiles::{TileId, Tiles, Tree};
use jobs::{BgJobMsg, FileDialogTarget, spawn_import_autoeq, spawn_pick_folder};
use media_keys::OsMediaControls;
use menu_bar::draw_custom_titlebar;
use mini_deck::{compute_restored_window_rect, draw_mini_deck};
use modals::{
    AutoplaylistDialog, ConverterDialog, DrReportDialog, FileOpsDialog, MasstaggerDialog,
    MusicBrainzDialog, OpenLocationDialog, PrefWindowArgs, PreferencesState, RenamePlaylistDialog,
    handle_modals_and_dialogs, show_preferences_window,
};
use panes::lyrics::LyricsState;
use panes::radio::RadioState;
use panes::visuals::{SpectrumStyle, SpectrumVisualState};
use panes::vumeter::{VuBallistics, VuMeterStyle};
use panes::{RustbarTileBehavior, default_layout_tree, has_live_visualizer};
use playback::PlaybackController;
use playback_order::PlaylistSnapshot;
use playlist_state::PlaylistDisplayRow;
use rb_audio::dsp::{
    CrossfeedConfig, DownmixMode, DspKind, EqConfig, ParametricEqConfig, SkipSilenceConfig,
    TrackCrossfadeConfig,
};
use rb_audio::{AudioCommand, AudioEngine, OutputMode, list_output_devices};
use rb_core::{
    PlaybackOrder, PlaybackState, Playlist, PlaylistId, ReplayGainMode, Track, TrackId,
    format_duration_ms,
};
use rb_library::{LibraryDb, LibraryWatcher};
use rb_titlefmt::{StyledSpan, TitleFormat};
use shortcuts::{ShortcutAction, ShortcutCombo, default_shortcuts};
use state::{
    AlbumCard, AlbumSortMode, FacetState, LibraryTreeNode, LibraryViewMode, PersistedUiState,
    TagEditDraft, compile_columns, default_dsp_order, default_facet_patterns,
};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use theme::{ThemeTokens, apply_theme, install_fonts};
use tracing::{error, warn};
use tray::SystemTray;
use window_chrome::handle_window_resize_edges;

pub struct RustbarApp {
    pub(crate) db_path: PathBuf,
    pub(crate) db: LibraryDb,
    pub(crate) audio: AudioEngine,
    pub(crate) os_media: OsMediaControls,
    pub(crate) tray: SystemTray,
    pub(crate) window_hidden: bool,
    pub(crate) watcher: Option<LibraryWatcher>,
    pub(crate) last_fs_event: Option<std::time::Instant>,

    pub(crate) tracks: Vec<Track>,
    pub(crate) track_index: HashMap<TrackId, usize>,
    pub(crate) playlists: Vec<Playlist>,
    pub(crate) active_playlist_idx: usize,
    pub(crate) visible_track_ids: Vec<TrackId>,

    pub(crate) selected_rows: BTreeSet<usize>,
    pub(crate) primary_row: Option<usize>,
    pub(crate) playback: PlaybackController,
    pub(crate) undo_stack: Vec<PlaylistSnapshot>,
    pub(crate) redo_stack: Vec<PlaylistSnapshot>,
    pub(crate) portable_mode: bool,

    pub(crate) sort_col: Option<(usize, bool)>,
    pub(crate) scroll_to_row: Option<usize>,
    pub(crate) dragging_row: Option<usize>,
    pub(crate) dragging_tab: Option<usize>,
    pub(crate) search_query: String,
    pub(crate) focus_search_requested: bool,
    pub(crate) album_filter: Option<(String, Option<String>)>,
    pub(crate) library_node_filter: Option<(String, Vec<TrackId>)>,
    pub(crate) library_search_query: String,
    pub(crate) selected_library_key: Option<String>,
    pub(crate) selected_library_track_id: Option<TrackId>,
    pub(crate) os_drop_consumed: bool,
    pub(crate) library_roots: Vec<PathBuf>,
    pub(crate) cached_album_tree: Arc<Vec<LibraryTreeNode>>,
    pub(crate) cached_album_cards: Arc<Vec<AlbumCard>>,
    pub(crate) cached_insights: Arc<ListeningInsights>,
    pub(crate) album_grid_cache: state::AlbumGridCache,
    pub(crate) album_grid_sort: AlbumSortMode,
    pub(crate) library_view_mode: LibraryViewMode,
    pub(crate) facets: FacetState,
    pub(crate) group_by_album: bool,
    pub(crate) collapsed_album_groups: BTreeSet<String>,
    pub(crate) display_rows: Vec<PlaylistDisplayRow>,
    pub(crate) display_row_offsets: Vec<f32>,
    pub(crate) shortcuts: BTreeMap<ShortcutAction, ShortcutCombo>,
    pub(crate) cell_cache: RefCell<HashMap<TrackId, Arc<Vec<Vec<StyledSpan>>>>>,
    pub(crate) layout_editing_mode: bool,
    pub(crate) playlist_table_id: Option<egui::Id>,

    pub(crate) tree: Tree<PaneKind>,
    pub(crate) columns: Vec<ColumnSpec>,
    pub(crate) compiled_cols: Vec<Option<TitleFormat>>,
    pub(crate) status_pattern: TitleFormat,
    pub(crate) window_title_pattern: TitleFormat,
    pub(crate) current_window_title: String,

    pub(crate) eq_config: EqConfig,
    pub(crate) parametric_eq: ParametricEqConfig,
    pub(crate) crossfeed: CrossfeedConfig,
    pub(crate) skip_silence: SkipSilenceConfig,
    pub(crate) downmix_mode: DownmixMode,
    pub(crate) dsp_order: Vec<DspKind>,
    pub(crate) limiter_enabled: bool,
    pub(crate) track_crossfade: TrackCrossfadeConfig,
    pub(crate) output_device: Option<String>,
    pub(crate) active_output_device: Option<String>,
    pub(crate) output_mode: OutputMode,
    pub(crate) signal_path_open: bool,
    pub(crate) theme: ThemeConfig,
    pub(crate) active_tokens: ThemeTokens,
    pub(crate) last_effective_accent: [u8; 3],
    pub(crate) adaptive_accent_rgb: Option<[u8; 3]>,
    pub(crate) seeking_ms: Option<u64>,
    pub(crate) last_live_seek: Instant,
    pub(crate) last_live_seek_ms: u64,

    pub(crate) waveform_cache: HashMap<TrackId, Vec<f32>>,
    pub(crate) waveform_pending: BTreeSet<TrackId>,
    pub(crate) artwork_cache: RefCell<ArtworkCache>,
    pub(crate) artwork_follow_selection: bool,
    pub(crate) lyrics: LyricsState,
    pub(crate) spectrum_style: SpectrumStyle,
    pub(crate) spectrum_visual: SpectrumVisualState,
    pub(crate) vu_meter_style: VuMeterStyle,
    pub(crate) vu_ballistics: VuBallistics,
    pub(crate) mini_mode: bool,
    pub(crate) normal_window_size: Option<egui::Vec2>,
    pub(crate) normal_window_pos: Option<egui::Pos2>,
    pub(crate) startup_window_clamped: bool,
    pub(crate) reel_angle: f32,
    pub(crate) mini_last_frame: Option<Instant>,
    pub(crate) tag_draft: Option<TagEditDraft>,

    pub(crate) prefs_state: PreferencesState,
    pub(crate) autoplaylist_dlg: AutoplaylistDialog,
    pub(crate) rename_playlist_dlg: RenamePlaylistDialog,
    pub(crate) file_ops_dlg: FileOpsDialog,
    pub(crate) converter_dlg: ConverterDialog,
    pub(crate) masstagger_dlg: MasstaggerDialog,
    pub(crate) musicbrainz_dlg: MusicBrainzDialog,
    pub(crate) open_location_dlg: OpenLocationDialog,
    pub(crate) dr_report_dlg: DrReportDialog,
    pub(crate) abx_state: AbxState,
    pub(crate) command_palette: CommandPaletteState,

    pub(crate) radio: RadioState,

    pub(crate) console_log: Vec<String>,
    pub(crate) bg_tx: Sender<BgJobMsg>,
    pub(crate) bg_rx: Receiver<BgJobMsg>,
    pub(crate) scanning: bool,
    pub(crate) active_bg_jobs: usize,
    pub(crate) converter_progress: Option<(usize, usize)>,

    pub(crate) last_os_media_state: Option<PlaybackState>,
    pub(crate) last_os_media_pos_ms: u64,
    pub(crate) last_os_media_sync: Instant,

    pub(crate) db_writer_tx: Option<Sender<Playlist>>,
    pub(crate) db_writer_join: Option<JoinHandle<()>>,
    pub(crate) ipc_rx: Option<std::sync::mpsc::Receiver<Vec<PathBuf>>>,
}

fn spawn_playlist_writer(
    db_path: PathBuf,
    bg_tx: Sender<BgJobMsg>,
) -> (Sender<Playlist>, JoinHandle<()>) {
    let (tx, rx) = unbounded::<Playlist>();
    let join = std::thread::Builder::new()
        .name("rb-db-writer".into())
        .spawn(move || {
            let mut db = match LibraryDb::open(&db_path) {
                Ok(db) => db,
                Err(e) => {
                    error!("Playlist writer failed to open DB: {e}");
                    let _ = bg_tx.send(BgJobMsg::Warning(format!(
                        "Playlist background writer unavailable: {e}"
                    )));
                    return;
                }
            };
            while let Ok(first) = rx.recv() {
                // Coalesce rapid updates targeting the same playlist ID.
                let mut batch: Vec<Playlist> = vec![first];
                for next in rx.try_iter() {
                    if let Some(pos) = batch.iter().position(|p| p.id == next.id && p.id.0 > 0) {
                        batch[pos] = next;
                    } else {
                        batch.push(next);
                    }
                }
                for pl in batch {
                    if let Err(e) = db.save_playlist(&pl) {
                        error!("Failed to persist playlist '{}': {e}", pl.name);
                        let _ = bg_tx.send(BgJobMsg::Warning(format!(
                            "Failed to save playlist '{}': {e}",
                            pl.name
                        )));
                    }
                }
            }
        })
        .expect("failed to spawn playlist writer thread");
    (tx, join)
}

impl Drop for RustbarApp {
    fn drop(&mut self) {
        self.db_writer_tx.take();
        if let Some(j) = self.db_writer_join.take() {
            let _ = j.join();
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
        let _ = rayon::ThreadPoolBuilder::new()
            .num_threads(bg_threads)
            .build_global();

        let mut db = LibraryDb::open(&db_path).expect("failed to open library database");
        let audio = AudioEngine::start().expect("failed to initialize audio engine");
        let os_media = OsMediaControls::new(cc);
        let tray = SystemTray::new();

        let persisted: Option<PersistedUiState> = cc.storage.and_then(|s| {
            eframe::get_value::<PersistedUiState>(s, "kassette_ui_state")
                .or_else(|| eframe::get_value::<PersistedUiState>(s, "rustbar_ui_state"))
        });

        let (
            tree,
            columns,
            replay_gain_mode,
            rg_preamp_db,
            rg_prevent_clipping,
            playback_order,
            volume,
            muted,
            eq_config,
            parametric_eq,
            crossfeed,
            skip_silence,
            downmix_mode,
            mut dsp_order,
            limiter_enabled,
            track_crossfade,
            output_device,
            output_mode,
            theme,
            playback_follows_cursor,
            group_by_album,
            collapsed_album_groups,
            album_grid_sort,
            library_view_mode,
            spectrum_style,
            vu_meter_style,
            lyrics_backdrop,
            facet_patterns,
            mut shortcuts,
        ) = match persisted {
            Some(p) => (
                p.tree,
                p.columns,
                p.replay_gain_mode,
                p.rg_preamp_db,
                p.rg_prevent_clipping,
                p.playback_order,
                p.volume,
                p.muted,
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
                p.theme,
                p.playback_follows_cursor,
                p.group_by_album,
                p.collapsed_album_groups,
                p.album_grid_sort,
                p.library_view_mode,
                p.spectrum_style,
                p.vu_meter_style,
                p.lyrics_backdrop,
                p.facet_patterns,
                p.shortcuts,
            ),
            None => (
                default_layout_tree(),
                ColumnSpec::defaults(),
                ReplayGainMode::Track,
                0.0,
                true,
                PlaybackOrder::Default,
                1.0,
                false,
                EqConfig::default(),
                ParametricEqConfig::default(),
                CrossfeedConfig::default(),
                SkipSilenceConfig::default(),
                DownmixMode::Off,
                default_dsp_order(),
                false,
                TrackCrossfadeConfig::default(),
                None,
                OutputMode::Shared,
                ThemeConfig::default(),
                false,
                false,
                BTreeSet::new(),
                AlbumSortMode::Artist,
                LibraryViewMode::default(),
                SpectrumStyle::default(),
                VuMeterStyle::default(),
                true,
                default_facet_patterns(),
                default_shortcuts(),
            ),
        };

        DspKind::ensure_complete(&mut dsp_order);

        for (act, combo) in default_shortcuts() {
            shortcuts.entry(act).or_insert(combo);
        }

        install_fonts(&cc.egui_ctx);
        let active_tokens = apply_theme(&cc.egui_ctx, &theme, None);
        let last_effective_accent = theme.accent_rgb;
        audio.send(AudioCommand::SetVolume(if muted { 0.0 } else { volume }));
        audio.send(AudioCommand::SetEq(eq_config.clone()));
        audio.send(AudioCommand::SetParametricEq(parametric_eq.clone()));
        audio.send(AudioCommand::SetCrossfeed(crossfeed.clone()));
        audio.send(AudioCommand::SetSkipSilence(skip_silence.clone()));
        audio.send(AudioCommand::SetDownmix(downmix_mode));
        audio.send(AudioCommand::SetDspOrder(dsp_order.clone()));
        audio.send(AudioCommand::SetLimiter(limiter_enabled));
        audio.send(AudioCommand::SetTrackCrossfade(track_crossfade.clone()));
        if output_device.is_some() || output_mode != OutputMode::Shared {
            audio.send(AudioCommand::SetOutputConfig {
                device: output_device.clone(),
                mode: output_mode,
            });
        }

        let mut startup_logs = vec!["Kassette initialized.".to_string()];

        let tracks = match db.load_all_tracks() {
            Ok(t) => t,
            Err(e) => {
                error!("Failed to load library tracks: {e}");
                startup_logs.push(format!("Warning: failed to load tracks from DB: {e}"));
                Vec::new()
            }
        };
        let mut playlists = match db.load_playlists() {
            Ok(p) => p,
            Err(e) => {
                error!("Failed to load playlists: {e}");
                startup_logs.push(format!("Warning: failed to load playlists from DB: {e}"));
                Vec::new()
            }
        };
        // Migrate away legacy auto-generated "All Library" mirror playlist so the right
        // playlist pane holds exclusively user-editable/custom playlists.
        playlists.retain(|pl| {
            let is_legacy_mirror = pl.name == "All Library" && pl.auto_query.is_none();
            if is_legacy_mirror {
                if pl.id.0 > 0 {
                    let _ = db.delete_playlist(pl.id);
                }
                false
            } else {
                true
            }
        });
        if playlists.is_empty() {
            let mut pl = Playlist {
                id: PlaylistId(0),
                name: "Playlist 1".into(),
                tracks: Vec::new(),
                active_index: None,
                auto_query: None,
            };
            if let Ok(pid) = db.save_playlist(&pl) {
                pl.id = pid;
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
        let compiled_cols = compile_columns(&columns);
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
            tracks,
            track_index: HashMap::new(),
            playlists,
            active_playlist_idx: 0,
            visible_track_ids: Vec::new(),
            selected_rows: BTreeSet::new(),
            primary_row: None,
            playback: PlaybackController::new(
                replay_gain_mode,
                rg_preamp_db,
                rg_prevent_clipping,
                playback_order,
                volume,
                muted,
                playback_follows_cursor,
            ),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            portable_mode,
            sort_col: None,
            scroll_to_row: None,
            dragging_row: None,
            dragging_tab: None,
            search_query: String::new(),
            focus_search_requested: false,
            album_filter: None,
            library_node_filter: None,
            library_search_query: String::new(),
            selected_library_key: None,
            selected_library_track_id: None,
            os_drop_consumed: false,
            library_roots: roots,
            cached_album_tree: Arc::new(Vec::new()),
            cached_album_cards: Arc::new(Vec::new()),
            cached_insights: Arc::new(ListeningInsights::default()),
            album_grid_cache: state::AlbumGridCache::default(),
            album_grid_sort,
            library_view_mode,
            facets: FacetState::new(facet_patterns),
            group_by_album,
            collapsed_album_groups,
            display_rows: Vec::new(),
            display_row_offsets: Vec::new(),
            shortcuts,
            cell_cache: RefCell::new(HashMap::new()),
            layout_editing_mode: false,
            playlist_table_id: None,
            tree,
            columns,
            compiled_cols,
            status_pattern: TitleFormat::compile(
                "[%codec% | ][%bitrate% kbps | ][%samplerate% Hz | ][%channels% | ]%artist% - %title%",
            )
            .unwrap(),
            window_title_pattern: TitleFormat::compile(
                "[%artist% - ]$if2(%title%,%filename%)  [Kassette]",
            )
            .unwrap(),
            current_window_title: String::new(),
            eq_config,
            parametric_eq,
            crossfeed,
            skip_silence,
            downmix_mode,
            dsp_order,
            limiter_enabled,
            track_crossfade,
            output_device,
            active_output_device: None,
            output_mode,
            signal_path_open: false,
            theme,
            active_tokens,
            last_effective_accent,
            adaptive_accent_rgb: None,
            seeking_ms: None,
            last_live_seek: now,
            last_live_seek_ms: 0,
            waveform_cache: HashMap::new(),
            waveform_pending: BTreeSet::new(),
            artwork_cache,
            artwork_follow_selection: false,
            lyrics: LyricsState::new(lyrics_backdrop),
            spectrum_style,
            spectrum_visual: SpectrumVisualState::default(),
            vu_meter_style,
            vu_ballistics: VuBallistics::default(),
            mini_mode: false,
            normal_window_size: None,
            normal_window_pos: None,
            startup_window_clamped: false,
            reel_angle: 0.0,
            mini_last_frame: None,
            tag_draft: None,
            prefs_state: PreferencesState {
                available_devices: list_output_devices(),
                ..Default::default()
            },
            autoplaylist_dlg: AutoplaylistDialog::default(),
            rename_playlist_dlg: RenamePlaylistDialog::default(),
            file_ops_dlg: FileOpsDialog::default(),
            converter_dlg: ConverterDialog::default(),
            masstagger_dlg: MasstaggerDialog::default(),
            musicbrainz_dlg: MusicBrainzDialog::default(),
            open_location_dlg: OpenLocationDialog::default(),
            dr_report_dlg: DrReportDialog::default(),
            abx_state: AbxState::default(),
            command_palette: CommandPaletteState::default(),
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
        };
        app.rebuild_track_index();
        app.refresh_autoplaylists();
        app.rebuild_visible_rows();
        if portable_mode {
            app.log("Running in Portable Mode.");
        }
        if !startup_paths.is_empty() {
            let had_count = app.tracks.len();
            let prev_pl = app.active_playlist_idx;
            app.import_files(startup_paths);
            if (app.tracks.len() > had_count || app.active_playlist_idx != prev_pl)
                && !app.visible_track_ids.is_empty()
            {
                app.play_visible_row(0);
            }
        }
        app
    }

    fn add_pane_to_tree(&mut self, kind: PaneKind) {
        let new_id = self.tree.tiles.insert_pane(kind);
        if let Some(root_id) = self.tree.root {
            if let Some(egui_tiles::Tile::Container(c)) = self.tree.tiles.get_mut(root_id) {
                c.add_child(new_id);
                return;
            }
            let tabs = self.tree.tiles.insert_tab_tile(vec![root_id, new_id]);
            self.tree.root = Some(tabs);
        } else {
            self.tree.root = Some(new_id);
        }
    }

    pub(crate) fn focus_or_open_pane(&mut self, kind: PaneKind) {
        if !self
            .tree
            .make_active(|_, tile| matches!(tile, egui_tiles::Tile::Pane(k) if *k == kind))
        {
            self.add_pane_to_tree(kind);
        }
    }
}

impl eframe::App for RustbarApp {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let state = PersistedUiState {
            tree: self.tree.clone(),
            columns: self.columns.clone(),
            replay_gain_mode: self.playback.replay_gain_mode,
            rg_preamp_db: self.playback.rg_preamp_db,
            rg_prevent_clipping: self.playback.rg_prevent_clipping,
            playback_order: self.playback.order,
            volume: self.playback.volume,
            muted: self.playback.muted,
            eq_config: self.eq_config.clone(),
            parametric_eq: self.parametric_eq.clone(),
            crossfeed: self.crossfeed.clone(),
            skip_silence: self.skip_silence.clone(),
            downmix_mode: self.downmix_mode,
            dsp_order: self.dsp_order.clone(),
            limiter_enabled: self.limiter_enabled,
            track_crossfade: self.track_crossfade.clone(),
            output_device: self.output_device.clone(),
            output_mode: self.output_mode,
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

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.os_drop_consumed = false;
        if !self.startup_window_clamped && !self.mini_mode {
            let (outer, mon, is_max) = ctx.input(|i| {
                (
                    i.viewport().outer_rect,
                    i.viewport().monitor_size,
                    i.viewport().maximized.unwrap_or(false),
                )
            });
            if let (Some(out), Some(mon)) = (outer, mon) {
                self.startup_window_clamped = true;
                if !is_max && (out.right() > mon.x || out.bottom() > mon.y) {
                    let (clamped_size, clamped_pos) = compute_restored_window_rect(
                        Some(out.size()),
                        None,
                        Some(out.min),
                        Some(mon),
                    );
                    if clamped_size != out.size() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(clamped_size));
                    }
                    if let Some(pos) = clamped_pos
                        && pos != out.min
                    {
                        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos));
                    }
                }
            }
        }
        self.artwork_cache.borrow_mut().begin_frame();
        events::poll_external_events(self, &ctx);
        self.poll_bg_jobs(&ctx);
        shortcuts::handle_shortcuts(self, &ctx);

        let effective_accent = if self.theme.adaptive_accent {
            self.adaptive_accent_rgb.unwrap_or(self.theme.accent_rgb)
        } else {
            self.theme.accent_rgb
        };
        if effective_accent != self.last_effective_accent {
            self.last_effective_accent = effective_accent;
            self.active_tokens = apply_theme(&ctx, &self.theme, Some(effective_accent));
        }
        let tokens = self.active_tokens;

        let border_col = egui::Color32::from_rgba_unmultiplied(
            effective_accent[0],
            effective_accent[1],
            effective_accent[2],
            75,
        );
        handle_window_resize_edges(&ctx, border_col);

        let accent = tokens.accent;

        if self.mini_mode {
            draw_mini_deck(self, &ctx, ui, &tokens);
            show_command_palette(self, &ctx, &tokens);
            if !self.window_hidden && self.audio.metrics.state() == PlaybackState::Playing {
                ctx.request_repaint();
            } else if self.scanning || self.active_bg_jobs > 0 {
                ctx.request_repaint_after(Duration::from_millis(80));
            }
            return;
        }

        // Custom borderless titlebar with integrated menus, centered track drag strip & window controls
        draw_custom_titlebar(self, ui, &ctx, &tokens);

        // Bottom Status Bar (outermost footer)
        egui::Panel::bottom("status_bar")
            .frame(
                egui::Frame::new()
                    .fill(tokens.bg_canvas)
                    .stroke(egui::Stroke::new(1.0, tokens.border_subtle))
                    .inner_margin(egui::Margin::symmetric(10, 3)),
            )
            .show(ui, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let sel_count = self.selected_rows.len();
                    let sel_summary = if sel_count > 0 {
                        format!(
                            "Selected: {} ({})",
                            sel_count,
                            format_duration_ms(self.selected_total_duration_ms())
                        )
                    } else {
                        "Selected: 0".into()
                    };
                    let sp = self.audio.metrics.signal_path();
                    let (sp_label, sp_color) = if sp.source_sample_rate == 0 {
                        (format!("Out: {} Hz", sp.output_sample_rate), tokens.text_muted)
                    } else if sp.is_bit_perfect {
                        (format!("Bit-Perfect {} Hz", sp.output_sample_rate), tokens.success)
                    } else if sp.resampling_active {
                        (
                            format!("{} -> {} Hz", sp.source_sample_rate, sp.output_sample_rate),
                            accent,
                        )
                    } else {
                        (format!("{} Hz (DSP)", sp.output_sample_rate), accent)
                    };
                    let sp_resp = ui
                        .horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 3.0;
                            let btn_resp = ui.add(
                                egui::Button::new(RichText::new(sp_label).small().color(sp_color))
                                    .frame(false),
                            );
                            if sp.source_sample_rate > 0 {
                                let (dot_r, _) = ui.allocate_exact_size(
                                    egui::vec2(8.0, 12.0),
                                    egui::Sense::hover(),
                                );
                                icons::paint_icon(
                                    ui.painter(),
                                    dot_r,
                                    icons::IconKind::Dot,
                                    sp_color,
                                );
                            }
                            btn_resp
                        })
                        .inner;
                    if sp_resp
                        .on_hover_text("Inspect active audio signal path")
                        .clicked()
                    {
                        self.signal_path_open = !self.signal_path_open;
                    }
                    ui.separator();
                    ui.label(
                        RichText::new(format!(
                            "Visible: {} | {}",
                            self.visible_track_ids.len(),
                            sel_summary,
                        ))
                        .small()
                        .color(tokens.text_muted),
                    );
                    if self.active_bg_jobs > 0 {
                        ui.separator();
                        let job_label = if let Some((done, total)) = self.converter_progress {
                            format!("Converting {done}/{total}...")
                        } else {
                            format!("Working ({})...", self.active_bg_jobs)
                        };
                        ui.label(RichText::new(job_label).small());
                        ui.spinner();
                    }
                    if !self.playback.queue.is_empty() {
                        ui.separator();
                        ui.label(
                            RichText::new(format!("Queue: {}", self.playback.queue.len()))
                                .small()
                                .color(accent),
                        );
                    }
                    if self.playback.stop_after_current {
                        ui.separator();
                        ui.label(
                            RichText::new("Stop After Current")
                                .small()
                                .color(tokens.warn),
                        );
                    }
                    if self.portable_mode {
                        ui.separator();
                        ui.label(RichText::new("Portable").small().color(tokens.text_muted));
                    }

                    // Fill remaining left space so status text truncates cleanly before colliding
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let status_text = if let Some(tid) = self.playback.playing_track_id
                            && let Some(t) = self.get_track(tid)
                        {
                            self.status_pattern.evaluate(t)
                        } else {
                            "Ready.".into()
                        };
                        let status_resp = ui
                            .add(
                                egui::Label::new(
                                    RichText::new(status_text).small().color(tokens.text_muted),
                                )
                                .truncate()
                                .sense(egui::Sense::click()),
                            )
                            .on_hover_text("Double-click to jump to playing track");
                        if status_resp.double_clicked()
                            && let Some(row) = self.playback.playing_row_idx
                        {
                            self.primary_row = Some(row);
                            self.selected_rows.clear();
                            self.selected_rows.insert(row);
                            self.scroll_to_row = Some(row);
                        }
                    });
                });
            });

        // Modern Player Dock (Bottom or Top based on ThemeConfig::dock_position)
        player_bar::draw_player_dock(self, ui, &tokens);

        // Main Dockable Workspace
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(tokens.bg_canvas))
            .show(ui, |ui| {
                let mut tree = std::mem::replace(
                    &mut self.tree,
                    Tree::new(egui::Id::unique("empty"), TileId::from_u64(0), Tiles::default()),
                );
                let mut action = PendingAction::default();
                {
                    let mut behavior = RustbarTileBehavior {
                        app: self,
                        action: &mut action,
                        tokens,
                    };
                    tree.ui(&mut behavior, ui);
                }
                self.tree = tree;
                action.apply(self, &ctx);
            });

        if !self.os_drop_consumed {
            let dropped: Vec<PathBuf> = ctx.input(|i| {
                i.raw
                    .dropped_files
                    .iter()
                    .map(|f| f.path().to_path_buf())
                    .collect()
            });
            if !dropped.is_empty() {
                self.import_files(dropped);
            }
        }

        if let Some(payload) = egui::DragAndDrop::payload::<panes::DragTracksPayload>(&ctx)
            && let Some(pos) = ctx.pointer_latest_pos()
        {
            egui::Area::new(egui::Id::unique("kassette_dnd_preview"))
                .fixed_pos(pos + egui::vec2(12.0, 12.0))
                .constrain_to(ctx.content_rect().shrink(4.0))
                .interactable(false)
                .order(egui::Order::Tooltip)
                .show(&ctx, |ui| {
                    egui::Frame::new()
                        .fill(tokens.bg_elevated)
                        .stroke(egui::Stroke::new(1.2, tokens.accent))
                        .corner_radius(5.0)
                        .inner_margin(egui::Margin::symmetric(8, 4))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(format!(
                                    "+ {} ({} track(s))",
                                    payload.label,
                                    payload.track_ids.len()
                                ))
                                .small()
                                .strong()
                                .color(tokens.accent),
                            );
                        });
                });
        }

        // Preferences & Tool Modals (read from cached `library_roots`, never hitting SQLite per frame)
        let pref_actions = show_preferences_window(
            &ctx,
            &mut self.prefs_state,
            PrefWindowArgs {
                selected_device: &mut self.output_device,
                output_mode: &mut self.output_mode,
                replay_gain_mode: &mut self.playback.replay_gain_mode,
                rg_preamp_db: &mut self.playback.rg_preamp_db,
                rg_prevent_clipping: &mut self.playback.rg_prevent_clipping,
                playback_order: &mut self.playback.order,
                eq_config: &mut self.eq_config,
                peq_config: &mut self.parametric_eq,
                crossfeed: &mut self.crossfeed,
                skip_silence: &mut self.skip_silence,
                downmix_mode: &mut self.downmix_mode,
                dsp_order: &mut self.dsp_order,
                limiter_enabled: &mut self.limiter_enabled,
                track_crossfade: &mut self.track_crossfade,
                columns: &mut self.columns,
                theme: &mut self.theme,
                shortcuts: &mut self.shortcuts,
                roots: &self.library_roots,
            },
            &tokens,
        );
        if let Some((dev_opt, mode)) = pref_actions.set_output_config {
            self.audio.send(AudioCommand::SetOutputConfig {
                device: dev_opt,
                mode,
            });
        }
        if pref_actions.eq_changed {
            self.audio.send(AudioCommand::SetEq(self.eq_config.clone()));
        }
        if pref_actions.peq_changed {
            self.audio
                .send(AudioCommand::SetParametricEq(self.parametric_eq.clone()));
        }
        if pref_actions.crossfeed_changed {
            self.audio
                .send(AudioCommand::SetCrossfeed(self.crossfeed.clone()));
        }
        if pref_actions.skip_silence_changed {
            self.audio
                .send(AudioCommand::SetSkipSilence(self.skip_silence.clone()));
        }
        if pref_actions.downmix_changed {
            self.audio
                .send(AudioCommand::SetDownmix(self.downmix_mode));
        }
        if pref_actions.dsp_order_changed {
            self.audio
                .send(AudioCommand::SetDspOrder(self.dsp_order.clone()));
        }
        if pref_actions.limiter_changed {
            self.audio
                .send(AudioCommand::SetLimiter(self.limiter_enabled));
        }
        if pref_actions.track_crossfade_changed {
            self.audio
                .send(AudioCommand::SetTrackCrossfade(self.track_crossfade.clone()));
        }
        if pref_actions.columns_changed {
            self.compiled_cols = compile_columns(&self.columns);
            self.cell_cache.borrow_mut().clear();
            if let Some(tid) = self.playlist_table_id {
                egui_table::TableState::reset(&ctx, tid);
            }
        }
        if pref_actions.theme_changed {
            let eff = if self.theme.adaptive_accent {
                self.adaptive_accent_rgb.unwrap_or(self.theme.accent_rgb)
            } else {
                self.theme.accent_rgb
            };
            self.last_effective_accent = eff;
            self.active_tokens = apply_theme(&ctx, &self.theme, Some(eff));
            self.rebuild_display_rows();
        }
        if pref_actions.import_autoeq {
            spawn_import_autoeq(self.bg_tx.clone());
        }
        if pref_actions.pick_add_root {
            spawn_pick_folder(FileDialogTarget::AddLibraryRoot, self.bg_tx.clone());
        }
        if let Some(r) = pref_actions.remove_root {
            if let Err(e) = self.db.remove_root(&r) {
                warn!("Failed to remove root {}: {e}", r.display());
                self.log(format!("DB error removing root {}: {e}", r.display()));
            }
            self.library_roots = self.db.roots().unwrap_or_else(|e| {
                warn!("Failed to reload roots: {e}");
                self.library_roots.clone()
            });
            if let Err(e) = self.db.demote_tracks_outside_roots(&self.library_roots) {
                warn!("Failed to update library membership after root removal: {e}");
            }
            for t in &mut self.tracks {
                if t.in_library && !self.library_roots.iter().any(|root| t.path.starts_with(root)) {
                    t.in_library = false;
                }
            }
            self.rebuild_track_index();
            self.refresh_autoplaylists();
            self.rebuild_visible_rows();
        }
        if pref_actions.rescan_now {
            self.trigger_rescan(Vec::new());
        }

        handle_modals_and_dialogs(self, &ctx, &tokens);

        // Adaptive vsync FPS when visualizers/scrubbing are active; lightweight 10 Hz for time/lyrics otherwise.
        if !self.window_hidden && self.audio.metrics.state() == PlaybackState::Playing {
            if has_live_visualizer(&self.tree) || self.seeking_ms.is_some() {
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        } else if self.scanning || self.active_bg_jobs > 0 {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }
}
