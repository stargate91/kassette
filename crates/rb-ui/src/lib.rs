mod abx;
mod acoustid;
mod actions;
mod album_cards;
mod app_lifecycle;
mod artist_art;
mod artist_fetch;
mod artwork_cache;
mod audio_config;
mod backdrop;
mod cassette_icon;
mod cell_cache;
mod color_utils;
mod command_palette;
mod events;
mod facets_state;
mod file_dialogs;
mod frame_helpers;
mod icons;
mod insights;
mod jobs;
mod lastfm;
mod library_catalog;
mod library_import;
mod library_tree;
mod library_watcher;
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
mod scrobble;
mod shortcuts;
mod state;
mod status_bar;
mod tag_draft;
mod theme;
mod tray;
mod visualizers;
mod widgets;
mod window_chrome;

pub use panes::PaneKind;
pub use state::ColumnSpec;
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
use jobs::{BgJobMsg, DbWriteMsg, ScrobbleCmd};
use lastfm::{LastfmConfig, LastfmUiStatus};
use scrobble::ScrobbleTracker;
use media_keys::OsMediaControls;
use menu_bar::draw_custom_titlebar;
use mini_deck::{MiniDeckState, draw_mini_deck};
use modals::{ModalState, handle_modals_and_dialogs};
use crate::library_catalog::LibraryCatalog;
use library_watcher::LibraryWatcherState;
use panes::KassetteTileBehavior;
use panes::lyrics::LyricsState;
use panes::radio::RadioState;
use playback::PlaybackController;
use playlist_state::PlaylistWorkspace;
use rb_audio::AudioEngine;
use rb_core::{PlaybackState, Track, TrackId};
use rb_library::LibraryDb;
use rb_titlefmt::{StyledSpan, TitleFormat};
use shortcuts::{ShortcutAction, ShortcutCombo};
use state::{FacetState, LibraryBrowserState, TagEditDraft, UiCaches};
use status_bar::draw_status_bar;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use theme::{ThemeTokens, apply_theme};
use tray::SystemTray;
use visualizers::VisualizerState;
use window_chrome::handle_window_resize_edges;

pub(crate) fn open_dir_in_os(dir: &std::path::Path) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = std::process::Command::new("explorer");
        c.arg(dir);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(dir);
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(dir);
        c
    };
    cmd.spawn().map(|_| ())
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
    pub(crate) playlist: PlaylistWorkspace,
    pub(crate) playback: PlaybackController,
    pub(crate) portable_mode: bool,

    pub(crate) browser: LibraryBrowserState,
    pub(crate) os_drop_consumed: bool,
    pub(crate) facets: FacetState,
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
    pub(crate) theme: ThemeConfig,
    pub(crate) active_tokens: ThemeTokens,
    pub(crate) last_effective_accent: [u8; 3],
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
    pub(crate) artwork_fullscreen: bool,
    pub(crate) artwork_fullscreen_theater: bool,
    pub(crate) artwork_fullscreen_os: bool,
    pub(crate) artwork_fullscreen_prev_maximized: bool,
    pub(crate) lyrics: LyricsState,
    pub(crate) visualizers: VisualizerState,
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
    pub(crate) converter_progress: Option<(usize, usize)>,

    pub(crate) db_writer_tx: Option<Sender<DbWriteMsg>>,
    pub(crate) db_writer_join: Option<JoinHandle<()>>,
    pub(crate) lastfm: LastfmConfig,
    pub(crate) lastfm_status: LastfmUiStatus,
    pub(crate) acoustid: acoustid::AcoustIdConfig,
    pub(crate) scrobble_tracker: ScrobbleTracker,
    pub(crate) scrobble_tx: Option<Sender<ScrobbleCmd>>,
    pub(crate) scrobble_join: Option<JoinHandle<()>>,
    pub(crate) ipc_rx: Option<std::sync::mpsc::Receiver<Vec<PathBuf>>>,
    pub(crate) corrupt_ui_state_backup: Option<String>,
}

impl KassetteApp {

    fn add_pane_to_tree(&mut self, kind: PaneKind) {
        panes::add_pane_in_tree(&mut self.tree, kind);
    }

