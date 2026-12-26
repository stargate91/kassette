mod abx;
mod actions;
mod album_cards;
mod app_lifecycle;
mod artist_art;
mod artist_art_ops;
mod artwork_cache;
mod audio_config;
mod auto_dj;
mod backdrop;
mod cassette_icon;
mod cell_cache;
mod color_utils;
mod column_spec;
mod command_palette;
mod events;
mod facets_state;
mod file_dialogs;
mod frame_helpers;
mod i18n;
mod icons;
mod jobs;
mod lastfm_ui;
mod library_catalog;
mod library_import;
mod library_tree;
mod library_views;
mod library_watcher;
mod masstagger;
mod media_keys;
mod menu_bar;
mod mini_deck;
mod modals;
mod mpv;
mod os_drop;
mod panes;
mod playback;
mod playback_ops;
mod playback_order;
mod playback_sync;
mod playback_youtube;
mod player_bar;
mod playlist_ops;
mod playlist_state;
mod playlist_view;
mod remote;
mod run_services;
mod scheduler;
mod settings;
mod shortcuts;
mod slideshow;
mod spectrogram_palette;
mod status_bar;
mod tag_draft;
mod text_tools;
mod theme;
mod track_ops;
mod tray;
mod video_player;
mod visualizers;
mod widgets;
mod window_chrome;
mod youtube_session;

#[cfg(test)]
mod e2e_tests;
#[cfg(test)]
mod gherkin_e2e_tests;

pub use column_spec::ColumnSpec;
pub use i18n::Locale;
pub use panes::PaneKind;
pub use theme::{PlayerDockPosition, ThemeConfig, ThemePreset};
pub use cassette_icon::{build_cassette_icon_data, build_cassette_icon_rgba};

use actions::PendingAction;
use artwork_cache::ArtworkCache;
use artist_art::ArtistArtState;
use audio_config::AudioChainConfig;
use backdrop::BackdropState;
use command_palette::show_command_palette;
use crossbeam_channel::{Receiver, Sender};
use eframe::egui;
use egui_tiles::{TileId, Tiles, Tree};
use facets_state::FacetState;
use jobs::{BgJobMsg, DbWriter, DiscordCmd, LbCmd, LbUiStatus, ScrobbleCmd};
use lastfm_ui::LastfmUiStatus;
use rb_services::acoustid::AcoustIdConfig;
use rb_services::discord_rpc::DiscordRpcConfig;
use rb_services::discogs::DiscogsConfig;
use rb_services::lastfm::LastfmConfig;
use rb_services::listenbrainz::ListenBrainzConfig;
use rb_services::scrobble::ScrobbleTracker;
use rb_services::ytdlp::YtdlpConfig;
use media_keys::OsMediaControls;
use menu_bar::draw_custom_titlebar;
use mini_deck::{MiniDeckState, draw_mini_deck};
use modals::{
    ModalState, artwork_fullscreen::ArtworkFullscreenState, handle_modals_and_dialogs,
    properties::PropertiesSummaryCache,
};
use crate::library_catalog::LibraryCatalog;
use library_views::{LibraryBrowserState, LibraryViewCaches};
use library_watcher::LibraryWatcherState;
use panes::KassetteTileBehavior;
use panes::lyrics::LyricsState;
use panes::playlist::HeroBannerCache;
use panes::radio::RadioState;
use playback::PlaybackController;
use player_bar::DockTrackMeta;
use playlist_state::PlaylistWorkspace;
use rb_audio::AudioEngine;
use rb_core::{PlaybackState, Track, TrackId};
use rb_library::LibraryDb;
use rb_titlefmt::{StyledSpan, TitleFormat};
use shortcuts::{ShortcutAction, ShortcutCombo};
use status_bar::draw_status_bar;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tag_draft::TagEditDraft;
use theme::{ThemeTokens, apply_theme};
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

pub struct KassetteApp {
    pub(crate) db_path: PathBuf,
    pub(crate) db: LibraryDb,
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
    pub(crate) text_tool_presets: Vec<text_tools::TextToolPreset>,
    pub(crate) run_services: Vec<run_services::RunServiceEntry>,
    pub(crate) masstag_scripts: Vec<masstagger::MasstagScript>,
    pub(crate) layout_editing_mode: bool,
    pub(crate) always_on_top: bool,
    pub(crate) playlist_table_id: Option<egui::Id>,

    pub(crate) tree: Tree<PaneKind>,
    pub(crate) columns: Vec<ColumnSpec>,
    pub(crate) compiled_cols: Vec<Option<TitleFormat>>,
    pub(crate) status_pattern: TitleFormat,
    pub(crate) window_title_pattern: TitleFormat,
    pub(crate) current_window_title: String,

