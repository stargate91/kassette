mod abx;
mod actions;
mod album_cards;
mod app_lifecycle;
mod artwork_cache;
mod audio_config;
mod backdrop;
mod cassette_icon;
mod cell_cache;
mod command_palette;
mod events;
mod facets_state;
mod file_dialogs;
mod frame_helpers;
mod icons;
mod insights;
mod jobs;
mod library_catalog;
mod library_import;
mod library_tree;
mod lyrics;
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
mod playlist_view;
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
use crossbeam_channel::{Receiver, Sender};
use eframe::egui;
use egui_tiles::{TileId, Tiles, Tree};
use jobs::{BgJobMsg, DbWriteMsg};
use media_keys::OsMediaControls;
use menu_bar::draw_custom_titlebar;
use mini_deck::draw_mini_deck;
use modals::{
    AutoplaylistDialog, ConverterDialog, DrReportDialog, FileOpsDialog, MusicBrainzDialog,
    OpenLocationDialog, PreferencesState, RenamePlaylistDialog, handle_modals_and_dialogs,
};
use crate::library_catalog::LibraryCatalog;
use panes::RustbarTileBehavior;
use panes::lyrics::LyricsState;
use panes::playlist::HeroBannerCache;
use modals::properties::PropertiesSummaryCache;
use panes::radio::RadioState;
use panes::spectrum::{SpectrumStyle, SpectrumVisualState};
use panes::vumeter::{VuBallistics, VuMeterStyle};
use playback::PlaybackController;
use playback_order::PlaylistSnapshot;
use player_bar::DockTrackMeta;
use playlist_state::PlaylistDisplayRow;
use rb_audio::{AudioEngine, SpectrumAnalyzer};
use rb_core::{PlaybackState, Playlist, PlaylistId, Track, TrackId};
use rb_library::{LibraryDb, LibraryWatcher};
use rb_titlefmt::{QueryExpr, StyledSpan, TitleFormat};
use shortcuts::{ShortcutAction, ShortcutCombo};
use state::{
    AlbumSortMode, FacetState, LibraryViewMode, TagEditDraft, TrackedSelection,
};
use status_bar::draw_status_bar;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use theme::{ThemeTokens, apply_theme};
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

    pub(crate) catalog: LibraryCatalog,
    pub(crate) playlists: Vec<Playlist>,
    pub(crate) active_playlist_idx: usize,
    pub(crate) visible_track_ids: Vec<TrackId>,

    pub(crate) selected_rows: TrackedSelection,
    pub(crate) primary_row: Option<usize>,
    pub(crate) selection_anchor: Option<usize>,
    pub(crate) sel_duration_cache: Cell<(u64, u64, u64)>,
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
    pub(crate) album_grid_cache: panes::album_grid::AlbumGridCache,
    pub(crate) library_tree_cache: panes::album_list::LibraryTreeCache,
    pub(crate) album_grid_sort: AlbumSortMode,
    pub(crate) library_view_mode: LibraryViewMode,
    pub(crate) facets: FacetState,
    pub(crate) group_by_album: bool,
    pub(crate) collapsed_album_groups: BTreeSet<String>,
    pub(crate) display_rows: Vec<PlaylistDisplayRow>,
    pub(crate) display_row_offsets: Vec<f32>,
    pub(crate) shortcuts: BTreeMap<ShortcutAction, ShortcutCombo>,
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
    pub(crate) artwork_fullscreen_prev_maximized: bool,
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
    pub(crate) corrupt_ui_state_backup: Option<String>,
}

impl RustbarApp {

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