    pub(crate) fn toggle_pane_kind(&mut self, kind: PaneKind) {
        panes::toggle_pane_in_tree(&mut self.tree, kind);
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
        if self.theme.accent_from_background
            && matches!(
                self.theme.background_mode,
                theme::WorkspaceBackdropMode::CustomImage | theme::WorkspaceBackdropMode::ArtistArt
            )
            && let Some(rgb) = self.backdrop.background_accent_rgb
        {
            return rgb;
        }
        if self.theme.adaptive_accent
            && let Some(rgb) = self.adaptive_accent_rgb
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
            .ensure_album_tree(self.browser.view_mode, &self.bg_tx);
    }

    pub(crate) fn ensure_album_cards(&mut self) {
        self.catalog.ensure_album_cards(&self.bg_tx);
    }

    pub(crate) fn ensure_insights(&mut self) {
        self.catalog
            .ensure_insights(&self.db, &self.db_path, &self.bg_tx);
    }

    pub(crate) fn ensure_waveform(&mut self, tid: TrackId) {
        if self.caches.waveform.contains_key(&tid) || self.caches.waveform_pending.contains(&tid) {
            return;
        }
        let Some(track) = self.get_track(tid).cloned() else {
            return;
        };
        self.caches.waveform_pending.insert(tid);
        jobs::spawn_load_waveform(self.db_path.clone(), track, self.bg_tx.clone());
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

    fn enqueue_db_write(&self, msg: DbWriteMsg, op: &str) -> bool {
        let Some(tx) = self.db_writer_tx.as_ref() else {
            return false;
        };
        match tx.send(msg) {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!(
                    "DB background writer channel closed during {op}; falling back to synchronous write: {e}"
                );
                false
            }
        }
    }

    pub(crate) fn record_completed_play(&mut self, play: crate::playback::CompletedPlay) {
        if let Some(tid) = play.track_id
            && !self.catalog.contains(tid)
        {
            return;
        }
        let now_unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let inc_tid = play.increment_track.then_some(play.track_id).flatten();
        let event = rb_library::PlayHistoryRecord {
            event_uid: play.event_uid,
            track_id: play.track_id,
            artist: play.artist,
            album_artist: play.album_artist,
            title: play.title,
            album: play.album,
            genre: play.genre,
            recording_mbid: play.recording_mbid,
            release_mbid: play.release_mbid,
            artist_mbids: play.artist_mbids,
            isrc: play.isrc,
            duration_ms: play.duration_ms,
            listened_ms: play.listened_ms,
            track_duration_ms: play.track_duration_ms,
            outcome: play.outcome.to_string(),
            codec: play.codec,
            sample_rate: play.sample_rate,
            bit_depth: play.bit_depth,
            played_at_unix: now_unix,
            source: play.source.to_string(),
            increment_track: play.increment_track,
        };
        let queued = self.enqueue_db_write(
            DbWriteMsg::RecordPlay(Box::new(event.clone())),
            "play history record",
        );
        if !queued && let Err(e) = self.db.record_play_event(&event) {
            tracing::warn!("Failed to record play event: {e}");
            return;
        }
        if let Some(tid) = inc_tid {
            self.catalog.increment_play_count_in_memory(tid, now_unix);
            self.playlist.mark_all_autoplaylists_stale();
        } else {
            self.catalog.invalidate_insights();
        }
    }

    pub(crate) fn reset_tracks_play_count(&mut self, ids: &[TrackId]) {
        let valid_ids: Vec<TrackId> = ids
            .iter()
            .copied()
            .filter(|tid| self.catalog.contains(*tid))
            .collect();
        if valid_ids.is_empty() {
            return;
        }
        let queued = self.enqueue_db_write(
            DbWriteMsg::ResetTracksPlayCount(valid_ids.clone()),
            "play count reset",
        );
        if !queued && let Err(e) = self.db.reset_tracks_play_count_batch(&valid_ids) {
            tracing::error!("Failed to reset play_count for {} track(s): {e}", valid_ids.len());
            self.log(format!("DB error resetting play count: {e}"));
            return;
        }
        self.catalog.reset_play_count_in_memory(&valid_ids);
        self.refresh_autoplaylists();
        self.rebuild_visible_rows();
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
        let queued = self.enqueue_db_write(
            DbWriteMsg::SetTracksRating(valid_ids.clone(), clamped),
            "rating update",
        );
        if !queued && let Err(e) = self.db.set_tracks_rating_batch(&valid_ids, clamped) {
            tracing::error!("Failed to update rating for {} track(s): {e}", valid_ids.len());
            self.log(format!("DB error updating rating: {e}"));
            return;
        }
        self.catalog.apply_rating_in_memory(&valid_ids, clamped);
        if clamped == Some(5) && self.lastfm.enabled && self.lastfm.auto_love_5star {
            for &tid in &valid_ids {
                if let Some(t) = self.get_track(tid)
                    && let Some(meta) = lastfm::extract_scrobble_meta(t)
                    && let Some(ref tx) = self.scrobble_tx
                {
                    let _ = tx.send(ScrobbleCmd::SetLove {
                        track_id: tid,
                        artist: meta.artist,
                        track: meta.track,
                        loved: true,
                    });
                }
            }
        }
        self.refresh_autoplaylists();
        self.rebuild_visible_rows();
    }

