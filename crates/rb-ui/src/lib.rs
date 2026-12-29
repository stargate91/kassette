mod actions;
mod album_cards;
mod app_lifecycle;
mod appearance;
mod artist_art;
mod artist_art_ops;
mod artwork_cache;
mod audio_config;
mod backdrop;
mod sonde_icon;
mod cell_cache;
mod color_utils;
mod column_spec;
mod db_runtime;
mod events;
mod facets_state;
mod file_dialogs;
mod frame_helpers;
mod i18n;
mod icons;
mod image_focus;
mod jobs;
mod lastfm_ui;
mod library_catalog;
mod library_import;
mod library_tree;
mod library_views;
mod library_watcher;
mod media_keys;
mod menu_bar;
mod modals;
mod mpv;
mod os_drop;
mod panes;
mod playback;
mod playback_ops;
mod playback_order;
mod playback_sync;
mod player_bar;
mod playlist_ops;
mod playlist_state;
mod playlist_view;
mod scheduler;
mod services_runtime;
mod settings;
mod shortcuts;
mod slideshow;
mod spectrogram_palette;
mod status_bar;
mod tag_draft;
mod theme;
mod track_ops;
mod tray;
mod visualizers;
mod widgets;
mod window_chrome;
mod youtube_ops;
mod youtube_session;

#[cfg(test)]
mod e2e_tests;
#[cfg(test)]
mod gherkin_e2e_tests;

pub use column_spec::ColumnSpec;
pub use i18n::Locale;
pub use panes::PaneKind;
pub use theme::{PlayerDockPosition, PlayerDockStyle, ThemeConfig, ThemePreset};
pub use sonde_icon::{build_sonde_icon_data, build_sonde_icon_rgba};

use actions::PendingAction;
use appearance::AppearanceRuntime;
use artwork_cache::ArtworkCache;
use artist_art::ArtistArtState;
use audio_config::AudioChainConfig;
use crossbeam_channel::{Receiver, Sender};
use db_runtime::DbRuntime;
use eframe::egui;
use egui_tiles::{TileId, Tiles, Tree};
use facets_state::FacetState;
use jobs::BgJobMsg;
use media_keys::OsMediaControls;
use menu_bar::draw_custom_titlebar;
use modals::{
    ModalState, artwork_fullscreen::ArtworkFullscreenState, handle_modals_and_dialogs,
    properties::PropertiesSummaryCache,
};
use crate::library_catalog::LibraryCatalog;
use library_views::{LibraryBrowserState, LibraryViewCaches};
use library_watcher::LibraryWatcherState;
use panes::SondeTileBehavior;
use panes::lyrics::LyricsState;
use panes::playlist::HeroBannerCache;
use panes::radio::RadioState;
use playback::PlaybackController;
use player_bar::DockTrackMeta;
use playlist_state::PlaylistWorkspace;
use rb_audio::AudioEngine;
use rb_core::{PlaybackState, Track, TrackId};
use rb_library::LibraryDb;
use rb_services::ytdlp::YtdlpConfig;
use rb_titlefmt::{StyledSpan, TitleFormat};
use services_runtime::ExternalServices;
use shortcuts::{ShortcutAction, ShortcutCombo};
use status_bar::draw_status_bar;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tag_draft::TagEditDraft;
use tray::SystemTray;
use visualizers::VisualizerState;
use window_chrome::handle_window_resize_edges;
use youtube_session::YoutubeSessionState;

/// Owns derived UI text/summary/waveform caches invalidated by track or metadata revisions.
#[derive(Default)]
pub(crate) struct UiCaches {
    pub(crate) waveform: HashMap<TrackId, Vec<f32>>,
    pub(crate) waveform_pending: BTreeSet<TrackId>,
    pub(crate) status_text: Option<(TrackId, u64, Arc<str>)>,
    pub(crate) dock_meta: Option<Arc<DockTrackMeta>>,
    pub(crate) hero_banner: Option<HeroBannerCache>,
    pub(crate) properties: Option<PropertiesSummaryCache>,
    pub(crate) playlist_galleys: std::cell::RefCell<crate::cell_cache::PlaylistGalleyCache>,
}

