mod appearance;
mod backdrop;
mod columns;
mod equalizer;
mod lastfm;
mod library;
mod playback;
mod presence;
mod remote;
mod section;
mod shortcuts;

use crate::ColumnSpec;
use crate::audio_config::AudioChainConfig;
use crate::i18n::{Locale, t};
use crate::jobs::LbUiStatus;
use crate::lastfm_ui::LastfmUiStatus;
use crate::playback::PlaybackController;
use crate::remote::RemoteRuntime;
use crate::shortcuts::{ShortcutAction, ShortcutCombo, default_shortcuts};
use crate::run_services::RunServiceEntry;
use crate::theme::{KassetteScrollAreaExt, ThemeConfig, ThemeTokens};
use eframe::egui;
use rb_audio::dsp::{CrossfeedConfig, DownmixMode, DspKind, EqConfig, ParametricEqConfig, SkipSilenceConfig};
use rb_audio::{DitherMode, OutputMode, TrackCrossfadeConfig};
use rb_core::{PlaybackOrder, ReplayGainMode};
use rb_services::acoustid::AcoustIdConfig;
use rb_services::discord_rpc::DiscordRpcConfig;
use rb_services::discogs::DiscogsConfig;
use rb_services::lastfm::LastfmConfig;
use rb_services::listenbrainz::ListenBrainzConfig;
use rb_services::tools_install::ExternalToolStatus;
use rb_services::ytdlp::YtdlpConfig;
use section::pref_tree_row;
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PrefTab {
    #[default]
    Playback,
    Output,
    Equalizer,
    Columns,
    Appearance,
    Backdrop,
    Shortcuts,
    Library,
    AcoustId,
    Discogs,
    Lastfm,
    Presence,
    Remote,
    Ytdlp,
    ExternalTools,
}

impl PrefTab {
    pub(crate) fn page_title(self) -> &'static str {
        match self {
            Self::Appearance => t("prefs.tree_theme_interface"),
            Self::Backdrop => t("prefs.tree_backdrop_art"),
            Self::Columns => t("prefs.tree_playlist_view"),
            Self::Shortcuts => t("prefs.tree_shortcuts"),
            Self::Library => t("prefs.tree_library"),
            Self::Playback => t("prefs.tree_playback"),
            Self::Equalizer => t("prefs.tree_dsp_manager"),
            Self::Output => t("prefs.tree_output"),
            Self::AcoustId => t("prefs.tree_acoustid"),
            Self::Discogs => t("prefs.tree_discogs"),
            Self::Lastfm => t("prefs.tree_lastfm"),
            Self::Presence => t("prefs.tree_presence"),
            Self::Remote => t("prefs.tree_remote"),
            Self::Ytdlp => t("prefs.tree_ytdlp"),
            Self::ExternalTools => t("prefs.tree_external_tools"),
        }
    }

    fn can_reset(self) -> bool {
        matches!(
            self,
            Self::Appearance
                | Self::Backdrop
                | Self::Columns
                | Self::Shortcuts
                | Self::Playback
                | Self::Equalizer
                | Self::Output
        )
    }
}

#[derive(Default)]
pub struct PreferencesState {
    pub open: bool,
    pub tab: PrefTab,
    pub available_devices: Vec<String>,
    pub devices_loaded: bool,
    pub devices_loading: bool,
    pub new_col_title: String,
    pub new_col_pattern: String,
    pub pending_scale_commit_at: Option<std::time::Instant>,
    pub pending_blur_commit_at: Option<std::time::Instant>,
    pub capturing_shortcut: Option<ShortcutAction>,
    pub peq_import_error: Option<String>,
    pub tools_installing: bool,
    pub tools_install_status: Option<String>,
    pub cached_tools_status: Option<ExternalToolStatus>,
    pub cached_yt_cache_stats: Option<(usize, u64)>,
    pub tree_collapsed_display: bool,
    pub tree_collapsed_playback: bool,
    pub tree_collapsed_tools: bool,
}

