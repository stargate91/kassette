mod abx;
mod actions;
mod album_cards;
mod artwork_cache;
mod audio_config;
mod backdrop;
mod cassette_icon;
mod cell_cache;
mod command_palette;
mod events;
mod facets_state;
mod file_dialogs;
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
mod status_bar;
mod tag_draft;
mod theme;
mod tray;
mod widgets;
mod window_chrome;

pub use panes::PaneKind;
pub use state::ColumnSpec;
pub use theme::{PlayerDockPosition, ThemeConfig, ThemePreset};
pub use cassette_icon::{build_cassette_icon_data, build_cassette_icon_rgba};

use abx::AbxState;
use actions::PendingAction;
use artwork_cache::ArtworkCache;
use audio_config::AudioChainConfig;
use backdrop::BackdropState;
use command_palette::{CommandPaletteState, show_command_palette};
use crossbeam_channel::{Receiver, Sender, unbounded};
use eframe::egui;
use egui::RichText;
use egui_tiles::{TileId, Tiles, Tree};
use file_dialogs::{FileDialogTarget, spawn_import_autoeq, spawn_pick_folder};
use jobs::{BgJobMsg, DbWriteMsg, spawn_playlist_writer};
use media_keys::OsMediaControls;
use menu_bar::draw_custom_titlebar;
use mini_deck::{compute_restored_window_rect, draw_mini_deck};
use modals::{
    AutoplaylistDialog, ConverterDialog, DrReportDialog, FileOpsDialog, MusicBrainzDialog,
    OpenLocationDialog, PreferencesState, RenamePlaylistDialog, handle_modals_and_dialogs,
    show_preferences_window,
};
use panes::insights::ListeningInsights;
use panes::lyrics::LyricsState;
use panes::playlist::HeroBannerCache;
use panes::properties::PropertiesSummaryCache;
use panes::radio::RadioState;
use panes::spectrum::{SpectrumStyle, SpectrumVisualState};
use panes::vumeter::{VuBallistics, VuMeterStyle};
use panes::{RustbarTileBehavior, active_visualizer_panes};
use playback::PlaybackController;
use playback_order::PlaylistSnapshot;
use player_bar::DockTrackMeta;
use playlist_state::PlaylistDisplayRow;
use rb_audio::{AudioEngine, SpectrumAnalyzer};
use rb_core::{PlaybackState, Playlist, PlaylistId, Track, TrackId};
use rb_library::{LibraryDb, LibraryWatcher};
use rb_titlefmt::{QueryExpr, TitleFormat};
use shortcuts::{ShortcutAction, ShortcutCombo, default_shortcuts};
use state::{
    AlbumCard, AlbumSortMode, FacetState, LibraryTreeNode, LibraryViewMode, PersistedUiState,
    TagEditDraft, TrackedSelection, compile_columns,
};
use status_bar::draw_status_bar;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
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
    pub(crate) pending_fs_paths: HashSet<PathBuf>,
    pub(crate) fs_full_rescan_needed: bool,
    pub(crate) suppress_fs_watcher_until: Option<std::time::Instant>,

    pub(crate) tracks: Vec<Arc<Track>>,
    pub(crate) cached_lib_snapshot: Option<Arc<Vec<Arc<Track>>>>,
    pub(crate) track_index: HashMap<TrackId, usize>,
    pub(crate) path_index: HashMap<PathBuf, TrackId>,
    pub(crate) playlists: Vec<Playlist>,
    pub(crate) active_playlist_idx: usize,
    pub(crate) visible_track_ids: Vec<TrackId>,

    pub(crate) selected_rows: TrackedSelection,
    pub(crate) primary_row: Option<usize>,
    pub(crate) selection_anchor: Option<usize>,
    pub(crate) sel_duration_cache: Cell<(u64, u64, u64)>,
    pub(crate) metadata_rev: Cell<u64>,
    pub(crate) stale_autoplaylists: HashSet<PlaylistId>,
    pub(crate) playback: PlaybackController,
    pub(crate) undo_stack: Vec<PlaylistSnapshot>,
    pub(crate) redo_stack: Vec<PlaylistSnapshot>,
    pub(crate) portable_mode: bool,

    pub(crate) sort_col: Option<(usize, bool)>,
    pub(crate) scroll_to_row: Option<(usize, Option<egui::Align>)>,
    pub(crate) dragging_row: Option<usize>,
    pub(crate) dragging_tab: Option<usize>,
    pub(crate) dragging_col: Option<usize>,
    pub(crate) search_query: String,
    pub(crate) cached_search_query: Option<(String, Option<QueryExpr>)>,
    pub(crate) pending_playlist_filter_at: Option<Instant>,
    pub(crate) focus_search_requested: bool,
    pub(crate) album_filter: Option<(String, Option<String>)>,
    pub(crate) library_node_filter: Option<(String, Vec<TrackId>)>,
    pub(crate) library_search_query: String,
    pub(crate) applied_library_search_query: String,
    pub(crate) pending_library_filter_at: Option<Instant>,
    pub(crate) selected_library_key: Option<String>,
    pub(crate) selected_library_track_id: Option<TrackId>,
    pub(crate) os_drop_consumed: bool,
    pub(crate) library_roots: Vec<PathBuf>,
    pub(crate) cached_album_tree: Arc<Vec<LibraryTreeNode>>,
    pub(crate) album_tree_dirty: bool,
    pub(crate) album_tree_building: bool,
    pub(crate) album_tree_gen: u64,
    pub(crate) cached_album_cards: Arc<Vec<AlbumCard>>,
    pub(crate) album_cards_dirty: bool,
    pub(crate) album_cards_building: bool,
    pub(crate) album_cards_gen: u64,
    pub(crate) cached_insights: Arc<ListeningInsights>,
    pub(crate) insights_dirty: bool,
    pub(crate) insights_building: bool,
    pub(crate) insights_gen: u64,
    pub(crate) facets_dirty: bool,
    pub(crate) cached_all_library_ids: Arc<Vec<TrackId>>,
    pub(crate) cached_library_count: usize,
    pub(crate) album_grid_cache: state::AlbumGridCache,
    pub(crate) library_tree_cache: state::LibraryTreeCache,
    pub(crate) album_grid_sort: AlbumSortMode,
    pub(crate) library_view_mode: LibraryViewMode,
    pub(crate) facets: FacetState,
    pub(crate) group_by_album: bool,
    pub(crate) collapsed_album_groups: BTreeSet<String>,
    pub(crate) display_rows: Vec<PlaylistDisplayRow>,
    pub(crate) display_row_offsets: Vec<f32>,
    pub(crate) shortcuts: BTreeMap<ShortcutAction, ShortcutCombo>,
    pub(crate) cell_cache: RefCell<state::CellCache>,
    pub(crate) layout_editing_mode: bool,
    pub(crate) playlist_table_id: Option<egui::Id>,

    pub(crate) tree: Tree<PaneKind>,
    pub(crate) columns: Vec<ColumnSpec>,
    pub(crate) compiled_cols: Vec<Option<TitleFormat>>,
    pub(crate) status_pattern: TitleFormat,
    pub(crate) window_title_pattern: TitleFormat,
    pub(crate) current_window_title: String,

    pub(crate) audio_cfg: AudioChainConfig,
    pub(crate) signal_path_open: bool,
    pub(crate) queue_popover_open: bool,
    pub(crate) theme: ThemeConfig,
    pub(crate) active_tokens: ThemeTokens,
    pub(crate) last_effective_accent: [u8; 3],
    pub(crate) window_icon_accent: Option<[u8; 3]>,
    pub(crate) pending_icon_accent: Option<[u8; 3]>,
    pub(crate) adaptive_accent_rgb: Option<[u8; 3]>,
    pub(crate) backdrop: BackdropState,
    pub(crate) backdrop_rendered: bool,
    pub(crate) seeking_ms: Option<u64>,
    pub(crate) last_live_seek: Instant,
    pub(crate) last_live_seek_ms: u64,

    pub(crate) waveform_cache: HashMap<TrackId, Vec<f32>>,
    pub(crate) waveform_pending: BTreeSet<TrackId>,
    pub(crate) artwork_cache: RefCell<ArtworkCache>,
    pub(crate) artwork_follow_selection: bool,
    pub(crate) artwork_fullscreen: bool,
    pub(crate) artwork_fullscreen_os: bool,
    pub(crate) lyrics: LyricsState,
    pub(crate) spectrum_style: SpectrumStyle,
    pub(crate) spectrum_visual: SpectrumVisualState,
    pub(crate) spectrum_analyzer: SpectrumAnalyzer,
    pub(crate) spectrum_cursor: u64,
    pub(crate) spectrum_scratch: Vec<f32>,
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
    pub(crate) musicbrainz_dlg: MusicBrainzDialog,
    pub(crate) open_location_dlg: OpenLocationDialog,
    pub(crate) dr_report_dlg: DrReportDialog,
    pub(crate) abx_state: AbxState,
    pub(crate) command_palette: CommandPaletteState,
    pub(crate) properties_modal_open: bool,
    pub(crate) properties_modal_ids: Vec<TrackId>,
    pub(crate) status_text_cache: Option<(TrackId, u64, Arc<str>)>,
    pub(crate) dock_meta_cache: Option<Arc<DockTrackMeta>>,
    pub(crate) hero_banner_cache: Option<HeroBannerCache>,
    pub(crate) properties_cache: Option<PropertiesSummaryCache>,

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

    pub(crate) db_writer_tx: Option<Sender<DbWriteMsg>>,
    pub(crate) db_writer_join: Option<JoinHandle<()>>,
    pub(crate) ipc_rx: Option<std::sync::mpsc::Receiver<Vec<PathBuf>>>,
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

        let mut p: PersistedUiState = cc
            .storage
            .and_then(|s| {
                let loaded = eframe::get_value::<PersistedUiState>(s, "kassette_ui_state");
                if loaded.is_none() && s.get_string("kassette_ui_state").is_some() {
                    warn!("Failed to deserialize persisted UI state ('kassette_ui_state'); falling back to defaults");
                }
                loaded
            })
            .unwrap_or_default();

        panes::close_pane_in_tree(&mut p.tree, PaneKind::TrackProperties);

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

        let mut startup_logs = vec!["Kassette initialized.".to_string()];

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

    pub(crate) fn resolved_effective_accent(&self) -> [u8; 3] {
        if self.theme.adaptive_accent
            && let Some(rgb) = self.adaptive_accent_rgb
        {
            return rgb;
        }
        if self.theme.accent_from_background
            && self.theme.background_mode == theme::WorkspaceBackdropMode::CustomImage
            && let Some(rgb) = self.backdrop.background_accent_rgb
        {
            return rgb;
        }
        self.theme.accent_rgb
    }

    /// Opens the standalone Properties / Tag Editor modal for the selected tracks
    /// (without switching tabs in the docked workspace).
    pub(crate) fn open_properties_modal(&mut self, rows_opt: Option<Vec<usize>>) {
        if let Some(rows) = rows_opt
            && !rows.is_empty()
        {
            self.primary_row = rows.first().copied();
            self.selection_anchor = self.primary_row;
            self.selected_rows.replace(rows.into_iter().collect());
            if !self.tag_draft.as_ref().is_some_and(|d| d.dirty) {
                self.tag_draft = None;
            }
        }
        let ids = self.selected_track_ids();
        if ids.is_empty() {
            return;
        }
        self.properties_modal_ids = ids;
        self.properties_modal_open = true;
    }

    pub(crate) fn has_pane(&self, kind: PaneKind) -> bool {
        self.tree
            .tiles
            .iter()
            .any(|(_, tile)| matches!(tile, egui_tiles::Tile::Pane(k) if *k == kind))
    }

    pub(crate) fn is_pane_visible(&self, kind: PaneKind) -> bool {
        self.tree
            .active_tiles()
            .into_iter()
            .any(|tid| matches!(self.tree.tiles.get(tid), Some(egui_tiles::Tile::Pane(k)) if *k == kind))
    }

    pub(crate) fn close_pane_kind(&mut self, kind: PaneKind) -> bool {
        panes::close_pane_in_tree(&mut self.tree, kind)
    }

    pub(crate) fn close_artwork_fullscreen(&mut self, ctx: &egui::Context) {
        self.artwork_fullscreen = false;
        if self.artwork_fullscreen_os {
            self.artwork_fullscreen_os = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        }
    }

    pub(crate) fn toggle_queue_view(&mut self) {
        if self.is_pane_visible(PaneKind::Queue) {
            self.close_pane_kind(PaneKind::Queue);
            self.queue_popover_open = false;
        } else if self.has_pane(PaneKind::Queue) {
            self.focus_or_open_pane(PaneKind::Queue);
        } else {
            self.queue_popover_open = !self.queue_popover_open;
        }
    }
}

