mod appearance;
mod backdrop;
mod columns;
mod equalizer;
mod lastfm;
mod library;
mod playback;
mod section;
mod shortcuts;

use crate::ColumnSpec;
use crate::audio_config::AudioChainConfig;
use crate::i18n::{Locale, t};
use crate::lastfm_ui::LastfmUiStatus;
use crate::playback::PlaybackController;
use crate::shortcuts::{ShortcutAction, ShortcutCombo, default_shortcuts};
use crate::theme::{KassetteScrollAreaExt, ThemeConfig, ThemeTokens};
use eframe::egui;
use rb_audio::dsp::{CrossfeedConfig, DownmixMode, DspKind, EqConfig, ParametricEqConfig, SkipSilenceConfig};
use rb_audio::{DitherMode, OutputMode, TrackCrossfadeConfig};
use rb_core::{PlaybackOrder, ReplayGainMode};
use rb_services::acoustid::AcoustIdConfig;
use rb_services::lastfm::LastfmConfig;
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
    Lastfm,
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
            Self::Lastfm => t("prefs.tree_lastfm"),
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

#[derive(Default)]
pub(crate) struct PrefActions {
    pub(crate) audio: AudioPrefActions,
    pub(crate) ui: UiPrefActions,
    pub(crate) library: LibraryPrefActions,
    pub(crate) lastfm: LastfmPrefActions,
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
    acoustid_cfg: &mut AcoustIdConfig,
    ytdlp_cfg: &mut YtdlpConfig,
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
            let total_avail = ui.available_size();
            let footer_h = 34.0_f32;
            let body_h = (total_avail.y - footer_h - 8.0).max(180.0);
            let tree_w = 196.0_f32.min((total_avail.x * 0.32).max(150.0));
            let content_w = (total_avail.x - tree_w - 10.0).max(240.0);

            ui.allocate_ui_with_layout(
                egui::Vec2::new(total_avail.x, body_h),
                egui::Layout::left_to_right(egui::Align::Min),
                |ui| {
                    // Left foobar2000-style category tree sidebar
                    ui.allocate_ui_with_layout(
                        egui::Vec2::new(tree_w, body_h),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            egui::Frame::NONE
                                .fill(tokens.bg_canvas)
                                .stroke(egui::Stroke::new(1.0, tokens.border_subtle))
                                .corner_radius(6.0)
                                .inner_margin(egui::Margin::same(6))
                                .show(ui, |ui| {
                                    ui.set_min_height((body_h - 14.0).max(80.0));
                                    egui::ScrollArea::vertical()
                                        .id_salt("prefs_nav_tree")
                                        .auto_shrink([false, false])
                                        .show_kassette(ui, |ui| {
                                            draw_nav_tree(ui, state, tokens);
                                        });
                                });
                        },
                    );

                    ui.add_space(10.0);

                    // Right structured settings canvas
                    ui.allocate_ui_with_layout(
                        egui::Vec2::new(content_w, body_h),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt(("prefs_page_scroll", state.tab as u8))
                                .auto_shrink([false, false])
                                .show_kassette(ui, |ui| {
                                    ui.set_width(ui.available_width());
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
                                        acoustid_cfg,
                                        ytdlp_cfg,
                                        yt_cache_dir,
                                        tokens,
                                        &mut actions,
                                    );
                                });
                        },
                    );
                },
            );

            ui.separator();
            ui.horizontal(|ui| {
                let can_reset = state.tab.can_reset();
                if ui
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
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_sized([84.0, 24.0], egui::Button::new(t("common.close")))
                        .clicked()
                    {
                        request_close = true;
                    }
                });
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
    acoustid_cfg: &mut AcoustIdConfig,
    ytdlp_cfg: &mut YtdlpConfig,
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
        PrefTab::Lastfm => {
            lastfm::show_lastfm_tab(ui, ctx, lastfm_cfg, lastfm_status, tokens, &mut actions.lastfm);
        }
        PrefTab::Ytdlp => {
            library::show_ytdlp_tab(ui, state, ytdlp_cfg, yt_cache_dir, tokens, &mut actions.ytdlp);
        }
        PrefTab::ExternalTools => {
            library::show_external_tools_tab(
                ui,
                state,
                &ytdlp_cfg.ytdlp_path,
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
        PrefTab::Library | PrefTab::AcoustId | PrefTab::Lastfm | PrefTab::Ytdlp | PrefTab::ExternalTools => {}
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
        let mut acoustid_cfg = AcoustIdConfig::default();
        let mut ytdlp_cfg = YtdlpConfig::default();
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
            PrefTab::Lastfm,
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
                &mut acoustid_cfg,
                &mut ytdlp_cfg,
                &yt_cache,
                &tokens,
            );
            let mut out = ctx.end_pass();
            out.textures_delta.clear();
            assert!(!tab.page_title().is_empty());
        }
    }
}