    pub(crate) audio_cfg: AudioChainConfig,
    pub(crate) locale: Locale,
    pub(crate) theme: ThemeConfig,
    pub(crate) active_tokens: ThemeTokens,
    pub(crate) last_effective_accent: [u8; 3],
    pub(crate) accent_transition: color_utils::AccentTransition,
    pub(crate) window_icon_accent: Option<[u8; 3]>,
    pub(crate) pending_icon_accent: Option<[u8; 3]>,
    pub(crate) adaptive_accent_rgb: Option<[u8; 3]>,
    pub(crate) backdrop: BackdropState,
    pub(crate) artist_art: ArtistArtState,
    pub(crate) backdrop_rendered: bool,
    pub(crate) seeking_ms: Option<u64>,
    pub(crate) last_live_seek: Instant,
    pub(crate) last_live_seek_ms: u64,

    pub(crate) artwork_cache: RefCell<ArtworkCache>,
    pub(crate) artwork_follow_selection: bool,
    pub(crate) artwork_fullscreen: ArtworkFullscreenState,
    pub(crate) lyrics: LyricsState,
    pub(crate) visualizers: VisualizerState,
    pub(crate) video_player: video_player::VideoPlayerState,
    pub(crate) mpv: mpv::MpvPlayer,
    pub(crate) gl_get_proc_address: Option<mpv::gl_renderer::GlGetProcAddress>,
    pub(crate) mini_deck: MiniDeckState,
    pub(crate) tag_draft: Option<TagEditDraft>,

    pub(crate) modals: ModalState,
    pub(crate) caches: UiCaches,
    pub(crate) radio: RadioState,

    pub(crate) console_log: Vec<String>,
    pub(crate) bg_tx: Sender<BgJobMsg>,
    pub(crate) bg_rx: Receiver<BgJobMsg>,
    pub(crate) scanning: bool,
    pub(crate) active_bg_jobs: usize,
    pub(crate) job_progress: std::sync::Arc<jobs::TaskProgressTracker>,
    pub(crate) converter_progress: Option<(usize, usize)>,

    pub(crate) db_writer: Option<DbWriter>,
    pub(crate) db_writer_join: Option<JoinHandle<()>>,
    pub(crate) art_worker_joins: Vec<JoinHandle<()>>,
    pub(crate) lastfm: LastfmConfig,
    pub(crate) lastfm_status: LastfmUiStatus,
    pub(crate) listenbrainz: ListenBrainzConfig,
    pub(crate) lb_status: LbUiStatus,
    pub(crate) lb_tracker: ScrobbleTracker,
    pub(crate) lb_tx: Option<Sender<LbCmd>>,
    pub(crate) lb_join: Option<JoinHandle<()>>,
    pub(crate) discord_rpc: DiscordRpcConfig,
    pub(crate) discord_tx: Option<Sender<DiscordCmd>>,
    pub(crate) discord_join: Option<JoinHandle<()>>,
    pub(crate) last_discord_sig: Option<(Option<TrackId>, rb_core::PlaybackState, Option<String>, u64)>,
    pub(crate) acoustid: AcoustIdConfig,
    pub(crate) discogs: DiscogsConfig,
    pub(crate) ytdlp: YtdlpConfig,
    pub(crate) yt_session: YoutubeSessionState,
    pub(crate) scrobble_tracker: ScrobbleTracker,
    pub(crate) scrobble_tx: Option<Sender<ScrobbleCmd>>,
    pub(crate) scrobble_join: Option<JoinHandle<()>>,
    pub(crate) sleep_timer: scheduler::SleepTimerState,
    pub(crate) remote: remote::RemoteRuntime,
    pub(crate) ipc_rx: Option<std::sync::mpsc::Receiver<Vec<PathBuf>>>,
    pub(crate) corrupt_ui_state_backup: Option<String>,
}