impl eframe::App for RustbarApp {
    fn auto_save_interval(&self) -> Duration {
        Duration::from_secs(120)
    }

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
        self.cell_cache.borrow_mut().begin_frame();
        events::poll_external_events(self, &ctx);
        self.poll_bg_jobs(&ctx);
        shortcuts::handle_shortcuts(self, &ctx);

        let playing_track_ref = self.playback.playing_track_id.and_then(|tid| {
            self.track_index
                .get(&tid)
                .and_then(|&idx| self.tracks.get(idx))
                .map(Arc::as_ref)
        });
        self.backdrop.sync(&self.theme, playing_track_ref, &self.bg_tx);

        let effective_accent = self.resolved_effective_accent();
        if effective_accent != self.last_effective_accent {
            self.last_effective_accent = effective_accent;
            self.active_tokens = apply_theme(&ctx, &self.theme, Some(effective_accent));
        }
        if self.window_icon_accent != Some(effective_accent)
            && self.pending_icon_accent != Some(effective_accent)
        {
            self.pending_icon_accent = Some(effective_accent);
            jobs::spawn_build_accent_icons(effective_accent, self.bg_tx.clone());
        }
        let tokens = self.active_tokens;

        let is_playing = self.audio.metrics.state() == PlaybackState::Playing;
        let reactive_active = self.theme.audio_reactive_glow
            || (self.theme.audio_reactive_backdrop
                && self.theme.background_mode != theme::WorkspaceBackdropMode::None);
        let (has_spec, has_vu) = if !self.window_hidden && !self.mini_mode {
            active_visualizer_panes(&self.tree)
        } else {
            (false, false)
        };
        let needs_spectrum = !self.window_hidden && (has_spec || (!self.mini_mode && reactive_active));
        let needs_scope = !self.window_hidden
            && !self.mini_mode
            && has_vu
            && self.vu_meter_style == VuMeterStyle::DigitalAndScope;
        self.audio.metrics.set_spectrum_active(needs_spectrum);
        self.audio.metrics.set_scope_active(needs_scope);
        if needs_spectrum && !self.mini_mode {
            let raw_spec = if is_playing {
                self.audio
                    .metrics
                    .drain_spectrum_samples(&mut self.spectrum_cursor, &mut self.spectrum_scratch);
                if self.spectrum_scratch.is_empty() {
                    self.spectrum_visual.smoothed
                } else {
                    self.spectrum_analyzer.push_mono(
                        &self.spectrum_scratch,
                        self.audio.metrics.output_sample_rate(),
                    )
                }
            } else {
                [0.0; rb_audio::SPECTRUM_BANDS]
            };
            self.spectrum_visual.sync_frame(&raw_spec, Instant::now());
        } else if self.spectrum_visual.bass_energy > 0.0 {
            self.spectrum_visual
                .sync_frame(&[0.0; rb_audio::SPECTRUM_BANDS], Instant::now());
        }
        let bass_glow = if self.theme.audio_reactive_glow {
            self.spectrum_visual.bass_energy
        } else {
            0.0
        };
        let bass_backdrop = if self.theme.audio_reactive_backdrop {
            self.spectrum_visual.bass_energy
        } else {
            0.0
        };

