mod appearance;
mod columns;
mod equalizer;
mod lastfm;
mod library;
mod playback;
mod shortcuts;

use crate::ColumnSpec;
use crate::audio_config::AudioChainConfig;
use crate::i18n::{Locale, t};
use crate::lastfm_ui::LastfmUiStatus;
use crate::playback::PlaybackController;
use crate::shortcuts::{ShortcutAction, ShortcutCombo};
use crate::theme::{ThemeConfig, ThemeTokens};
use eframe::egui;
use rb_audio::OutputMode;
use rb_services::acoustid::AcoustIdConfig;
use rb_services::lastfm::LastfmConfig;
use rb_services::tools_install::ExternalToolStatus;
use rb_services::ytdlp::YtdlpConfig;
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PrefTab {
    #[default]
    Playback,
    Equalizer,
    Columns,
    Appearance,
    Shortcuts,
    Library,
    Lastfm,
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
    crate::modals::show_themed_window(
        ctx,
        t("prefs.title"),
        &mut open,
        tokens,
        [640.0, 500.0],
        true,
        None,
        |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut state.tab, PrefTab::Playback, t("prefs.tab_playback"));
                ui.selectable_value(&mut state.tab, PrefTab::Equalizer, t("prefs.tab_equalizer"));
                ui.selectable_value(&mut state.tab, PrefTab::Columns, t("prefs.tab_columns"));
                ui.selectable_value(
                    &mut state.tab,
                    PrefTab::Appearance,
                    t("prefs.tab_appearance"),
                );
                ui.selectable_value(&mut state.tab, PrefTab::Shortcuts, t("prefs.tab_shortcuts"));
                ui.selectable_value(&mut state.tab, PrefTab::Library, t("prefs.tab_library"));
                ui.selectable_value(&mut state.tab, PrefTab::Lastfm, t("prefs.tab_lastfm"));
            });
            ui.separator();

            match state.tab {
                PrefTab::Playback => {
                    playback::show_playback_tab(ui, state, audio_cfg, playback, &mut actions.audio);
                }
                PrefTab::Equalizer => {
                    equalizer::show_equalizer_tab(
                        ui,
                        state,
                        audio_cfg,
                        tokens,
                        &mut actions.audio,
                    );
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
                        artist_art_dir,
                        artist_art_stats,
                        artist_art_batch,
                        tokens,
                        &mut actions.ui,
                    );
                }
                PrefTab::Shortcuts => {
                    shortcuts::show_shortcuts_tab(ui, ctx, state, shortcuts);
                }
                PrefTab::Library => {
                    library::show_library_tab(
                        ui,
                        state,
                        roots,
                        acoustid_cfg,
                        ytdlp_cfg,
                        yt_cache_dir,
                        tokens,
                        &mut actions,
                    );
                }
                PrefTab::Lastfm => {
                    lastfm::show_lastfm_tab(
                        ui,
                        ctx,
                        lastfm_cfg,
                        lastfm_status,
                        tokens,
                        &mut actions.lastfm,
                    );
                }
            }
        });

    state.open = open;
    actions
}