#[derive(Default)]
pub(crate) struct AudioPrefActions {
    pub(crate) set_output_config: Option<(Option<String>, OutputMode)>,
    pub(crate) refresh_devices: bool,
    pub(crate) eq_changed: bool,
    pub(crate) peq_changed: bool,
    pub(crate) crossfeed_changed: bool,
    pub(crate) skip_silence_changed: bool,
    pub(crate) downmix_changed: bool,
    pub(crate) dsp_order_changed: bool,
    pub(crate) limiter_changed: bool,
    pub(crate) dither_changed: bool,
    pub(crate) track_crossfade_changed: bool,
    pub(crate) requeue_next: bool,
    pub(crate) import_autoeq: bool,
}

#[derive(Default)]
pub(crate) struct UiPrefActions {
    pub(crate) locale_changed: Option<Locale>,
    pub(crate) columns_changed: bool,
    pub(crate) theme_changed: bool,
    pub(crate) pick_background_image: bool,
    pub(crate) pick_artist_art_folder: bool,
    pub(crate) open_artist_art_folder: bool,
    pub(crate) fetch_missing_artist_art: bool,
    pub(crate) cancel_artist_art_batch: bool,
}

#[derive(Default)]
pub(crate) struct LibraryPrefActions {
    pub(crate) pick_add_root: bool,
    pub(crate) remove_root: Option<PathBuf>,
    pub(crate) rescan_now: bool,
    pub(crate) pick_fpcalc_binary: bool,
    pub(crate) identify_unlinked_library: bool,
}

#[derive(Default)]
pub(crate) struct LastfmPrefActions {
    pub(crate) cfg_changed: bool,
    pub(crate) start_auth: bool,
    pub(crate) poll_auth: bool,
    pub(crate) cancel_auth: bool,
    pub(crate) flush_now: bool,
}

#[derive(Default)]
pub(crate) struct YtdlpPrefActions {
    pub(crate) pick_binary: bool,
    pub(crate) pick_download_dir: bool,
    pub(crate) open_download_dir: bool,
    pub(crate) pick_cache_dir: bool,
    pub(crate) open_cache_dir: bool,
    pub(crate) clear_cache: bool,
    pub(crate) enforce_cache_limit: bool,
}

#[derive(Default)]
pub(crate) struct ToolsPrefActions {
    pub(crate) install_missing: bool,
    pub(crate) update_all: bool,
    pub(crate) open_folder: bool,
}

pub(crate) use presence::PresencePrefActions;