impl UiCaches {
    pub(crate) fn on_waveform_done(
        &mut self,
        track_id: TrackId,
        peaks: Vec<f32>,
        playing: Option<TrackId>,
    ) {
        self.waveform_pending.remove(&track_id);
        if self.waveform.len() >= 128
            && !self.waveform.contains_key(&track_id)
            && let Some(evict_id) = self.waveform.keys().copied().find(|&id| Some(id) != playing)
        {
            self.waveform.remove(&evict_id);
        }
        self.waveform.insert(track_id, peaks);
    }

    pub(crate) fn on_waveform_failed(&mut self, track_id: TrackId) {
        self.waveform_pending.remove(&track_id);
    }
}

pub struct SondeApp {
    pub(crate) db: DbRuntime,
    pub(crate) audio: AudioEngine,
    pub(crate) os_media: OsMediaControls,
    pub(crate) tray: SystemTray,
    pub(crate) window_hidden: bool,
    pub(crate) watcher_state: LibraryWatcherState,

    pub(crate) catalog: LibraryCatalog,
    pub(crate) views: LibraryViewCaches,
    pub(crate) playlist: PlaylistWorkspace,
    pub(crate) playback: PlaybackController,
    pub(crate) portable_mode: bool,

    pub(crate) browser: LibraryBrowserState,
    pub(crate) os_drop: os_drop::OsDropController,
    pub(crate) os_drop_frame: os_drop::OsDropFrame,
    pub(crate) os_drop_consumed: bool,
    pub(crate) facets: FacetState,
    pub(crate) shortcuts: BTreeMap<ShortcutAction, ShortcutCombo>,
    pub(crate) layout_editing_mode: bool,
    pub(crate) visualizer_suspended_for_video: bool,
    pub(crate) last_video_playback_active: bool,
    pub(crate) always_on_top: bool,
    pub(crate) playlist_table_id: Option<egui::Id>,
    pub(crate) active_pane: library_views::ActivePane,

    pub(crate) tree: Tree<PaneKind>,
    pub(crate) columns: Vec<ColumnSpec>,
    pub(crate) compiled_cols: Vec<Option<TitleFormat>>,
    pub(crate) status_pattern: TitleFormat,
    pub(crate) window_title_pattern: TitleFormat,
    pub(crate) current_window_title: String,

    pub(crate) audio_cfg: AudioChainConfig,
    pub(crate) locale: Locale,
    pub(crate) appearance: AppearanceRuntime,
    pub(crate) artist_art: ArtistArtState,
    pub(crate) seeking_ms: Option<u64>,
    pub(crate) last_live_seek: Instant,
    pub(crate) last_live_seek_ms: u64,

    pub(crate) artwork_cache: RefCell<ArtworkCache>,
    pub(crate) artwork_fullscreen: ArtworkFullscreenState,
    pub(crate) lyrics: LyricsState,
    pub(crate) visualizers: VisualizerState,
    pub(crate) mpv: mpv::MpvPlayer,
    pub(crate) gl_get_proc_address: Option<mpv::gl_renderer::GlGetProcAddress>,
    pub(crate) startup_window_clamped: bool,
    pub(crate) tag_draft: Option<TagEditDraft>,

    pub(crate) modals: ModalState,
    pub(crate) caches: UiCaches,
    pub(crate) radio: RadioState,

    pub(crate) console_log: Vec<String>,
    pub(crate) bg_tx: Sender<BgJobMsg>,
    pub(crate) bg_rx: Receiver<BgJobMsg>,
    pub(crate) scanning: bool,
    pub(crate) active_bg_jobs: usize,
    pub(crate) shutdown_flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub(crate) job_progress: std::sync::Arc<jobs::TaskProgressTracker>,