    pub(crate) fn set_artwork_fullscreen_os(&mut self, ctx: &egui::Context, enable: bool) {
        if self.artwork_fullscreen_os == enable {
            return;
        }
        self.artwork_fullscreen_os = enable;
        if enable {
            let was_max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            self.artwork_fullscreen_prev_maximized = was_max;
            if was_max {
                // On Windows, winit's WM_NCCALCSIZE clamps an undecorated maximized window
                // to rcWork (excluding the taskbar), leaving an unpainted bottom strip in fullscreen.
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            if self.artwork_fullscreen_prev_maximized {
                self.artwork_fullscreen_prev_maximized = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            }
        }
    }

    pub(crate) fn close_artwork_fullscreen(&mut self, ctx: &egui::Context) {
        self.artwork_fullscreen = false;
        self.set_artwork_fullscreen_os(ctx, false);
    }

    pub(crate) fn get_track(&self, id: TrackId) -> Option<&Track> {
        self.catalog.get(id)
    }

    pub(crate) fn eval_track_cells(&self, track: &Track) -> Arc<Vec<Vec<StyledSpan>>> {
        self.catalog.eval_track_cells(track, &self.compiled_cols)
    }

    pub(crate) fn ensure_album_tree(&mut self) {
        self.catalog
            .ensure_album_tree(self.library_view_mode, &self.bg_tx);
    }

    pub(crate) fn ensure_album_cards(&mut self) {
        self.catalog.ensure_album_cards(&self.bg_tx);
    }

    pub(crate) fn ensure_insights(&mut self) {
        self.catalog.ensure_insights(&self.bg_tx);
    }

    pub(crate) fn set_tracks_rating(&mut self, ids: &[TrackId], rating: Option<u8>) {
        let clamped = rating.map(|r| r.clamp(1, 5));
        let valid_ids: Vec<TrackId> = ids
            .iter()
            .copied()
            .filter(|tid| self.catalog.contains(*tid))
            .collect();
        if valid_ids.is_empty() {
            return;
        }
        let queued = self
            .db_writer_tx
            .as_ref()
            .is_some_and(|tx| {
                tx.send(DbWriteMsg::SetTracksRating(valid_ids.clone(), clamped))
                    .is_ok()
            });
        if !queued && let Err(e) = self.db.set_tracks_rating_batch(&valid_ids, clamped) {
            tracing::error!("Failed to update rating for {} track(s): {e}", valid_ids.len());
            self.log(format!("DB error updating rating: {e}"));
            return;
        }
        self.catalog.apply_rating_in_memory(&valid_ids, clamped);
        self.refresh_autoplaylists();
        self.rebuild_visible_rows();
    }

    pub(crate) fn log(&mut self, line: impl Into<String>) {
        self.console_log.push(line.into());
        if self.console_log.len() > 250 {
            self.console_log.drain(0..50);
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
        self.save_persisted_state(storage);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.os_drop_consumed = false;
        self.clamp_startup_window(&ctx);

        self.artwork_cache.borrow_mut().begin_frame();
        self.catalog.cell_cache.borrow_mut().begin_frame();
        events::poll_external_events(self, &ctx);
        self.poll_bg_jobs(&ctx);
        shortcuts::handle_shortcuts(self, &ctx);

        let playing_track_ref = self
            .playback
            .playing_track_id
            .and_then(|tid| self.catalog.get(tid));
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
        let (has_spec, has_vu, reactive_active, bass_backdrop, border_col) =
            self.sync_spectrum_and_reactive_glow(is_playing, effective_accent);
        handle_window_resize_edges(&ctx, border_col);

        if self.mini_mode {
            self.backdrop_rendered = false;
            draw_mini_deck(self, &ctx, ui, &tokens);
            show_command_palette(self, &ctx, &tokens);
            if !self.window_hidden && is_playing {
                ctx.request_repaint();
            } else if !self.window_hidden && (self.scanning || self.active_bg_jobs > 0) {
                ctx.request_repaint_after(Duration::from_millis(80));
            }
            return;
        }

        let backdrop_rendered = self.backdrop.paint(&ctx, &tokens, bass_backdrop);
        self.backdrop_rendered = backdrop_rendered;

        draw_custom_titlebar(self, ui, &ctx, &tokens);
        draw_status_bar(self, ui, &tokens);
        player_bar::draw_player_dock(self, ui, &tokens);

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

        self.draw_dnd_tooltip_overlay(&ctx, &tokens);
        self.process_preferences_window(&ctx, &tokens);
        handle_modals_and_dialogs(self, &ctx, &tokens);
        self.schedule_frame_repaint(&ctx, is_playing, has_spec, has_vu, reactive_active);
    }
}
