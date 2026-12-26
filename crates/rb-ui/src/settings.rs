use crate::album_cards::{AlbumSortMode, ArtistSortMode, GridEntityMode};
use crate::audio_config::AudioChainConfig;
use crate::auto_dj::AutoDjConfig;
use crate::facets_state::default_facet_patterns;
use crate::i18n::Locale;
use crate::library_tree::LibraryViewMode;
use crate::modals::artwork_fullscreen::{TheaterFitMode, TheaterLayoutMode};
use crate::column_spec::ColumnSpec;
use crate::panes::{PaneKind, default_layout_tree};
use crate::shortcuts::{ShortcutAction, ShortcutCombo, default_shortcuts};
use crate::run_services::{RunServiceEntry, default_run_services};
use crate::text_tools::{TextToolPreset, default_text_tool_presets};
use crate::masstagger::{MasstagScript, default_masstag_scripts};
use crate::theme::ThemeConfig;
use crate::visualizers::{SpectrumStyle, VuMeterStyle};
use egui_tiles::Tree;
use rb_core::{PlaybackOrder, ReplayGainMode};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use tracing::error;

const UI_STATE_STORAGE_KEY: &str = "kassette_ui_state";
const CORRUPT_BACKUP_STORAGE_KEY: &str = "kassette_ui_state_corrupt_backup";
const COLUMNS_STORAGE_KEY: &str = "kassette_playlist_columns";

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct PersistedUiState {
    pub(crate) tree: Tree<PaneKind>,
    pub(crate) columns: Vec<ColumnSpec>,
    pub(crate) replay_gain_mode: ReplayGainMode,
    pub(crate) rg_preamp_db: f32,
    pub(crate) rg_prevent_clipping: bool,
    pub(crate) playback_order: PlaybackOrder,
    pub(crate) volume: f32,
    pub(crate) muted: bool,
    #[serde(flatten)]
    pub(crate) audio_cfg: AudioChainConfig,
    pub(crate) locale: Locale,
    pub(crate) theme: ThemeConfig,
    pub(crate) playback_follows_cursor: bool,
    pub(crate) cursor_follows_playback: bool,
    pub(crate) skip_query_enabled: bool,
    pub(crate) skip_query: String,
    pub(crate) auto_dj: AutoDjConfig,
    #[serde(default = "default_text_tool_presets")]
    pub(crate) text_tool_presets: Vec<TextToolPreset>,
    #[serde(default = "default_run_services")]
    pub(crate) run_services: Vec<RunServiceEntry>,
    #[serde(default = "default_masstag_scripts")]
    pub(crate) masstag_scripts: Vec<MasstagScript>,
    pub(crate) group_by_album: bool,
    pub(crate) collapsed_album_groups: BTreeSet<String>,
    pub(crate) grid_mode: GridEntityMode,
    pub(crate) album_grid_sort: AlbumSortMode,
    pub(crate) artist_grid_sort: ArtistSortMode,
    pub(crate) library_view_mode: LibraryViewMode,
    pub(crate) spectrum_style: SpectrumStyle,
    pub(crate) vu_meter_style: VuMeterStyle,
    pub(crate) lyrics_backdrop: bool,
    pub(crate) theater_layout_mode: TheaterLayoutMode,
    pub(crate) theater_fit_mode: TheaterFitMode,
    pub(crate) facet_patterns: Vec<String>,
    pub(crate) shortcuts: BTreeMap<ShortcutAction, ShortcutCombo>,
    pub(crate) lastfm: rb_services::lastfm::LastfmConfig,
    pub(crate) listenbrainz: rb_services::listenbrainz::ListenBrainzConfig,
    pub(crate) discord_rpc: rb_services::discord_rpc::DiscordRpcConfig,
    pub(crate) acoustid: rb_services::acoustid::AcoustIdConfig,
    pub(crate) discogs: rb_services::discogs::DiscogsConfig,
    pub(crate) ytdlp: rb_services::ytdlp::YtdlpConfig,
    pub(crate) http_control: rb_services::http_control::HttpControlConfig,
}

impl Default for PersistedUiState {
    fn default() -> Self {
        Self {
            tree: default_layout_tree(),
            columns: ColumnSpec::defaults(),
            replay_gain_mode: ReplayGainMode::Track,
            rg_preamp_db: 0.0,
            rg_prevent_clipping: true,
            playback_order: PlaybackOrder::Default,
            volume: 1.0,
            muted: false,
            audio_cfg: AudioChainConfig::default(),
            locale: Locale::default(),
            theme: ThemeConfig::default(),
            playback_follows_cursor: false,
            cursor_follows_playback: true,
            skip_query_enabled: false,
            skip_query: String::new(),
            auto_dj: AutoDjConfig::default(),
            text_tool_presets: default_text_tool_presets(),
            run_services: default_run_services(),
            masstag_scripts: default_masstag_scripts(),
            group_by_album: false,
            collapsed_album_groups: BTreeSet::new(),
            grid_mode: GridEntityMode::Albums,
            album_grid_sort: AlbumSortMode::Artist,
            artist_grid_sort: ArtistSortMode::Name,
            library_view_mode: LibraryViewMode::default(),
            spectrum_style: SpectrumStyle::default(),
            vu_meter_style: VuMeterStyle::default(),
            lyrics_backdrop: true,
            theater_layout_mode: TheaterLayoutMode::default(),
            theater_fit_mode: TheaterFitMode::default(),
            facet_patterns: default_facet_patterns(),
            shortcuts: default_shortcuts(),
            lastfm: rb_services::lastfm::LastfmConfig::default(),
            listenbrainz: rb_services::listenbrainz::ListenBrainzConfig::default(),
            discord_rpc: rb_services::discord_rpc::DiscordRpcConfig::default(),
            acoustid: rb_services::acoustid::AcoustIdConfig::default(),
            discogs: rb_services::discogs::DiscogsConfig::default(),
            ytdlp: rb_services::ytdlp::YtdlpConfig::default(),
            http_control: rb_services::http_control::HttpControlConfig::default(),
        }
    }
}