    pub(crate) fn is_track_loved(&self, tid: TrackId) -> bool {
        self.lastfm_status
            .loved_cache
            .is_some_and(|(id, loved)| id == tid && loved)
    }

    pub(crate) fn toggle_track_love(&mut self, tid: TrackId) {
        if !self.lastfm.is_connected() {
            return;
        }
        let Some(t) = self.get_track(tid) else {
            return;
        };
        let Some(meta) = lastfm::extract_scrobble_meta(t) else {
            self.log("Cannot love track on Last.fm: missing ARTIST or TITLE tag.");
            return;
        };
        let next_loved = !self.is_track_loved(tid);
        if let Some(ref tx) = self.scrobble_tx {
            let _ = tx.send(ScrobbleCmd::SetLove {
                track_id: tid,
                artist: meta.artist,
                track: meta.track,
                loved: next_loved,
            });
        }
    }

    pub(crate) fn log(&mut self, line: impl Into<String>) {
        self.console_log.push(line.into());
        if self.console_log.len() > 250 {
            self.console_log.drain(0..50);
        }
    }

    pub(crate) fn effective_artist_art_folder(&self) -> PathBuf {
        self.theme
            .artist_art_folder
            .as_ref()
            .filter(|p| !p.as_os_str().is_empty())
            .cloned()
            .unwrap_or_else(|| rb_library::artist_art::default_artist_art_folder(&self.db_path))
    }

    pub(crate) fn ensure_artist_art_folder_configured(&mut self) -> PathBuf {
        let dir = self.effective_artist_art_folder();
        if let Err(e) = std::fs::create_dir_all(&dir) {
            tracing::warn!("Failed to create artist art folder {}: {e}", dir.display());
            self.log(format!("Failed to create artist art folder: {e}"));
        }
        if self
            .theme
            .artist_art_folder
            .as_ref()
            .is_none_or(|p| p.as_os_str().is_empty())
        {
            self.theme.artist_art_folder = Some(dir.clone());
        }
        dir
    }

    pub(crate) fn save_artist_image_files(&mut self, artist: String, files: Vec<PathBuf>) {
        if artist.trim().is_empty() || files.is_empty() {
            return;
        }
        let root = self.ensure_artist_art_folder_configured();
        jobs::spawn_save_artist_images(root, artist, files, self.bg_tx.clone());
    }

    pub(crate) fn trigger_fetch_artist_art(&mut self, artist: String, auto: bool) {
        if !self.artist_art.begin_fetch(&artist, auto) {
            return;
        }
        let root = self.ensure_artist_art_folder_configured();
        if !auto {
            self.log(format!("Looking up artist photo for '{artist}'..."));
        }
        jobs::spawn_fetch_artist_art(root, artist, auto, self.bg_tx.clone());
    }

    pub(crate) fn open_artist_art_folder_in_os(&mut self) {
        let dir = self.ensure_artist_art_folder_configured();
        if let Err(e) = open_dir_in_os(&dir) {
            tracing::warn!("Failed to open artist art folder {}: {e}", dir.display());
            self.log(format!("Failed to open artist art folder: {e}"));
        }
    }

    pub(crate) fn toggle_queue_view(&mut self) {
        if self.is_pane_visible(PaneKind::Queue) {
            self.close_pane_kind(PaneKind::Queue);
            self.modals.queue_popover_open = false;
        } else if self.has_pane(PaneKind::Queue) {
            self.focus_or_open_pane(PaneKind::Queue);
        } else {
            self.modals.queue_popover_open = !self.modals.queue_popover_open;
        }
    }
}

impl eframe::App for KassetteApp {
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
        self.artist_art.begin_frame();
        self.catalog.cell_cache.borrow_mut().begin_frame();
        events::poll_external_events(self, &ctx);
        self.poll_bg_jobs(&ctx);
        shortcuts::handle_shortcuts(self, &ctx);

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
            &self.artist_art,
            &self.bg_tx,
        );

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
