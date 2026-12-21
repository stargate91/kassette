mod abx;
mod artwork_cache;
mod command_palette;
mod extra_panes;
mod icons;
mod jobs;
mod lyrics_fetch;
mod media_keys;
mod mini_deck;
mod modals;
mod musicbrainz;
mod panes;
mod player_bar;
mod radio;
mod shortcuts;
mod state;
mod theme;
mod tray;
mod widgets;

pub use panes::PaneKind;
pub use state::ColumnSpec;
pub use theme::{PlayerDockPosition, ThemeConfig, ThemePreset};

use abx::{AbxAction, AbxState, show_abx_window};
use artwork_cache::ArtworkCache;
use command_palette::{CommandPaletteState, show_command_palette};
use crossbeam_channel::{Receiver, Sender, unbounded};
use eframe::egui;
use egui::RichText;
use egui_tiles::{TileId, Tiles, Tree};
use extra_panes::{LyricLine, VuBallistics, VuMeterStyle};
use jobs::BgJobMsg;
use media_keys::OsMediaControls;
use mini_deck::{compute_restored_window_rect, draw_mini_deck, toggle_mini_mode};
use modals::{
    AutoplaylistDialog, ConverterDialog, DrReportDialog, FileOpsDialog, MasstaggerAction,
    MasstaggerDialog, MbDialogAction, MusicBrainzDialog, OpenLocationDialog, PrefWindowArgs,
    PreferencesState, RenamePlaylistDialog, show_autoplaylist_dialog, show_converter_dialog,
    show_dr_report_dialog, show_file_ops_dialog, show_masstagger_dialog, show_musicbrainz_dialog,
    show_open_location_dialog, show_preferences_window, show_rename_playlist_dialog,
};
use panes::{
    PendingAction, RustbarTileBehavior, default_layout_tree, has_live_visualizer,
    preset_compact_tree, preset_cover_grid_tree, preset_facets_lyrics_tree,
};
use panes::visuals::{SpectrumStyle, SpectrumVisualState};
use theme::{ThemeTokens, apply_theme, install_fonts};
use rayon::prelude::*;
use rb_audio::dsp::{
    CrossfeedConfig, DownmixMode, DspKind, EqConfig, ParametricEqConfig, SkipSilenceConfig,
    TrackCrossfadeConfig,
};
use rb_audio::{AudioCommand, AudioEngine, OutputMode, list_output_devices};
use rb_core::{
    PlaybackOrder, PlaybackState, Playlist, PlaylistId, ReplayGainMode, Track, TrackId,
    format_duration_ms,
};
use rb_library::masstagger::apply_guessed_tags;
use rb_library::ops::{
    convert_track_range, embed_album_art, move_track_file, preview_target_path, write_track_tags,
};
use rb_library::{LibraryDb, LibraryWatcher};
use rb_titlefmt::{StyledSpan, TitleFormat};
use shortcuts::{ShortcutAction, ShortcutCombo, default_shortcuts};
use state::{
    AlbumCard, AlbumSortMode, FacetState, LibraryTreeNode, LibraryViewMode, PersistedUiState,
    PlaylistDisplayRow, PlaylistSnapshot, TagEditDraft, compile_columns, default_dsp_order,
    default_facet_patterns,
};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tracing::{error, warn};
use tray::SystemTray;
use widgets::{
    draw_brand_badge, draw_signal_path_popover, draw_titlebar_drag_strip, draw_window_controls,
    handle_window_resize_edges,
};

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
    pub(crate) playing_track_id: Option<TrackId>,
    pub(crate) playing_row_idx: Option<usize>,
    pub(crate) abx_playback_active: bool,
    pub(crate) play_history: Vec<TrackId>,
    pub(crate) playback_queue: Vec<TrackId>,
    pub(crate) queued_next_from_queue: Option<TrackId>,
    pub(crate) stop_after_current: bool,
    pub(crate) playback_follows_cursor: bool,
    pub(crate) random_seed: u64,
    pub(crate) shuffle_order: Vec<usize>,
    pub(crate) shuffle_cursor: usize,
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
    pub(crate) os_drop_consumed: bool,
    pub(crate) library_roots: Vec<PathBuf>,
    pub(crate) cached_album_tree: Arc<Vec<LibraryTreeNode>>,
    pub(crate) cached_album_cards: Arc<Vec<AlbumCard>>,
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

    pub(crate) replay_gain_mode: ReplayGainMode,
    pub(crate) rg_preamp_db: f32,
    pub(crate) rg_prevent_clipping: bool,
    pub(crate) playback_order: PlaybackOrder,
    pub(crate) volume: f32,
    pub(crate) muted: bool,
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
    pub(crate) lyrics_track_id: Option<TrackId>,
    pub(crate) lyrics_lines: Vec<LyricLine>,
    pub(crate) lyrics_is_synced: bool,
    pub(crate) lyrics_follow_selection: bool,
    pub(crate) lyrics_backdrop: bool,
    pub(crate) lyrics_fetching: Option<TrackId>,
    pub(crate) lyrics_last_scrolled: Option<usize>,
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

    pub(crate) radio_query: String,
    pub(crate) radio_tag: String,
    pub(crate) radio_stations: Vec<radio::RadioStation>,
    pub(crate) radio_searching: bool,
    pub(crate) radio_error: Option<String>,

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

        let db = LibraryDb::open(&db_path).expect("failed to open library database");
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
        if playlists.is_empty() {
            playlists.push(Playlist {
                id: PlaylistId(0),
                name: "All Library".into(),
                tracks: tracks.iter().map(|t| t.id).collect(),
                active_index: None,
                auto_query: None,
            });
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
            playing_track_id: None,
            playing_row_idx: None,
            abx_playback_active: false,
            play_history: Vec::new(),
            playback_queue: Vec::new(),
            queued_next_from_queue: None,
            stop_after_current: false,
            playback_follows_cursor,
            random_seed: 0x9e37_79b9_7f4a_7c15,
            shuffle_order: Vec::new(),
            shuffle_cursor: 0,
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
            os_drop_consumed: false,
            library_roots: roots,
            cached_album_tree: Arc::new(Vec::new()),
            cached_album_cards: Arc::new(Vec::new()),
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
            lyrics_track_id: None,
            lyrics_lines: Vec::new(),
            lyrics_is_synced: false,
            lyrics_follow_selection: false,
            lyrics_backdrop,
            lyrics_fetching: None,
            lyrics_last_scrolled: None,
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
            radio_query: String::new(),
            radio_tag: String::new(),
            radio_stations: Vec::new(),
            radio_searching: false,
            radio_error: None,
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
            replay_gain_mode: self.replay_gain_mode,
            rg_preamp_db: self.rg_preamp_db,
            rg_prevent_clipping: self.rg_prevent_clipping,
            playback_order: self.playback_order,
            volume: self.volume,
            muted: self.muted,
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
            playback_follows_cursor: self.playback_follows_cursor,
            group_by_album: self.group_by_album,
            collapsed_album_groups: self.collapsed_album_groups.clone(),
            album_grid_sort: self.album_grid_sort,
            library_view_mode: self.library_view_mode,
            spectrum_style: self.spectrum_style,
            vu_meter_style: self.vu_meter_style,
            lyrics_backdrop: self.lyrics_backdrop,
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
        self.poll_events(&ctx);
        self.handle_shortcuts(&ctx);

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
        let titlebar_bg = tokens.bg_header;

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
        egui::Panel::top("custom_titlebar")
            .frame(
                egui::Frame::new()
                    .fill(titlebar_bg)
                    .stroke(egui::Stroke::new(1.0, tokens.border_subtle))
                    .inner_margin(egui::Margin::symmetric(8, 4)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    draw_brand_badge(ui, accent);
                    ui.strong("Kassette");
                    ui.add_space(4.0);

                    // Draw menu buttons inside a compact horizontal scope without MenuBar::ui(),
                    // which otherwise steals full remaining width in egui 0.38 and pushes
                    // right-aligned window controls + drag strip off-screen.
                    ui.horizontal(|ui| {
                        ui.visuals_mut().button_frame = false;
                        ui.menu_button("File", |ui| {
                            if ui.button("Open Audio Files...").clicked() {
                                ui.close();
                                if let Some(files) = rfd::FileDialog::new().pick_files() {
                                    self.import_files(files);
                                }
                            }
                            if ui.button("Open Location (Radio / URL)...").clicked() {
                                ui.close();
                                self.open_location_dlg.open = true;
                            }
                            if ui.button("Add Music Folder...").clicked() {
                                ui.close();
                                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                                    self.trigger_rescan(vec![folder]);
                                }
                            }
                            if ui.button("Rescan Library").clicked() {
                                ui.close();
                                self.trigger_rescan(Vec::new());
                            }
                            ui.separator();
                            if ui.button("New Playlist").clicked() {
                                ui.close();
                                self.create_manual_playlist();
                            }
                            if ui.button("New Autoplaylist...").clicked() {
                                ui.close();
                                self.autoplaylist_dlg.editing_playlist_idx = None;
                                self.autoplaylist_dlg.name.clear();
                                self.autoplaylist_dlg.query.clear();
                                self.autoplaylist_dlg.open = true;
                            }
                            if ui.button("Import Playlist (M3U/PLS)...").clicked() {
                                ui.close();
                                if let Some(files) = rfd::FileDialog::new()
                                    .add_filter("Playlists", &["m3u8", "m3u", "pls"])
                                    .pick_files()
                                {
                                    self.import_files(files);
                                }
                            }
                            if ui.button("Export Active Playlist...").clicked() {
                                ui.close();
                                let default_name = self
                                    .playlists
                                    .get(self.active_playlist_idx)
                                    .map(|p| format!("{}.m3u8", p.name))
                                    .unwrap_or_else(|| "playlist.m3u8".into());
                                if let Some(dest) = rfd::FileDialog::new()
                                    .set_file_name(&default_name)
                                    .add_filter("M3U8 Playlist", &["m3u8"])
                                    .add_filter("PLS Playlist", &["pls"])
                                    .save_file()
                                {
                                    let visible: Vec<Track> = self
                                        .visible_track_ids
                                        .iter()
                                        .filter_map(|tid| self.get_track(*tid).cloned())
                                        .collect();
                                    let is_pls = dest
                                        .extension()
                                        .and_then(|e| e.to_str())
                                        .is_some_and(|e| e.eq_ignore_ascii_case("pls"));
                                    let res = if is_pls {
                                        rb_library::m3u::export_pls(&dest, &visible)
                                    } else {
                                        rb_library::m3u::export_m3u8(&dest, &visible)
                                    };
                                    match res {
                                        Ok(()) => self.log(format!("Saved playlist to {}", dest.display())),
                                        Err(e) => {
                                            warn!("Failed to export playlist: {e}");
                                            self.log(format!("Playlist export error: {e}"));
                                        }
                                    }
                                }
                            }
                            ui.separator();
                            if ui.button("Preferences...").clicked() {
                                ui.close();
                                self.prefs_state.open = true;
                            }
                        });

                        ui.menu_button("Playback", |ui| {
                            ui.label("Order:");
                            for ord in PlaybackOrder::ALL {
                                if ui.radio_value(&mut self.playback_order, ord, ord.label()).clicked() {
                                    self.rebuild_shuffle_deck();
                                    self.queue_next_track();
                                }
                            }
                            ui.separator();
                            if ui
                                .checkbox(&mut self.stop_after_current, "Stop After Current")
                                .changed()
                            {
                                self.queue_next_track();
                            }
                            if ui
                                .checkbox(&mut self.playback_follows_cursor, "Playback Follows Cursor")
                                .changed()
                            {
                                self.queue_next_track();
                            }
                            if ui
                                .add_enabled(
                                    !self.playback_queue.is_empty(),
                                    egui::Button::new(format!(
                                        "Flush Playback Queue ({})",
                                        self.playback_queue.len()
                                    )),
                                )
                                .clicked()
                            {
                                self.flush_queue();
                                ui.close();
                            }
                            ui.separator();
                            ui.label("ReplayGain:");
                            for (mode, label) in [
                                (ReplayGainMode::Off, "None"),
                                (ReplayGainMode::Track, "Track"),
                                (ReplayGainMode::Album, "Album"),
                            ] {
                                ui.radio_value(&mut self.replay_gain_mode, mode, label);
                            }
                        });

                        ui.menu_button("View", |ui| {
                            ui.checkbox(&mut self.layout_editing_mode, "Layout Editing Mode");
                            ui.menu_button("Add Pane", |ui| {
                                for (kind, label) in [
                                    (PaneKind::AlbumGrid, "Album Grid (Covers)"),
                                    (PaneKind::Queue, "Playback Queue"),
                                    (PaneKind::Facets, "Facets Browser"),
                                    (PaneKind::Lyrics, "Lyrics"),
                                    (PaneKind::VuMeter, "Meters & Scope"),
                                    (PaneKind::AlbumList, "Album List"),
                                    (PaneKind::PlaylistView, "Playlist"),
                                    (PaneKind::TrackProperties, "Properties"),
                                    (PaneKind::Artwork, "Artwork"),
                                    (PaneKind::Spectrum, "Spectrum"),
                                    (PaneKind::Console, "Console"),
                                    (PaneKind::RadioBrowser, "Radio Browser"),
                                    (PaneKind::Insights, "Listening Insights"),
                                ] {
                                    if ui.button(label).clicked() {
                                        self.add_pane_to_tree(kind);
                                        ui.close();
                                    }
                                }
                            });
                            ui.menu_button("Layout Presets", |ui| {
                                if ui.button("Default Split").clicked() {
                                    self.tree = default_layout_tree();
                                    ui.close();
                                }
                                if ui.button("Modern Cover Grid").clicked() {
                                    self.tree = preset_cover_grid_tree();
                                    ui.close();
                                }
                                if ui.button("Facets + Lyrics Power Layout").clicked() {
                                    self.tree = preset_facets_lyrics_tree();
                                    ui.close();
                                }
                                if ui.button("Compact Player").clicked() {
                                    self.tree = preset_compact_tree();
                                    ui.close();
                                }
                            });
                            if ui.button("Jump to Playing Track (Ctrl+J)").clicked() {
                                if let Some(row) = self.playing_row_idx {
                                    self.primary_row = Some(row);
                                    self.selected_rows.clear();
                                    self.selected_rows.insert(row);
                                    self.scroll_to_row = Some(row);
                                }
                                ui.close();
                            }
                            if ui.button("Mini-Deck Mode").clicked() {
                                toggle_mini_mode(self, &ctx);
                                ui.close();
                            }
                            if ui.button("Hide to System Tray").clicked() {
                                self.window_hidden = true;
                                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                                ui.close();
                            }
                            if ui.button("Reset Default Layout").clicked() {
                                self.tree = default_layout_tree();
                                ui.close();
                            }
                            ui.separator();
                            if ui.button("Command Palette (Ctrl+K)").clicked() {
                                self.command_palette.toggle();
                                ui.close();
                            }
                            if ui.button("ABX Blind Comparator...").clicked() {
                                let sel = self.selected_tracks();
                                if sel.len() >= 2 {
                                    self.abx_state
                                        .open_with_tracks(sel[0].clone(), sel[1].clone());
                                } else {
                                    self.abx_state.open = true;
                                }
                                ui.close();
                            }
                            if ui.button("Equalizer / Preferences...").clicked() {
                                self.prefs_state.tab = modals::PrefTab::Equalizer;
                                self.prefs_state.open = true;
                                ui.close();
                            }
                        });
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        draw_window_controls(ui);
                        if ui
                            .small_button("Mini")
                            .on_hover_text("Switch to Kassette Mini-Deck Mode")
                            .clicked()
                        {
                            toggle_mini_mode(self, &ctx);
                        }
                        ui.separator();
                        if self.scanning {
                            ui.label("Scanning...");
                            ui.spinner();
                        } else {
                            ui.label(
                                RichText::new(format!("{} tracks", self.tracks.len()))
                                    .small()
                                    .weak(),
                            );
                        }
                        let title_str = if self.audio.metrics.state() == PlaybackState::Stopped {
                            ""
                        } else {
                            self.current_window_title.as_str()
                        };
                        draw_titlebar_drag_strip(ui, title_str);
                    });
                });
            });

        // Bottom Status Bar (outermost footer)
        egui::Panel::bottom("status_bar")
            .frame(
                egui::Frame::new()
                    .fill(tokens.bg_canvas)
                    .stroke(egui::Stroke::new(1.0, tokens.border_subtle))
                    .inner_margin(egui::Margin::symmetric(10, 3)),
            )
            .show(ui, |ui| {
            ui.horizontal(|ui| {
                let status_text = if let Some(tid) = self.playing_track_id
                    && let Some(t) = self.get_track(tid)
                {
                    self.status_pattern.evaluate(t)
                } else {
                    "Ready.".into()
                };
                let status_resp = ui
                    .add(egui::Label::new(RichText::new(status_text).small().color(tokens.text_muted)).sense(egui::Sense::click()))
                    .on_hover_text("Double-click to jump to playing track");
                if status_resp.double_clicked()
                    && let Some(row) = self.playing_row_idx
                {
                    self.primary_row = Some(row);
                    self.selected_rows.clear();
                    self.selected_rows.insert(row);
                    self.scroll_to_row = Some(row);
                }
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
                    let sp_label = if sp.source_sample_rate == 0 {
                        format!("Out: {} Hz", sp.output_sample_rate)
                    } else if sp.is_bit_perfect {
                        format!("● Bit-Perfect {} Hz", sp.output_sample_rate)
                    } else if sp.resampling_active {
                        format!("● {} -> {} Hz", sp.source_sample_rate, sp.output_sample_rate)
                    } else {
                        format!("● {} Hz (DSP)", sp.output_sample_rate)
                    };
                    let sp_color = if sp.is_bit_perfect {
                        egui::Color32::from_rgb(76, 195, 118)
                    } else if sp.source_sample_rate > 0 {
                        accent
                    } else {
                        tokens.text_muted
                    };
                    if ui
                        .add(
                            egui::Button::new(RichText::new(sp_label).small().color(sp_color))
                                .frame(false),
                        )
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
                    if !self.playback_queue.is_empty() {
                        ui.separator();
                        ui.label(
                            RichText::new(format!("Queue: {}", self.playback_queue.len()))
                                .small()
                                .color(accent),
                        );
                    }
                    if self.stop_after_current {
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
                replay_gain_mode: &mut self.replay_gain_mode,
                rg_preamp_db: &mut self.rg_preamp_db,
                rg_prevent_clipping: &mut self.rg_prevent_clipping,
                playback_order: &mut self.playback_order,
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
        if let Some(r) = pref_actions.add_root {
            self.trigger_rescan(vec![r]);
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
        }
        if pref_actions.rescan_now {
            self.trigger_rescan(Vec::new());
        }

        if let Some((edit_idx, name, query)) =
            show_autoplaylist_dialog(&ctx, &mut self.autoplaylist_dlg, &self.tracks)
        {
            if let Some(idx) = edit_idx
                && let Some(pl) = self.playlists.get_mut(idx)
            {
                pl.name = name;
                pl.auto_query = Some(query);
                self.save_playlist_persist(idx);
                self.active_playlist_idx = idx;
            } else {
                let mut pl = Playlist {
                    id: PlaylistId(0),
                    name,
                    tracks: Vec::new(),
                    active_index: None,
                    auto_query: Some(query),
                };
                if let Ok(pid) = self.db.save_playlist(&pl) {
                    pl.id = pid;
                }
                self.playlists.push(pl);
                self.active_playlist_idx = self.playlists.len() - 1;
            }
            self.refresh_autoplaylists();
            self.rebuild_visible_rows();
        }

        if let Some((idx, new_name)) =
            show_rename_playlist_dialog(&ctx, &mut self.rename_playlist_dlg)
            && let Some(pl) = self.playlists.get_mut(idx)
        {
            pl.name = new_name;
            self.save_playlist_persist(idx);
        }

        if let Some((base_dir, pattern, tracks)) =
            show_file_ops_dialog(&ctx, &mut self.file_ops_dlg)
        {
            let db_path = self.db_path.clone();
            let tx = self.bg_tx.clone();
            self.active_bg_jobs += 1;
            self.log(format!("Running File Operations on {} track(s)...", tracks.len()));
            std::thread::spawn(move || {
                let mut moved = 0;
                let mut errors = 0;
                let mut error_samples = Vec::new();
                match LibraryDb::open(&db_path) {
                    Ok(db) => {
                        for t in tracks {
                            let dest = preview_target_path(&t, &base_dir, &pattern);
                            match move_track_file(&t.path, &dest) {
                                Ok(()) => match db.update_track_path(t.id, &dest) {
                                    Ok(()) => moved += 1,
                                    Err(e) => {
                                        errors += 1;
                                        warn!("DB path update failed for {}: {e}", dest.display());
                                        if error_samples.len() < 5 {
                                            error_samples.push(format!("{}: {e}", dest.display()));
                                        }
                                    }
                                },
                                Err(e) => {
                                    errors += 1;
                                    warn!(
                                        "Move failed {} -> {}: {e}",
                                        t.path.display(),
                                        dest.display()
                                    );
                                    if error_samples.len() < 5 {
                                        error_samples.push(format!("{}: {e}", t.path.display()));
                                    }
                                }
                            }
                        }
                        let all = match db.load_all_tracks() {
                            Ok(t) => t,
                            Err(e) => {
                                let _ = tx.send(BgJobMsg::Error(format!(
                                    "FileOps reload tracks failed: {e}"
                                )));
                                return;
                            }
                        };
                        let _ = tx.send(BgJobMsg::FileOpsDone {
                            moved,
                            errors,
                            error_samples,
                            tracks: all,
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(BgJobMsg::Error(format!(
                            "FileOps failed to open DB: {e}"
                        )));
                    }
                }
            });
        }

        if let Some((out_dir, fmt, tracks)) = show_converter_dialog(&ctx, &mut self.converter_dlg) {
            let tx = self.bg_tx.clone();
            let total = tracks.len();
            self.active_bg_jobs += 1;
            self.converter_progress = Some((0, total));
            self.log(format!(
                "Converting {total} track(s) to {}...",
                fmt.label()
            ));
            let jobs: Vec<(Track, PathBuf)> = {
                let mut used_names: HashMap<String, usize> = HashMap::new();
                tracks
                    .into_iter()
                    .map(|t| {
                        let base_stem = if let Some(sub) = t.subsong_index {
                            let raw_title = t
                                .tags
                                .get_first("TITLE")
                                .filter(|s| !s.trim().is_empty())
                                .unwrap_or("track");
                            let safe_title: String = raw_title
                                .chars()
                                .map(|c| match c {
                                    '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
                                    c if c.is_control() => '_',
                                    c => c,
                                })
                                .collect();
                            format!("{sub:02} - {}", safe_title.trim())
                        } else {
                            t.path
                                .file_stem()
                                .and_then(|s| s.to_str())
                                .unwrap_or("track")
                                .to_string()
                        };
                        let key = base_stem.to_lowercase();
                        let count = used_names.entry(key).or_insert(0);
                        *count += 1;
                        let unique_stem = if *count == 1 {
                            base_stem
                        } else {
                            format!("{base_stem} ({})", *count)
                        };
                        let dest = out_dir.join(format!("{unique_stem}.{}", fmt.extension()));
                        (t, dest)
                    })
                    .collect()
            };
            std::thread::spawn(move || {
                use std::sync::atomic::{AtomicUsize, Ordering};
                let done_counter = AtomicUsize::new(0);
                let results: Vec<(String, Result<(), String>)> = jobs
                    .par_iter()
                    .map(|(t, dest)| {
                        let res = convert_track_range(&t.path, t.start_ms, t.end_ms, dest, fmt)
                            .map_err(|e| e.to_string());
                        let done = done_counter.fetch_add(1, Ordering::Relaxed) + 1;
                        let _ = tx.send(BgJobMsg::ConverterProgress { done, total });
                        let display_name = t
                            .tags
                            .get_first("TITLE")
                            .filter(|s| !s.trim().is_empty())
                            .map(str::to_string)
                            .unwrap_or_else(|| t.path.display().to_string());
                        (display_name, res)
                    })
                    .collect();
                let mut converted = 0;
                let mut errors = 0;
                let mut error_samples = Vec::new();
                for (src_name, res) in results {
                    match res {
                        Ok(()) => converted += 1,
                        Err(e) => {
                            errors += 1;
                            warn!("Convert failed for {src_name}: {e}");
                            if error_samples.len() < 5 {
                                error_samples.push(format!("{src_name}: {e}"));
                            }
                        }
                    }
                }
                let _ = tx.send(BgJobMsg::ConverterDone {
                    converted,
                    errors,
                    error_samples,
                });
            });
        }

        if let Some(MasstaggerAction::ApplyBatch(updates)) =
            show_masstagger_dialog(&ctx, &mut self.masstagger_dlg)
        {
            let mut saved = 0;
            let mut errors = 0;
            for (mut t, guessed) in updates {
                apply_guessed_tags(&mut t.tags, &guessed);
                match write_track_tags(&t.path, &t.tags) {
                    Ok(()) => {
                        if let Err(e) = self.db.upsert_single_track(&t) {
                            errors += 1;
                            warn!("Masstagger DB update failed for {}: {e}", t.path.display());
                            self.log(format!("DB error ({}): {e}", t.path.display()));
                        } else {
                            saved += 1;
                        }
                        self.cell_cache.borrow_mut().remove(&t.id);
                        if let Some(&idx) = self.track_index.get(&t.id) {
                            self.tracks[idx] = t;
                        }
                    }
                    Err(e) => {
                        errors += 1;
                        warn!("Masstagger tag write failed for {}: {e}", t.path.display());
                        self.log(format!("Tag write error ({}): {e}", t.path.display()));
                    }
                }
            }
            self.rebuild_album_tree();
            self.tag_draft = None;
            self.log(format!("Masstagger updated {saved} file(s), {errors} error(s)."));
        }

        if let Some(mb_act) = show_musicbrainz_dialog(&ctx, &mut self.musicbrainz_dlg) {
            match mb_act {
                MbDialogAction::Search { artist, album } => {
                    self.musicbrainz_dlg.searching = true;
                    self.musicbrainz_dlg.error = None;
                    self.active_bg_jobs += 1;
                    let tx = self.bg_tx.clone();
                    std::thread::spawn(move || {
                        let res = crate::musicbrainz::search_releases(&artist, &album);
                        let _ = tx.send(BgJobMsg::MbSearchDone(res));
                    });
                }
                MbDialogAction::FetchDetail { mbid, fetch_cover } => {
                    self.musicbrainz_dlg.fetching_detail = true;
                    self.musicbrainz_dlg.error = None;
                    self.active_bg_jobs += 1;
                    let tx = self.bg_tx.clone();
                    std::thread::spawn(move || {
                        let res = crate::musicbrainz::fetch_release_details_and_cover(&mbid, fetch_cover);
                        let _ = tx.send(BgJobMsg::MbDetailDone(res));
                    });
                }
                MbDialogAction::Apply {
                    mut tracks,
                    release,
                    cover_bytes,
                } => {
                    let tx = self.bg_tx.clone();
                    let db_path = self.db_path.clone();
                    self.active_bg_jobs += 1;
                    self.log(format!(
                        "Applying MusicBrainz release '{}' to {} track(s)...",
                        release.title,
                        tracks.len()
                    ));
                    std::thread::spawn(move || {
                        let mut updated_tracks = Vec::new();
                        let mut errors = Vec::new();
                        let mut db_opt = LibraryDb::open(&db_path).ok();
                        for (idx, t) in tracks.iter_mut().enumerate() {
                            if t.subsong_index.is_some() || t.is_stream() {
                                continue;
                            }
                            if !release.artist.trim().is_empty() {
                                t.tags.set_single("ARTIST", release.artist.trim());
                                t.tags.set_single("ALBUM ARTIST", release.artist.trim());
                            }
                            if !release.title.trim().is_empty() {
                                t.tags.set_single("ALBUM", release.title.trim());
                            }
                            if !release.date.trim().is_empty() {
                                t.tags.set_single("DATE", release.date.trim());
                            }
                            if !release.label.trim().is_empty() {
                                t.tags.set_single("PUBLISHER", release.label.trim());
                            }
                            if let Some(mb_trk) = release.tracks.get(idx) {
                                if !mb_trk.title.trim().is_empty() {
                                    t.tags.set_single("TITLE", mb_trk.title.trim());
                                }
                                if !mb_trk.number.trim().is_empty() {
                                    t.tags.set_single("TRACKNUMBER", mb_trk.number.trim());
                                }
                                t.tags.set_single("DISCNUMBER", mb_trk.disc.to_string());
                            }
                            if let Err(e) = write_track_tags(&t.path, &t.tags) {
                                errors.push(format!("{}: {e}", t.path.display()));
                                continue;
                            }
                            if let Some(ref cov) = cover_bytes
                                && let Err(e) = embed_album_art(&t.path, cov)
                            {
                                errors.push(format!("cover {}: {e}", t.path.display()));
                            }
                            if let Some(ref mut db) = db_opt
                                && let Err(e) = db.upsert_single_track(t)
                            {
                                errors.push(format!("DB {}: {e}", t.path.display()));
                            }
                            updated_tracks.push(t.clone());
                        }
                        let _ = tx.send(BgJobMsg::MbApplyDone {
                            updated_tracks,
                            errors,
                        });
                    });
                }
            }
        }

        show_dr_report_dialog(&ctx, &mut self.dr_report_dlg);

        if self.signal_path_open {
            let mut sp_open = self.signal_path_open;
            let playing_track = self.playing_track_id.and_then(|id| self.get_track(id));
            let sp = self.audio.metrics.signal_path();
            let dev_label = self
                .active_output_device
                .as_deref()
                .or(self.output_device.as_deref())
                .unwrap_or("Default Output Device");
            draw_signal_path_popover(
                &ctx,
                &mut sp_open,
                playing_track,
                &sp,
                &self.dsp_order,
                dev_label,
                &tokens,
            );
            self.signal_path_open = sp_open;
        }

        if let Some((url, title)) = show_open_location_dialog(&ctx, &mut self.open_location_dlg)
            && let Some(tid) =
                self.upsert_imported_track(std::path::Path::new(&url), title.as_deref())
        {
            if let Some(pl) = self.playlists.get_mut(self.active_playlist_idx)
                && pl.auto_query.is_none()
            {
                if !pl.tracks.contains(&tid) {
                    pl.tracks.push(tid);
                    self.save_playlist_persist(self.active_playlist_idx);
                }
            } else if let Some(all_pl) = self.playlists.get_mut(0)
                && !all_pl.tracks.contains(&tid)
            {
                all_pl.tracks.push(tid);
                self.save_playlist_persist(0);
            }
            self.rebuild_visible_rows();
            self.play_track_id(tid, None, true);
        }

        if let Some(abx_act) = show_abx_window(
            &ctx,
            &mut self.abx_state,
            self.audio.metrics.state(),
            self.audio.metrics.position_ms(),
        ) {
            match abx_act {
                AbxAction::PlaySlot { track, seek_ms } => {
                    self.abx_playback_active = true;
                    let rg = track.replay_gain.linear_gain(
                        self.replay_gain_mode,
                        self.rg_preamp_db,
                        self.rg_prevent_clipping,
                    );
                    self.audio.send(AudioCommand::QueueNext(None));
                    self.audio.send(AudioCommand::PlayTrack {
                        track: *track,
                        replay_gain_linear: rg,
                    });
                    if seek_ms > 0 {
                        self.audio.send(AudioCommand::SeekMs(seek_ms));
                    }
                }
                AbxAction::Stop => {
                    self.abx_playback_active = false;
                    self.audio.send(AudioCommand::Stop);
                }
            }
        }

        show_command_palette(self, &ctx, &tokens);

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