#[derive(Default)]
pub(crate) struct PrefActions {
    pub(crate) audio: AudioPrefActions,
    pub(crate) ui: UiPrefActions,
    pub(crate) library: LibraryPrefActions,
    pub(crate) lastfm: LastfmPrefActions,
    pub(crate) presence: PresencePrefActions,
    pub(crate) remote_restart: bool,
    pub(crate) ytdlp: YtdlpPrefActions,
    pub(crate) tools: ToolsPrefActions,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn show_preferences_window(
    ctx: &egui::Context,
    state: &mut PreferencesState,
    locale: &mut Locale,
    audio_cfg: &mut AudioChainConfig,
    playback: &mut PlaybackController,
    columns: &mut Vec<ColumnSpec>,
    theme: &mut ThemeConfig,
    shortcuts: &mut BTreeMap<ShortcutAction, ShortcutCombo>,
    roots: &[PathBuf],
    artist_art_dir: &std::path::Path,
    artist_art_stats: (usize, usize),
    artist_art_batch: Option<(usize, usize, usize)>,
    lastfm_cfg: &mut LastfmConfig,
    lastfm_status: &LastfmUiStatus,
    lb_cfg: &mut ListenBrainzConfig,
    lb_status: &mut LbUiStatus,
    discord_cfg: &mut DiscordRpcConfig,
    remote: &mut RemoteRuntime,
    acoustid_cfg: &mut AcoustIdConfig,
    discogs_cfg: &mut DiscogsConfig,
    ytdlp_cfg: &mut YtdlpConfig,
    run_services: &mut Vec<RunServiceEntry>,
    yt_cache_dir: &std::path::Path,
    tokens: &ThemeTokens,
) -> PrefActions {
    let mut actions = PrefActions::default();
    if !state.open {
        state.cached_tools_status = None;
        state.cached_yt_cache_stats = None;
        return actions;
    }

    let mut open = state.open;
    let mut request_close = false;
    let title = format!("{}: {}", t("prefs.title"), state.tab.page_title());
    crate::modals::show_themed_window(
        ctx,
        title,
        &mut open,
        tokens,
        [760.0, 530.0],
        true,
        Some("kassette_prefs_window"),
        |ui| {
            let avail_rect = ui.available_rect_before_wrap();
            // On sizing passes report a compact minimum so Resize stays shrinkable; on normal
            // frames reserve avail_rect.size() so the outer Window Frame covers the full body.
            let target_space = if ui.is_sizing_pass() {
                egui::vec2(460.0, 280.0).min(avail_rect.size())
            } else {
                avail_rect.size()
            };
            ui.allocate_space(target_space);

            let footer_h = 30.0_f32;
            let sep_gap = 8.0_f32;
            let body_bottom = (avail_rect.bottom() - footer_h - sep_gap).max(avail_rect.top() + 120.0);
            let tree_w = 192.0_f32.min((avail_rect.width() * 0.34).max(140.0));
            let col_gap = 10.0_f32;

            let tree_rect = egui::Rect::from_min_max(
                avail_rect.min,
                egui::pos2((avail_rect.left() + tree_w).min(avail_rect.right()), body_bottom),
            );
            let content_rect = egui::Rect::from_min_max(
                egui::pos2(
                    (tree_rect.right() + col_gap).min(avail_rect.right()),
                    avail_rect.top(),
                ),
                egui::pos2(avail_rect.right(), body_bottom),
            );
            let footer_rect = egui::Rect::from_min_max(
                egui::pos2(avail_rect.left(), (body_bottom + sep_gap).min(avail_rect.bottom())),
                avail_rect.max,
            );

            // Left foobar2000-style category tree sidebar
            let mut nav_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(tree_rect)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            nav_ui.set_clip_rect(tree_rect);
            egui::Frame::NONE
                .fill(tokens.bg_canvas)
                .stroke(egui::Stroke::new(1.0, tokens.border_subtle))
                .corner_radius(6.0)
                .inner_margin(egui::Margin::same(6))
                .show(&mut nav_ui, |ui| {
                    ui.set_min_size(egui::vec2(
                        (tree_rect.width() - 14.0).max(60.0),
                        (tree_rect.height() - 14.0).max(60.0),
                    ));
                    egui::ScrollArea::vertical()
                        .id_salt("prefs_nav_tree")
                        .auto_shrink([false, false])
                        .show_kassette(ui, |ui| {
                            draw_nav_tree(ui, state, tokens);
                        });
                });

            // Right structured settings canvas
            let mut content_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(content_rect)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            content_ui.set_clip_rect(content_rect);
            egui::ScrollArea::vertical()
                .id_salt(("prefs_page_scroll", state.tab as u8))
                .auto_shrink([false, false])
                .show_kassette(&mut content_ui, |ui| {
                    draw_active_page(
                        ui,
                        ctx,
                        state,
                        locale,
                        audio_cfg,
                        playback,
                        columns,
                        theme,
                        shortcuts,
                        roots,
                        artist_art_dir,
                        artist_art_stats,
                        artist_art_batch,
                        lastfm_cfg,
                        lastfm_status,
                        lb_cfg,
                        lb_status,
                        discord_cfg,
                        remote,
                        acoustid_cfg,
                        discogs_cfg,
                        ytdlp_cfg,
                        run_services,
                        yt_cache_dir,
                        tokens,
                        &mut actions,
                    );
                });

            // Footer bar (Reset page | Close)
            ui.painter().hline(
                avail_rect.left()..=avail_rect.right(),
                (body_bottom + 3.0).round(),
                egui::Stroke::new(1.0, tokens.border_subtle),
            );
            let mut footer_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(footer_rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            footer_ui.set_clip_rect(footer_rect);
            let can_reset = state.tab.can_reset();
            if footer_ui
                .add_enabled(can_reset, egui::Button::new(t("prefs.reset_page")))
                .clicked()
            {
                reset_active_page(
                    state,
                    audio_cfg,
                    playback,
                    columns,
                    theme,
                    shortcuts,
                    &mut actions,
                );
            }
            footer_ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_sized([84.0, 24.0], egui::Button::new(t("common.close")))
                    .clicked()
                {
                    request_close = true;
                }
            });
        },
    );