        let border_col = if bass_glow > 0.005 {
            let boost = bass_glow * 0.25;
            let mix = |c: u8| ((c as f32) + (255.0 - c as f32) * boost).round().clamp(0.0, 255.0) as u8;
            let alpha = (75.0 + bass_glow * 155.0).round().clamp(75.0, 230.0) as u8;
            egui::Color32::from_rgba_unmultiplied(
                mix(effective_accent[0]),
                mix(effective_accent[1]),
                mix(effective_accent[2]),
                alpha,
            )
        } else {
            egui::Color32::from_rgba_unmultiplied(
                effective_accent[0],
                effective_accent[1],
                effective_accent[2],
                75,
            )
        };
        handle_window_resize_edges(&ctx, border_col);

        if self.mini_mode {
            self.backdrop_rendered = false;
            draw_mini_deck(self, &ctx, ui, &tokens);
            show_command_palette(self, &ctx, &tokens);
            if !self.window_hidden && self.audio.metrics.state() == PlaybackState::Playing {
                ctx.request_repaint();
            } else if !self.window_hidden && (self.scanning || self.active_bg_jobs > 0) {
                ctx.request_repaint_after(Duration::from_millis(80));
            }
            return;
        }

        let backdrop_rendered = self.backdrop.paint(&ctx, &tokens, bass_backdrop);
        self.backdrop_rendered = backdrop_rendered;