    pub(crate) art_worker_joins: Vec<JoinHandle<()>>,
    pub(crate) services: ExternalServices,
    pub(crate) ytdlp: YtdlpConfig,
    pub(crate) tools: rb_core::ExternalToolsConfig,
    pub(crate) yt_session: YoutubeSessionState,
    pub(crate) sleep_timer: scheduler::SleepTimerState,
    pub(crate) ipc_rx: Option<std::sync::mpsc::Receiver<Vec<PathBuf>>>,
    pub(crate) corrupt_ui_state_backup: Option<String>,
    pub(crate) ui_state_load_failed: bool,
    pub(crate) queued_watcher_batches: Vec<crate::library_watcher::WatcherSyncBatch>,
    pub(crate) watcher_error: Option<String>,
    pub(crate) needs_full_reconcile: bool,
}

impl SondeApp {
    pub(crate) fn write_db_sync<T: Send + 'static>(
        &mut self,
        f: impl FnOnce(&mut LibraryDb) -> Result<T, rb_library::LibraryError> + Send + 'static,
    ) -> Result<T, rb_library::LibraryError> {
        self.db.write_sync(f)
    }

    pub(crate) fn resolved_effective_accent(&self) -> [u8; 3] {
        self.appearance.resolved_effective_accent()
    }

    pub(crate) fn sync_external_tools_config(&mut self) {
        self.ytdlp.ytdlp_path = self.tools.ytdlp_path.trim().to_string();
        rb_core::tools::apply_external_tools_config(&self.tools);
        self.mpv.refresh_availability();
        self.modals.prefs.cached_tools_status = None;
        self.modals.open_location.cached_ytdlp_ready = None;
    }

    pub(crate) fn effective_tools_dir(&self) -> PathBuf {
        rb_core::tools::managed_tools_dir().unwrap_or_else(|| {
            self.db
                .path
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."))
                .join("tools")
        })
    }

    pub(crate) fn maybe_install_external_tools(&mut self, update_all: bool, auto_startup: bool) {
        if auto_startup && cfg!(test) {
            return;
        }
        if self.modals.prefs.tools_installing {
            return;
        }
        let tools_dir = self.effective_tools_dir();
        let status = rb_services::tools_install::detect_external_tools_with_config(
            &self.tools,
            &tools_dir,
        );
        let (need_ffmpeg, need_ytdlp, need_mpv) = if update_all {
            (true, true, true)
        } else if auto_startup {
            status.auto_installable_missing()
        } else {
            (!status.has_ffmpeg_pair(), status.ytdlp.is_none(), !status.has_mpv())
        };
        if !need_ffmpeg && !need_ytdlp && !need_mpv {
            return;
        }
        self.modals.prefs.tools_installing = true;
        self.modals.prefs.tools_install_status = Some("Starting tools download...".to_string());
        self.active_bg_jobs += 1;
        self.log(format!(
            "{} external media tools into {}...",
            if auto_startup {
                "Auto-downloading missing"
            } else {
                "Downloading"
            },
            tools_dir.display()
        ));
        crate::jobs::spawn_install_external_tools(
            tools_dir,
            need_ffmpeg,
            need_ytdlp,
            need_mpv,
            std::sync::Arc::clone(&self.shutdown_flag),
            std::sync::Arc::clone(&self.job_progress),
            self.bg_tx.clone(),
        );
    }

    /// Opens the standalone Properties / Tag Editor modal for the selected tracks
    /// (without switching tabs in the docked workspace).
    pub(crate) fn open_properties_modal_with_ids(&mut self, ids: Vec<TrackId>) {
        if ids.is_empty() {
            return;
        }
        if !self.tag_draft.as_ref().is_some_and(|d| d.dirty) {
            self.tag_draft = None;
        }
        self.modals.properties_ids = ids;
        self.modals.properties_open = true;
    }

    pub(crate) fn open_properties_modal(&mut self, rows_opt: Option<Vec<usize>>) {
        if let Some(rows) = rows_opt
            && !rows.is_empty()
        {
            self.playlist.primary_row = rows.first().copied();
            self.playlist.selection_anchor = self.playlist.primary_row;
            self.playlist.selected_rows.replace(rows.into_iter().collect());
            if !self.tag_draft.as_ref().is_some_and(|d| d.dirty) {
                self.tag_draft = None;
            }
        }
        let ids = self.selected_track_ids();
        self.open_properties_modal_with_ids(ids);
    }

    pub(crate) fn get_track(&self, id: TrackId) -> Option<&Track> {
        self.catalog.get(id)
    }

    pub(crate) fn eval_track_cells(&self, track: &Track) -> Arc<Vec<Vec<StyledSpan>>> {
        self.catalog.eval_track_cells(track, &self.compiled_cols)
    }

    pub(crate) fn ensure_album_tree(&mut self) {
        self.views
            .ensure_album_tree(&mut self.catalog, self.browser.view_mode, &self.bg_tx);
    }

    pub(crate) fn ensure_album_cards(&mut self) {
        self.views.ensure_album_cards(&mut self.catalog, &self.bg_tx);
    }

    pub(crate) fn invalidate_all_library_views(&mut self) {
        self.catalog.cached_lib_snapshot = None;
        self.views.invalidate_album_views();
        self.invalidate_facets();
    }

    pub(crate) fn ensure_waveform(&mut self, tid: TrackId) {
        if self.caches.waveform.contains_key(&tid) || self.caches.waveform_pending.contains(&tid) {
            return;
        }
        let Some(track) = self.get_track(tid).cloned() else {
            return;
        };
        if track.is_stream() {
            return;
        }
        if let Some(writer) = self.db.clone_writer() {
            self.caches.waveform_pending.insert(tid);
            jobs::spawn_load_waveform(
                self.db.path.clone(),
                writer,
                track,
                self.bg_tx.clone(),
            );
        }
    }

    pub(crate) fn ensure_dock_artwork(&mut self, tid: TrackId) {
        if let Some(t) = self.get_track(tid) {
            let dom = self
                .artwork_cache
                .borrow_mut()
                .get_or_request_thumb_for_track(t)
                .and_then(|(_, d)| d);
            self.appearance.adaptive_accent_rgb = dom;
        }
    }

    pub(crate) fn log(&mut self, line: impl Into<String>) {
        self.console_log.push(line.into());
        if self.console_log.len() > 250 {
            self.console_log.drain(0..50);
        }
    }

    pub(crate) fn active_playback_state(&self) -> PlaybackState {
        if self.mpv.is_active() {
            self.mpv.state()
        } else {
            self.audio.metrics.state()
        }
    }

    pub(crate) fn active_position_ms(&self) -> u64 {
        if self.mpv.is_active() {
            self.mpv.position_ms()
        } else {
            let live = self.audio.metrics.position_ms();
            if live == 0
                && self.audio.metrics.state() == PlaybackState::Stopped
                && let Some((tid, resume_ms)) = self.playback.pending_resume
                && self.playback.playing_track_id == Some(tid)
            {
                return resume_ms;
            }
            live
        }
    }

    pub(crate) fn active_duration_ms(&self) -> u64 {
        if self.mpv.is_active() {
            let mpv_dur = self.mpv.duration_ms();
            if mpv_dur > 0 {
                return mpv_dur;
            }
            return self
                .playback
                .playing_track_id
                .and_then(|tid| self.get_track(tid))
                .map_or(0, rb_core::Track::effective_duration_ms);
        }
        self.audio.metrics.duration_ms()
    }
}