    if request_close {
        open = false;
    }
    state.open = open;
    actions
}

fn draw_nav_tree(ui: &mut egui::Ui, state: &mut PreferencesState, tokens: &ThemeTokens) {
    ui.spacing_mut().item_spacing.y = 2.0;

    let mut disp_expanded = !state.tree_collapsed_display;
    let disp_selected = state.tab == PrefTab::Appearance && state.tree_collapsed_display;
    if pref_tree_row(
        ui,
        tokens,
        t("prefs.tree_display"),
        disp_selected,
        0.0,
        Some(&mut disp_expanded),
    ) {
        state.tab = PrefTab::Appearance;
    }
    state.tree_collapsed_display = !disp_expanded;
    if disp_expanded {
        if pref_tree_row(
            ui,
            tokens,
            t("prefs.tree_theme_interface"),
            state.tab == PrefTab::Appearance,
            14.0,
            None,
        ) {
            state.tab = PrefTab::Appearance;
        }
        if pref_tree_row(
            ui,
            tokens,
            t("prefs.tree_backdrop_art"),
            state.tab == PrefTab::Backdrop,
            14.0,
            None,
        ) {
            state.tab = PrefTab::Backdrop;
        }
        if pref_tree_row(
            ui,
            tokens,
            t("prefs.tree_playlist_view"),
            state.tab == PrefTab::Columns,
            14.0,
            None,
        ) {
            state.tab = PrefTab::Columns;
        }
    }

    if pref_tree_row(
        ui,
        tokens,
        t("prefs.tree_shortcuts"),
        state.tab == PrefTab::Shortcuts,
        0.0,
        None,
    ) {
        state.tab = PrefTab::Shortcuts;
    }

    if pref_tree_row(
        ui,
        tokens,
        t("prefs.tree_library"),
        state.tab == PrefTab::Library,
        0.0,
        None,
    ) {
        state.tab = PrefTab::Library;
    }

    let mut pb_expanded = !state.tree_collapsed_playback;
    if pref_tree_row(
        ui,
        tokens,
        t("prefs.tree_playback"),
        state.tab == PrefTab::Playback,
        0.0,
        Some(&mut pb_expanded),
    ) {
        state.tab = PrefTab::Playback;
    }
    state.tree_collapsed_playback = !pb_expanded;
    if pb_expanded {
        if pref_tree_row(
            ui,
            tokens,
            t("prefs.tree_dsp_manager"),
            state.tab == PrefTab::Equalizer,
            14.0,
            None,
        ) {
            state.tab = PrefTab::Equalizer;
        }
        if pref_tree_row(
            ui,
            tokens,
            t("prefs.tree_output"),
            state.tab == PrefTab::Output,
            14.0,
            None,
        ) {
            state.tab = PrefTab::Output;
        }
    }

    let mut tools_expanded = !state.tree_collapsed_tools;
    let tools_selected = state.tab == PrefTab::ExternalTools && state.tree_collapsed_tools;
    if pref_tree_row(
        ui,
        tokens,
        t("prefs.tree_tools"),
        tools_selected,
        0.0,
        Some(&mut tools_expanded),
    ) {
        state.tab = PrefTab::ExternalTools;
    }
    state.tree_collapsed_tools = !tools_expanded;
    if tools_expanded {
        if pref_tree_row(
            ui,
            tokens,
            t("prefs.tree_acoustid"),
            state.tab == PrefTab::AcoustId,
            14.0,
            None,
        ) {
            state.tab = PrefTab::AcoustId;
        }
        if pref_tree_row(
            ui,
            tokens,
            t("prefs.tree_discogs"),
            state.tab == PrefTab::Discogs,
            14.0,
            None,
        ) {
            state.tab = PrefTab::Discogs;
        }
        if pref_tree_row(
            ui,
            tokens,
            t("prefs.tree_lastfm"),
            state.tab == PrefTab::Lastfm,
            14.0,
            None,
        ) {
            state.tab = PrefTab::Lastfm;
        }
        if pref_tree_row(
            ui,
            tokens,
            t("prefs.tree_presence"),
            state.tab == PrefTab::Presence,
            14.0,
            None,
        ) {
            state.tab = PrefTab::Presence;
        }
        if pref_tree_row(
            ui,
            tokens,
            t("prefs.tree_remote"),
            state.tab == PrefTab::Remote,
            14.0,
            None,
        ) {
            state.tab = PrefTab::Remote;
        }
        if pref_tree_row(
            ui,
            tokens,
            t("prefs.tree_ytdlp"),
            state.tab == PrefTab::Ytdlp,
            14.0,
            None,
        ) {
            state.tab = PrefTab::Ytdlp;
        }
        if pref_tree_row(
            ui,
            tokens,
            t("prefs.tree_external_tools"),
            state.tab == PrefTab::ExternalTools,
            14.0,
            None,
        ) {
            state.tab = PrefTab::ExternalTools;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_active_page(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    state: &mut PreferencesState,
    locale: &mut Locale,
    audio_cfg: &mut AudioChainConfig,
    playback: &mut PlaybackController,
    columns: &mut Vec<ColumnSpec>,
    theme: &mut ThemeConfig,
    shortcuts: &mut BTreeMap<ShortcutAction, ShortcutCombo>,
    roots: &[PathBuf],
    artist_art_dir: &std::path::Path,
    artist_art_stats: (usize, usize),
    artist_art_batch: Option<(usize, usize, usize)>,
    lastfm_cfg: &mut LastfmConfig,
    lastfm_status: &LastfmUiStatus,
    lb_cfg: &mut ListenBrainzConfig,
    lb_status: &mut LbUiStatus,
    discord_cfg: &mut DiscordRpcConfig,
    remote: &mut RemoteRuntime,
    acoustid_cfg: &mut AcoustIdConfig,
    discogs_cfg: &mut DiscogsConfig,
    ytdlp_cfg: &mut YtdlpConfig,
    run_services: &mut Vec<RunServiceEntry>,
    yt_cache_dir: &std::path::Path,
    tokens: &ThemeTokens,
    actions: &mut PrefActions,
) {
    match state.tab {
        PrefTab::Playback => {
            playback::show_playback_tab(ui, audio_cfg, playback, tokens, &mut actions.audio);
        }
        PrefTab::Output => {
            playback::show_output_tab(ui, state, audio_cfg, tokens, &mut actions.audio);
        }
        PrefTab::Equalizer => {
            equalizer::show_equalizer_tab(ui, state, audio_cfg, tokens, &mut actions.audio);
        }
        PrefTab::Columns => {
            columns::show_columns_tab(ui, state, columns, tokens, &mut actions.ui);
        }
        PrefTab::Appearance => {
            appearance::show_appearance_tab(
                ui,
                ctx,
                state,
                locale,
                theme,
                tokens,
                &mut actions.ui,
            );
        }
        PrefTab::Backdrop => {
            backdrop::show_backdrop_art_tab(
                ui,
                ctx,
                state,
                theme,
                artist_art_dir,
                artist_art_stats,
                artist_art_batch,
                tokens,
                &mut actions.ui,
            );
        }
        PrefTab::Shortcuts => {
            shortcuts::show_shortcuts_tab(ui, ctx, state, shortcuts, tokens);
        }
        PrefTab::Library => {
            library::show_library_tab(ui, roots, tokens, &mut actions.library);
        }
        PrefTab::AcoustId => {
            library::show_acoustid_tab(ui, acoustid_cfg, tokens, &mut actions.library);
        }
        PrefTab::Discogs => {
            library::show_discogs_tab(ui, discogs_cfg, tokens);
        }
        PrefTab::Lastfm => {
            lastfm::show_lastfm_tab(ui, ctx, lastfm_cfg, lastfm_status, tokens, &mut actions.lastfm);
        }
        PrefTab::Presence => {
            presence::show_presence_tab(
                ui,
                ctx,
                lb_cfg,
                lb_status,
                discord_cfg,
                tokens,
                &mut actions.presence,
            );
        }
        PrefTab::Remote => {
            actions.remote_restart = remote::show_remote_tab(ui, ctx, remote, tokens);
        }
        PrefTab::Ytdlp => {
            library::show_ytdlp_tab(ui, state, ytdlp_cfg, yt_cache_dir, tokens, &mut actions.ytdlp);
        }
        PrefTab::ExternalTools => {
            library::show_external_tools_tab(
                ui,
                state,
                &ytdlp_cfg.ytdlp_path,
                run_services,
                tokens,
                &mut actions.tools,
            );
        }
    }
}

fn reset_active_page(
    state: &mut PreferencesState,
    audio_cfg: &mut AudioChainConfig,
    playback: &mut PlaybackController,
    columns: &mut Vec<ColumnSpec>,
    theme: &mut ThemeConfig,
    shortcuts: &mut BTreeMap<ShortcutAction, ShortcutCombo>,
    actions: &mut PrefActions,
) {
    let def_theme = ThemeConfig::default();
    match state.tab {
        PrefTab::Appearance => {
            theme.preset = def_theme.preset;
            theme.accent_rgb = def_theme.accent_rgb;
            theme.adaptive_accent = def_theme.adaptive_accent;
            theme.audio_reactive_glow = def_theme.audio_reactive_glow;
            theme.dock_position = def_theme.dock_position;
            theme.row_height = def_theme.row_height;
            theme.font_scale = def_theme.font_scale;
            state.pending_scale_commit_at = None;
            actions.ui.theme_changed = true;
        }
        PrefTab::Backdrop => {
            theme.background_mode = def_theme.background_mode;
            theme.background_image_path = def_theme.background_image_path;
            theme.artist_art_folder = def_theme.artist_art_folder;
            theme.auto_fetch_artist_art = def_theme.auto_fetch_artist_art;
            theme.auto_fetch_artist_art_on_scan = def_theme.auto_fetch_artist_art_on_scan;
            theme.artist_slideshow_secs = def_theme.artist_slideshow_secs;
            theme.artist_fallback_to_album = def_theme.artist_fallback_to_album;
            theme.background_dim = def_theme.background_dim;
            theme.background_blur = def_theme.background_blur;
            theme.panel_opacity = def_theme.panel_opacity;
            theme.accent_from_background = def_theme.accent_from_background;
            theme.audio_reactive_backdrop = def_theme.audio_reactive_backdrop;
            state.pending_blur_commit_at = None;
            actions.ui.theme_changed = true;
        }
        PrefTab::Columns => {
            *columns = ColumnSpec::defaults();
            actions.ui.columns_changed = true;
        }
        PrefTab::Shortcuts => {
            *shortcuts = default_shortcuts();
            state.capturing_shortcut = None;
        }
        PrefTab::Playback => {
            playback.replay_gain_mode = ReplayGainMode::default();
            playback.rg_preamp_db = 0.0;
            playback.rg_prevent_clipping = true;
            playback.order = PlaybackOrder::default();
            audio_cfg.track_crossfade = TrackCrossfadeConfig::default();
            actions.audio.track_crossfade_changed = true;
        }
        PrefTab::Equalizer => {
            audio_cfg.eq_config = EqConfig::default();
            audio_cfg.parametric_eq = ParametricEqConfig::default();
            audio_cfg.crossfeed = CrossfeedConfig::default();
            audio_cfg.skip_silence = SkipSilenceConfig::default();
            audio_cfg.downmix_mode = DownmixMode::Off;
            audio_cfg.dsp_order = DspKind::DEFAULT_ORDER.to_vec();
            audio_cfg.limiter_enabled = false;
            actions.audio.eq_changed = true;
            actions.audio.peq_changed = true;
            actions.audio.crossfeed_changed = true;
            actions.audio.skip_silence_changed = true;
            actions.audio.downmix_changed = true;
            actions.audio.dsp_order_changed = true;
            actions.audio.limiter_changed = true;
        }
        PrefTab::Output => {
            audio_cfg.output_device = None;
            audio_cfg.output_mode = OutputMode::Shared;
            audio_cfg.dither_mode = DitherMode::Tpdf;
            actions.audio.set_output_config = Some((None, OutputMode::Shared));
            actions.audio.dither_changed = true;
        }
        PrefTab::Library
        | PrefTab::AcoustId
        | PrefTab::Discogs
        | PrefTab::Lastfm
        | PrefTab::Presence
        | PrefTab::Remote
        | PrefTab::Ytdlp
        | PrefTab::ExternalTools => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemePreset;

    #[test]
    fn reset_active_page_restores_defaults_without_touching_sibling_pages() {
        let mut state = PreferencesState::default();
        let mut audio_cfg = AudioChainConfig::default();
        let mut playback = PlaybackController::new(
            ReplayGainMode::Album,
            4.5,
            false,
            PlaybackOrder::ShuffleTracks,
            0.5,
            false,
            false,
            false,
        );
        let mut columns = vec![ColumnSpec {
            title: "Custom".into(),
            pattern: "%artist%".into(),
            width: 90.0,
        }];
        let mut theme = ThemeConfig {
            preset: ThemePreset::PaperLight,
            row_height: 30.0,
            font_scale: 1.3,
            background_dim: 0.9,
            ..ThemeConfig::default()
        };
        let mut shortcuts = BTreeMap::new();
        let mut actions = PrefActions::default();

        // Reset Appearance only — keeps Backdrop's background_dim untouched.
        state.tab = PrefTab::Appearance;
        reset_active_page(
            &mut state,
            &mut audio_cfg,
            &mut playback,
            &mut columns,
            &mut theme,
            &mut shortcuts,
            &mut actions,
        );
        assert_eq!(theme.preset, ThemePreset::default());
        assert_eq!(theme.row_height, ThemeConfig::default().row_height);
        assert!((theme.background_dim - 0.9).abs() < 1e-5);
        assert!(actions.ui.theme_changed);

        // Reset Columns & Shortcuts
        state.tab = PrefTab::Columns;
        reset_active_page(
            &mut state,
            &mut audio_cfg,
            &mut playback,
            &mut columns,
            &mut theme,
            &mut shortcuts,
            &mut actions,
        );
        assert_eq!(columns.len(), ColumnSpec::defaults().len());
        assert!(actions.ui.columns_changed);

        state.tab = PrefTab::Shortcuts;
        reset_active_page(
            &mut state,
            &mut audio_cfg,
            &mut playback,
            &mut columns,
            &mut theme,
            &mut shortcuts,
            &mut actions,
        );
        assert_eq!(shortcuts.len(), default_shortcuts().len());

        // Reset Playback
        state.tab = PrefTab::Playback;
        reset_active_page(
            &mut state,
            &mut audio_cfg,
            &mut playback,
            &mut columns,
            &mut theme,
            &mut shortcuts,
            &mut actions,
        );
        assert_eq!(playback.replay_gain_mode, ReplayGainMode::Off);
        assert_eq!(playback.order, PlaybackOrder::default());
        assert!(playback.rg_prevent_clipping);
        assert!(actions.audio.track_crossfade_changed);
    }

    #[test]
    fn preferences_window_renders_all_tree_pages_headless() {
        let ctx = egui::Context::default();
        let mut locale = Locale::En;
        let mut audio_cfg = AudioChainConfig::default();
        let mut playback = PlaybackController::new(
            ReplayGainMode::Off,
            0.0,
            true,
            PlaybackOrder::Default,
            0.8,
            false,
            false,
            false,
        );
        let mut columns = ColumnSpec::defaults();
        let mut theme = ThemeConfig::default();
        let mut shortcuts = default_shortcuts();
        let roots = vec![PathBuf::from("C:/Music")];
        let artist_dir = std::env::temp_dir();
        let mut lastfm_cfg = LastfmConfig::default();
        let lastfm_status = LastfmUiStatus::default();
        let mut lb_cfg = ListenBrainzConfig::default();
        let mut lb_status = LbUiStatus::default();
        let mut discord_cfg = DiscordRpcConfig::default();
        let mut remote = RemoteRuntime::new(Default::default());
        let mut acoustid_cfg = AcoustIdConfig::default();
        let mut discogs_cfg = DiscogsConfig::default();
        let mut ytdlp_cfg = YtdlpConfig::default();
        let mut run_services = crate::run_services::default_run_services();
        let yt_cache = std::env::temp_dir();
        let tokens = ThemeTokens::from_config(&theme, None);

        let all_tabs = [
            PrefTab::Appearance,
            PrefTab::Backdrop,
            PrefTab::Columns,
            PrefTab::Shortcuts,
            PrefTab::Library,
            PrefTab::Playback,
            PrefTab::Equalizer,
            PrefTab::Output,
            PrefTab::AcoustId,
            PrefTab::Discogs,
            PrefTab::Lastfm,
            PrefTab::Presence,
            PrefTab::Remote,
            PrefTab::Ytdlp,
            PrefTab::ExternalTools,
        ];

        for tab in all_tabs {
            let mut state = PreferencesState {
                open: true,
                tab,
                devices_loaded: true,
                ..PreferencesState::default()
            };
            ctx.begin_pass(egui::RawInput::default());
            let _actions = show_preferences_window(
                &ctx,
                &mut state,
                &mut locale,
                &mut audio_cfg,
                &mut playback,
                &mut columns,
                &mut theme,
                &mut shortcuts,
                &roots,
                &artist_dir,
                (0, 0),
                None,
                &mut lastfm_cfg,
                &lastfm_status,
                &mut lb_cfg,
                &mut lb_status,
                &mut discord_cfg,
                &mut remote,
                &mut acoustid_cfg,
                &mut discogs_cfg,
                &mut ytdlp_cfg,
                &mut run_services,
                &yt_cache,
                &tokens,
            );
            let mut out = ctx.end_pass();
            out.textures_delta.clear();
            assert!(!tab.page_title().is_empty());
        }
    }

    #[test]
    fn preferences_window_stays_at_default_size_across_frames_without_expanding() {
        let ctx = egui::Context::default();
        let mut locale = Locale::En;
        let mut audio_cfg = AudioChainConfig::default();
        let mut playback = PlaybackController::new(
            ReplayGainMode::Off,
            0.0,
            true,
            PlaybackOrder::Default,
            0.8,
            false,
            false,
            false,
        );
        let mut columns = ColumnSpec::defaults();
        let mut theme = ThemeConfig::default();
        let mut shortcuts = default_shortcuts();
        let roots = Vec::new();
        let artist_dir = std::env::temp_dir();
        let mut lastfm_cfg = LastfmConfig::default();
        let lastfm_status = LastfmUiStatus::default();
        let mut lb_cfg = ListenBrainzConfig::default();
        let mut lb_status = LbUiStatus::default();
        let mut discord_cfg = DiscordRpcConfig::default();
        let mut remote = RemoteRuntime::new(Default::default());
        let mut acoustid_cfg = AcoustIdConfig::default();
        let mut discogs_cfg = DiscogsConfig::default();
        let mut ytdlp_cfg = YtdlpConfig::default();
        let mut run_services = crate::run_services::default_run_services();
        let yt_cache = std::env::temp_dir();
        let tokens = ThemeTokens::from_config(&theme, None);
        let mut state = PreferencesState {
            open: true,
            tab: PrefTab::Playback,
            devices_loaded: true,
            ..PreferencesState::default()
        };

        let mut sizes = Vec::new();
        for _ in 0..10 {
            ctx.begin_pass(egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1920.0, 1080.0),
                )),
                ..Default::default()
            });
            let _ = show_preferences_window(
                &ctx,
                &mut state,
                &mut locale,
                &mut audio_cfg,
                &mut playback,
                &mut columns,
                &mut theme,
                &mut shortcuts,
                &roots,
                &artist_dir,
                (0, 0),
                None,
                &mut lastfm_cfg,
                &lastfm_status,
                &mut lb_cfg,
                &mut lb_status,
                &mut discord_cfg,
                &mut remote,
                &mut acoustid_cfg,
                &mut discogs_cfg,
                &mut ytdlp_cfg,
                &mut run_services,
                &yt_cache,
                &tokens,
            );
            let mut out = ctx.end_pass();
            out.textures_delta.clear();
            let win_rect = ctx.memory(|m| m.area_rect(egui::Id::unique("kassette_prefs_window")));
            if let Some(r) = win_rect {
                sizes.push(r.size());
            }
        }

        let last = sizes.last().copied().expect("preferences window rect");
        assert!(
            (last.x - 760.0).abs() <= 4.0 && (last.y - 530.0).abs() <= 4.0,
            "preferences window did not maintain 760x530 frame bounds: {sizes:?}"
        );
        if sizes.len() >= 3 {
            assert!(
                (sizes[sizes.len() - 1].x - sizes[1].x).abs() < 1.0
                    && (sizes[sizes.len() - 1].y - sizes[1].y).abs() < 1.0,
                "preferences window drifted across frames: {sizes:?}"
            );
        }
    }
}