        // Custom borderless titlebar with integrated menus, centered track drag strip & window controls
        draw_custom_titlebar(self, ui, &ctx, &tokens);

        // Bottom Status Bar (outermost footer)
        draw_status_bar(self, ui, &tokens);

        // Modern Player Dock (Bottom or Top based on ThemeConfig::dock_position)
        player_bar::draw_player_dock(self, ui, &tokens);

        // Main Dockable Workspace
        let central_frame = if backdrop_rendered {
            egui::Frame::NONE
        } else {
            egui::Frame::new().fill(tokens.bg_canvas)
        };
        egui::CentralPanel::default()
            .frame(central_frame)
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
                        backdrop_rendered,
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
                            if payload.source_playlist_idx == Some(self.active_playlist_idx)
                                && !self.manual_reorder_allowed()
                            {
                                let reason = if self.sort_col.is_some() {
                                    "Sorted by column — click header again to clear sort"
                                } else if self.group_by_album {
                                    "Grouped by album — ungroup to reorder tracks"
                                } else if !self.search_query.trim().is_empty()
                                    || self.has_library_browse_filter()
                                {
                                    "Filtered view — clear filter to reorder tracks"
                                } else {
                                    "Autoplaylist cannot be manually reordered"
                                };
                                ui.label(
                                    RichText::new(reason)
                                        .small()
                                        .color(tokens.text_muted),
                                );
                            }
                        });
                });
        }

        // Preferences & Tool Modals (read from cached `library_roots`, never hitting SQLite per frame)
        let prev_sort_col = if self.prefs_state.open {
            self.sort_col.and_then(|(idx, asc)| {
                self.columns
                    .get(idx)
                    .map(|c| (c.title.clone(), c.pattern.clone(), asc))
            })
        } else {
            None
        };
        let pref_actions = show_preferences_window(
            &ctx,
            &mut self.prefs_state,
            &mut self.audio_cfg,
            &mut self.playback,
            &mut self.columns,
            &mut self.theme,
            &mut self.shortcuts,
            &self.library_roots,
            &tokens,
        );
        self.audio_cfg.apply_pref_actions(&pref_actions, &self.audio);
        if pref_actions.refresh_devices {
            jobs::spawn_list_output_devices(self.bg_tx.clone());
        }
        if pref_actions.columns_changed {
            self.sort_col = prev_sort_col.and_then(|(t, p, asc)| {
                self.columns
                    .iter()
                    .position(|c| c.title == t && c.pattern == p)
                    .map(|idx| (idx, asc))
            });
            self.compiled_cols = compile_columns(&self.columns);
            self.clear_cell_caches();
            if let Some(tid) = self.playlist_table_id {
                panes::playlist::sync_playlist_table_state(&ctx, tid, &self.columns);
            }
        }
        if pref_actions.theme_changed {
            let eff = self.resolved_effective_accent();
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
        if pref_actions.pick_background_image {
            file_dialogs::spawn_pick_files(
                FileDialogTarget::PickBackgroundImage,
                Some(("Images", &["png", "jpg", "jpeg", "webp"])),
                self.bg_tx.clone(),
            );
        }
        if let Some(r) = pref_actions.remove_root {
            self.library_roots.retain(|root| root != &r);
            for t in &mut self.tracks {
                if t.in_library && !self.library_roots.iter().any(|root| t.path.starts_with(root)) {
                    Arc::make_mut(t).in_library = false;
                }
            }
            if let Some(ref tx) = self.db_writer_tx {
                let _ = tx.send(DbWriteMsg::RemoveLibraryRoot {
                    root: r,
                    remaining_roots: self.library_roots.clone(),
                });
            } else {
                if let Err(e) = self.db.remove_root(&r) {
                    warn!("Failed to remove root {}: {e}", r.display());
                    self.log(format!("DB error removing root {}: {e}", r.display()));
                }
                if let Err(e) = self.db.demote_tracks_outside_roots(&self.library_roots) {
                    warn!("Failed to update library membership after root removal: {e}");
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

        // VSync-paced 60+ FPS when visualizers/animations/scrubbing are active;
        // throttled 20 FPS for static track time / seekbar updates during playback.
        if !self.window_hidden {
            let high_fps_active = has_spec
                || has_vu
                || reactive_active
                || self.seeking_ms.is_some()
                || self.spectrum_visual.bass_energy > 0.002;
            if is_playing && high_fps_active || (!is_playing && self.spectrum_visual.bass_energy > 0.002) {
                ctx.request_repaint();
            } else if is_playing {
                ctx.request_repaint_after(Duration::from_millis(50));
            } else if self.scanning || self.active_bg_jobs > 0 {
                ctx.request_repaint_after(Duration::from_millis(80));
            }
        }
    }
}