impl eframe::App for SondeApp {
    fn auto_save_interval(&self) -> Duration {
        Duration::from_secs(10)
    }

    fn save(&mut self, _storage: &mut dyn eframe::Storage) {
        self.save_persisted_state();
    }

    fn on_exit(&mut self, gl: Option<&glow::Context>) {
        self.mpv.shutdown(gl);
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.clamp_startup_window(ctx);
        let viewport_hidden = self.window_hidden
            || ctx.input(|i| {
                i.viewport().visible() == Some(false) || i.viewport().minimized == Some(true)
            });
        self.mpv.set_window_visible(!viewport_hidden);
        events::poll_external_events(self, ctx);
        self.poll_bg_jobs(ctx);
        self.sync_visualizer_video_visibility();
        if self.active_playback_state() == PlaybackState::Stopped
            && !self.current_window_title.is_empty()
        {
            self.clear_window_and_tray_title(Some(ctx));
        }
        if viewport_hidden {
            self.mpv.flush_pending_load_if_hidden();
            let needs_poll = self.window_hidden
                || self.active_playback_state() != PlaybackState::Stopped
                || self.mpv.is_active()
                || self.playback.playing_track_id.is_some()
                || self.scanning
                || self.active_bg_jobs > 0;
            if needs_poll {
                // Keep tray actions, IPC, media keys, and background track/video transitions
                // running even when minimized, occluded behind other windows, or hidden in tray.
                ctx.request_repaint_after(Duration::from_millis(if self.window_hidden {
                    200
                } else {
                    100
                }));
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.os_drop_consumed = false;
        self.os_drop_frame = self.os_drop.poll(&ctx);

        self.artwork_cache.borrow_mut().begin_frame();
        self.artist_art.begin_frame();
        self.catalog.cell_cache.borrow_mut().begin_frame();
        self.mpv.prepare_frame(frame);
        if let Some(mut init_cb) = self.mpv.ensure_gl_init_callback() {
            init_cb.rect = egui::Rect::from_min_size(ctx.content_rect().min, egui::Vec2::splat(1.0));
            ctx.layer_painter(egui::LayerId::background()).add(init_cb);
            ctx.request_repaint();
        }
        actions::handle_shortcuts(self, &ctx);

        let eff_artist_dir = self.effective_artist_art_folder();
        self.artist_art
            .sync_folder(eff_artist_dir.is_dir().then_some(&eff_artist_dir), &self.bg_tx);
        let playing_track_ref = self
            .playback
            .playing_track_id
            .and_then(|tid| self.catalog.get(tid));
        let (tokens, _effective_accent) = self.appearance.sync_frame(
            &ctx,
            playing_track_ref,
            &mut self.artist_art,
            &self.bg_tx,
        );

        let is_playing = self.active_playback_state() == PlaybackState::Playing;
        let (has_viz, reactive_active, bass_backdrop) =
            self.sync_spectrum_and_reactive_backdrop(is_playing);
        handle_window_resize_edges(&ctx, tokens.border_subtle);

        let backdrop_rendered = self.appearance.backdrop.paint(&ctx, &tokens, bass_backdrop);
        self.appearance.backdrop_rendered = backdrop_rendered;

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
                    let mut behavior = SondeTileBehavior {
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

        if !self.os_drop_consumed && self.os_drop_frame.has_drops() {
            let dropped_paths = std::mem::take(&mut self.os_drop_frame.dropped_paths);
            let dropped_urls = std::mem::take(&mut self.os_drop_frame.dropped_urls);
            if !dropped_paths.is_empty() {
                self.import_files(dropped_paths);
            }
            if !dropped_urls.is_empty() {
                self.import_dropped_urls(dropped_urls, None);
            }
        }

        self.draw_dnd_tooltip_overlay(&ctx, &tokens);
        actions::process_preferences_window(self, &ctx, &tokens);
        handle_modals_and_dialogs(self, &ctx, &tokens);
        if let Some(clip_text) = self.playlist.pending_os_clipboard_text.take() {
            ctx.copy_text(clip_text);
        }
        self.schedule_frame_repaint(&ctx, is_playing, has_viz, reactive_active);
    }
}