impl KassetteApp {
    pub(crate) fn write_db_sync<T: Send + 'static>(
        &mut self,
        f: impl FnOnce(&mut LibraryDb) -> Result<T, rb_library::LibraryError> + Send + 'static,
    ) -> Result<T, rb_library::LibraryError> {
        if let Some(ref writer) = self.db_writer {
            writer.exec_sync(f)
        } else {
            f(&mut self.db)
        }
    }

    pub(crate) fn resolved_effective_accent(&self) -> [u8; 3] {
        if self.theme.adaptive_accent
            && let Some(rgb) = self.adaptive_accent_rgb
        {
            return rgb;
        }
        if self.theme.accent_from_background
            && matches!(
                self.theme.background_mode,
                theme::WorkspaceBackdropMode::CustomImage | theme::WorkspaceBackdropMode::ArtistArt
            )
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
            self.playlist.primary_row = rows.first().copied();
            self.playlist.selection_anchor = self.playlist.primary_row;
            self.playlist.selected_rows.replace(rows.into_iter().collect());
            if !self.tag_draft.as_ref().is_some_and(|d| d.dirty) {
                self.tag_draft = None;
            }
        }
        let ids = self.selected_track_ids();
        if ids.is_empty() {
            return;
        }
        self.modals.properties_ids = ids;
        self.modals.properties_open = true;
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

    pub(crate) fn ensure_insights(&mut self) {
        self.views
            .ensure_insights(&mut self.catalog, &self.db, &self.db_path, &self.bg_tx);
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
        let Some(mut track) = self.get_track(tid).cloned() else {
            return;
        };
        if track.is_stream() {
            let Some(local_path) = self.yt_session.has_local_cached_audio(tid) else {
                return;
            };
            track.path = std::path::PathBuf::from(local_path);
        }
        if let Some(ref writer) = self.db_writer {
            self.caches.waveform_pending.insert(tid);
            jobs::spawn_load_waveform(
                self.db_path.clone(),
                writer.clone(),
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
            self.adaptive_accent_rgb = dom;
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
            self.audio.metrics.position_ms()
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

impl eframe::App for KassetteApp {
    fn auto_save_interval(&self) -> Duration {
        Duration::from_secs(10)
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.save_persisted_state(storage);
    }

    fn on_exit(&mut self, gl: Option<&glow::Context>) {
        self.mpv.shutdown(gl);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.os_drop_consumed = false;
        self.os_drop_frame = self.os_drop.poll(&ctx);
        self.clamp_startup_window(&ctx);

        self.artwork_cache.borrow_mut().begin_frame();
        self.artist_art.begin_frame();
        self.catalog.cell_cache.borrow_mut().begin_frame();
        self.mpv.prepare_frame(frame);
        if let Some(mut init_cb) = self.mpv.ensure_gl_init_callback() {
            init_cb.rect = egui::Rect::from_min_size(ctx.content_rect().min, egui::Vec2::splat(1.0));
            ctx.layer_painter(egui::LayerId::background()).add(init_cb);
            ctx.request_repaint();
        }
        events::poll_external_events(self, &ctx);
        self.poll_bg_jobs(&ctx);
        if !self.mpv.is_active() {
            self.video_player.sync_frame(
                &ctx,
                self.playback.playing_track_id,
                self.audio.metrics.position_ms(),
                self.audio.metrics.state(),
            );
        }
        actions::handle_shortcuts(self, &ctx);

        let eff_artist_dir = self.effective_artist_art_folder();
        self.artist_art
            .sync_folder(eff_artist_dir.is_dir().then_some(&eff_artist_dir), &self.bg_tx);
        let playing_track_ref = self
            .playback
            .playing_track_id
            .and_then(|tid| self.catalog.get(tid));
        self.backdrop.sync(
            &ctx,
            &self.theme,
            playing_track_ref,
            &mut self.artist_art,
            &self.bg_tx,
        );

        let target_accent = self.resolved_effective_accent();
        let (effective_accent, accent_animating) =
            self.accent_transition.step(target_accent, Instant::now());
        if effective_accent != self.last_effective_accent {
            self.last_effective_accent = effective_accent;
            self.active_tokens = apply_theme(&ctx, &self.theme, Some(effective_accent));
        }
        if accent_animating {
            ctx.request_repaint();
        }
        if self.window_icon_accent != Some(target_accent)
            && self.pending_icon_accent != Some(target_accent)
        {
            self.pending_icon_accent = Some(target_accent);
            jobs::spawn_build_accent_icons(target_accent, self.bg_tx.clone());
        }
        let tokens = self.active_tokens;

        let is_playing = self.active_playback_state() == PlaybackState::Playing;
        let (has_spec, has_vu, reactive_active, bass_backdrop, border_col) =
            self.sync_spectrum_and_reactive_glow(is_playing, effective_accent);
        handle_window_resize_edges(&ctx, border_col);

        if self.mini_deck.active {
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
                    let mut behavior = KassetteTileBehavior {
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
        self.schedule_frame_repaint(&ctx, is_playing, has_spec, has_vu, reactive_active);
    }
}