impl PersistedUiState {
    /// Loads persisted UI state from `storage`, preserving any corrupt payload as a backup
    /// and backfilling newly added default shortcuts.
    pub(crate) fn load_from_storage(
        storage: Option<&dyn eframe::Storage>,
        startup_logs: &mut Vec<String>,
    ) -> (Self, Option<String>) {
        let mut corrupt_backup = None;
        let mut parsed_primary = false;
        let mut state: Self = storage
            .and_then(|s| {
                let loaded = eframe::get_value::<Self>(s, UI_STATE_STORAGE_KEY);
                if loaded.is_some() {
                    parsed_primary = true;
                } else if let Some(raw) = s.get_string(UI_STATE_STORAGE_KEY) {
                    error!(
                        "Failed to deserialize persisted UI state ('{UI_STATE_STORAGE_KEY}'); backing up payload and resetting to defaults"
                    );
                    startup_logs.push(
                        "Warning: persisted UI state could not be parsed; saved backup and reset UI layout/settings to defaults.".to_string(),
                    );
                    corrupt_backup = Some(raw);
                }
                loaded
            })
            .unwrap_or_default();

        // Recover custom playlist columns independently if the full UI blob was reset or empty.
        if (!parsed_primary || state.columns.is_empty())
            && let Some(s) = storage
            && let Some(cols) = eframe::get_value::<Vec<ColumnSpec>>(s, COLUMNS_STORAGE_KEY)
            && !cols.is_empty()
        {
            state.columns = cols;
        }

        for (act, combo) in default_shortcuts() {
            state.shortcuts.entry(act).or_insert(combo);
        }
        (state, corrupt_backup)
    }

    pub(crate) fn save_to_storage(
        &self,
        storage: &mut dyn eframe::Storage,
        corrupt_backup: &mut Option<String>,
    ) {
        if let Some(bak) = corrupt_backup.take() {
            storage.set_string(CORRUPT_BACKUP_STORAGE_KEY, bak);
        }
        eframe::set_value(storage, COLUMNS_STORAGE_KEY, &self.columns);
        eframe::set_value(storage, UI_STATE_STORAGE_KEY, self);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    struct MemoryStorage(HashMap<String, String>);

    impl eframe::Storage for MemoryStorage {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }

        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.to_string(), value);
        }

        fn remove_string(&mut self, key: &str) {
            self.0.remove(key);
        }

        fn flush(&mut self) {}
    }

    #[test]
    fn roundtrips_persisted_state_and_backfills_missing_shortcuts() {
        let mut storage = MemoryStorage::default();
        let mut state = PersistedUiState {
            volume: 0.42,
            ..Default::default()
        };
        state.audio_cfg.limiter_enabled = true;
        state.shortcuts.remove(&ShortcutAction::EditTags);

        let mut backup = None;
        state.save_to_storage(&mut storage, &mut backup);

        let mut logs = Vec::new();
        let (loaded, corrupt) = PersistedUiState::load_from_storage(Some(&storage), &mut logs);
        assert!(corrupt.is_none());
        assert!(logs.is_empty());
        assert!((loaded.volume - 0.42).abs() < 1e-6);
        assert!(loaded.audio_cfg.limiter_enabled);
        assert!(loaded.shortcuts.contains_key(&ShortcutAction::EditTags));
    }

    #[test]
    fn corrupt_ui_state_is_backed_up_and_reset_to_defaults() {
        let mut storage = MemoryStorage::default();
        storage.0.insert(UI_STATE_STORAGE_KEY.into(), "{not valid json".into());

        let mut logs = Vec::new();
        let (loaded, mut corrupt) = PersistedUiState::load_from_storage(Some(&storage), &mut logs);
        assert_eq!(corrupt.as_deref(), Some("{not valid json"));
        assert_eq!(logs.len(), 1);

        loaded.save_to_storage(&mut storage, &mut corrupt);
        assert!(corrupt.is_none());
        assert_eq!(
            storage.0.get(CORRUPT_BACKUP_STORAGE_KEY).map(String::as_str),
            Some("{not valid json")
        );
    }

    #[test]
    fn restores_playlist_columns_even_if_primary_ui_state_fails_to_parse() {
        let mut storage = MemoryStorage::default();
        let custom_cols = vec![
            ColumnSpec {
                title: "Playing".into(),
                pattern: String::new(),
                width: 48.0,
            },
            ColumnSpec {
                title: "CustomTitle".into(),
                pattern: "%title%".into(),
                width: 333.0,
            },
        ];
        let state = PersistedUiState {
            columns: custom_cols.clone(),
            ..Default::default()
        };
        let mut backup = None;
        state.save_to_storage(&mut storage, &mut backup);

        // Simulate corrupt primary payload while keeping the dedicated columns key intact.
        storage.0.insert(UI_STATE_STORAGE_KEY.into(), "{corrupt".into());
        let mut logs = Vec::new();
        let (loaded, _) = PersistedUiState::load_from_storage(Some(&storage), &mut logs);
        assert_eq!(loaded.columns.len(), 2);
        assert_eq!(loaded.columns[1].title, "CustomTitle");
        assert!((loaded.columns[1].width - 333.0).abs() < 1e-3);
    }
}

