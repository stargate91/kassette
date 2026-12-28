use crate::album_cards::{AlbumSortMode, ArtistSortMode, GridEntityMode};
use crate::audio_config::AudioChainConfig;
use crate::facets_state::default_facet_patterns;
use crate::i18n::Locale;
use crate::library_tree::LibraryViewMode;
use crate::library_views::LibraryBrowserPaneMode;
use crate::modals::artwork_fullscreen::TheaterLayoutMode;
use crate::column_spec::ColumnSpec;
use crate::panes::{PaneKind, default_layout_tree};
use crate::shortcuts::{ShortcutAction, ShortcutCombo, default_shortcuts};
use crate::theme::ThemeConfig;
use crate::visualizers::VisualizerMode;
use egui_tiles::Tree;
use rb_core::{PlaybackOrder, ReplayGainMode};
use rb_library::{LibraryDb, LibraryError};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use tracing::error;

const UI_STATE_STORAGE_KEY: &str = "sonde_ui_state";
const LEGACY_UI_STATE_STORAGE_KEY: &str = "kassette_ui_state";
const CORRUPT_BACKUP_STORAGE_KEY: &str = "sonde_ui_state_corrupt_backup";
const COLUMNS_STORAGE_KEY: &str = "sonde_playlist_columns";
const LEGACY_COLUMNS_STORAGE_KEY: &str = "kassette_playlist_columns";
const ACCENT_V2_MIGRATED_KEY: &str = "accent_steel_cobalt_migrated_v1";
const ROW_STRIPING_DEFAULT_OFF_MIGRATED_KEY: &str = "row_striping_default_off_v1";
const LEGACY_MINT_ACCENT: [u8; 3] = [82, 214, 145];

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
    pub(crate) group_by_album: bool,
    pub(crate) collapsed_album_groups: BTreeSet<String>,
    pub(crate) library_pane_mode: LibraryBrowserPaneMode,
    pub(crate) grid_mode: GridEntityMode,
    pub(crate) album_grid_sort: AlbumSortMode,
    pub(crate) artist_grid_sort: ArtistSortMode,
    pub(crate) library_view_mode: LibraryViewMode,
    pub(crate) visualizer_mode: VisualizerMode,
    pub(crate) theater_layout_mode: TheaterLayoutMode,
    pub(crate) facet_patterns: Vec<String>,
    pub(crate) shortcuts: BTreeMap<ShortcutAction, ShortcutCombo>,
    pub(crate) lastfm: rb_services::lastfm::LastfmConfig,
    pub(crate) discord_rpc: rb_services::discord_rpc::DiscordRpcConfig,
    pub(crate) ytdlp: rb_services::ytdlp::YtdlpConfig,
    pub(crate) tools: rb_core::ExternalToolsConfig,
    pub(crate) active_playlist_id: Option<i64>,
    pub(crate) playlist_sort_col: Option<(String, String, bool)>,
    pub(crate) resume_track_id: Option<i64>,
    pub(crate) resume_position_ms: u64,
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
            group_by_album: false,
            collapsed_album_groups: BTreeSet::new(),
            library_pane_mode: LibraryBrowserPaneMode::default(),
            grid_mode: GridEntityMode::Albums,
            album_grid_sort: AlbumSortMode::Artist,
            artist_grid_sort: ArtistSortMode::Name,
            library_view_mode: LibraryViewMode::default(),
            visualizer_mode: VisualizerMode::default(),
            theater_layout_mode: TheaterLayoutMode::default(),
            facet_patterns: default_facet_patterns(),
            shortcuts: default_shortcuts(),
            lastfm: rb_services::lastfm::LastfmConfig::default(),
            discord_rpc: rb_services::discord_rpc::DiscordRpcConfig::default(),
            ytdlp: rb_services::ytdlp::YtdlpConfig::default(),
            tools: rb_core::ExternalToolsConfig::default(),
            active_playlist_id: None,
            playlist_sort_col: None,
            resume_track_id: None,
            resume_position_ms: 0,
        }
    }
}

impl PersistedUiState {
    /// Loads persisted UI state from SQLite `app_settings`, failing cleanly on SQLite read errors
    /// so transient DB read failures never overwrite persisted settings with defaults.
    pub(crate) fn load_from_db_checked(
        db: &LibraryDb,
        startup_logs: &mut Vec<String>,
    ) -> Result<(Self, Option<String>), LibraryError> {
        let mut corrupt_backup = None;
        let mut parsed_primary = false;

        let db_raw = match db.load_setting(UI_STATE_STORAGE_KEY)? {
            Some(raw) => Some(raw),
            None => db.load_setting(LEGACY_UI_STATE_STORAGE_KEY)?,
        };

        let mut state: Self = if let Some(raw) = db_raw {
            match serde_json::from_str::<Self>(&raw) {
                Ok(s) => {
                    parsed_primary = true;
                    s
                }
                Err(e) => {
                    error!(
                        "Failed to deserialize SQLite UI state ('{UI_STATE_STORAGE_KEY}'): {e}; backing up payload and resetting to defaults"
                    );
                    startup_logs.push(
                        "Warning: persisted UI state could not be parsed; saved backup and reset UI layout/settings to defaults.".to_string(),
                    );
                    corrupt_backup = Some(raw);
                    Self::default()
                }
            }
        } else {
            Self::default()
        };

        // Recover custom playlist columns independently if the primary UI payload was reset or empty.
        if !parsed_primary || state.columns.is_empty() {
            let raw_cols = match db.load_setting(COLUMNS_STORAGE_KEY) {
                Ok(Some(raw)) => Ok(Some(raw)),
                Ok(None) => db.load_setting(LEGACY_COLUMNS_STORAGE_KEY),
                Err(e) => Err(e),
            };
            let db_cols = match raw_cols {
                Ok(Some(raw)) => match serde_json::from_str::<Vec<ColumnSpec>>(&raw) {
                    Ok(cols) => (!cols.is_empty()).then_some(cols),
                    Err(e) => {
                        tracing::warn!(
                            "Failed to parse persisted playlist columns ('{COLUMNS_STORAGE_KEY}'): {e}"
                        );
                        None
                    }
                },
                Ok(None) => None,
                Err(e) => {
                    tracing::warn!("Failed reading '{COLUMNS_STORAGE_KEY}' from SQLite: {e}");
                    None
                }
            };
            if let Some(cols) = db_cols {
                state.columns = cols;
            }
        }

        for (act, combo) in default_shortcuts() {
            state.shortcuts.entry(act).or_insert(combo);
        }

        if state.tools.ytdlp_path.trim().is_empty() && !state.ytdlp.ytdlp_path.trim().is_empty() {
            state.tools.ytdlp_path = state.ytdlp.ytdlp_path.clone();
        } else if state.ytdlp.ytdlp_path.trim().is_empty()
            && !state.tools.ytdlp_path.trim().is_empty()
        {
            state.ytdlp.ytdlp_path = state.tools.ytdlp_path.clone();
        }

        if parsed_primary
            && state.theme.accent_rgb == LEGACY_MINT_ACCENT
            && matches!(
                state.theme.preset,
                crate::theme::ThemePreset::GraphiteBlack | crate::theme::ThemePreset::SondeMidnight
            )
        {
            match db.load_setting(ACCENT_V2_MIGRATED_KEY) {
                Ok(flag) if flag.as_deref() != Some("1") => {
                    state.theme.accent_rgb = state.theme.preset.default_accent();
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!(
                        "Failed reading '{ACCENT_V2_MIGRATED_KEY}' from SQLite; skipping accent migration: {e}"
                    );
                }
            }
        }
        if parsed_primary && state.theme.alternating_row_bg {
            match db.load_setting(ROW_STRIPING_DEFAULT_OFF_MIGRATED_KEY) {
                Ok(flag) if flag.as_deref() != Some("1") => {
                    state.theme.alternating_row_bg = false;
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!(
                        "Failed reading '{ROW_STRIPING_DEFAULT_OFF_MIGRATED_KEY}' from SQLite; skipping row striping migration: {e}"
                    );
                }
            }
        }
        Ok((state, corrupt_backup))
    }

    #[cfg(test)]
    pub(crate) fn load_from_db(
        db: &LibraryDb,
        startup_logs: &mut Vec<String>,
    ) -> (Self, Option<String>) {
        match Self::load_from_db_checked(db, startup_logs) {
            Ok(pair) => pair,
            Err(e) => {
                error!("Failed reading '{UI_STATE_STORAGE_KEY}' from SQLite: {e}");
                startup_logs.push(format!(
                    "Warning: failed to load persisted UI state from database ({e}); using defaults."
                ));
                (Self::default(), None)
            }
        }
    }

    pub(crate) fn save_to_db(
        &self,
        db: &mut LibraryDb,
        corrupt_backup: &mut Option<String>,
    ) -> Result<(), LibraryError> {
        let state_json = serde_json::to_string(self).map_err(|e| {
            LibraryError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e))
        })?;
        let cols_json = serde_json::to_string(&self.columns).map_err(|e| {
            LibraryError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e))
        })?;
        let mut entries: Vec<(&str, &str)> = Vec::with_capacity(5);
        if let Some(ref bak) = *corrupt_backup {
            entries.push((CORRUPT_BACKUP_STORAGE_KEY, bak.as_str()));
        }
        entries.push((COLUMNS_STORAGE_KEY, cols_json.as_str()));
        entries.push((UI_STATE_STORAGE_KEY, state_json.as_str()));
        entries.push((ACCENT_V2_MIGRATED_KEY, "1"));
        entries.push((ROW_STRIPING_DEFAULT_OFF_MIGRATED_KEY, "1"));
        db.save_settings_batch(&entries)?;
        *corrupt_backup = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_persisted_state_in_db_and_backfills_missing_shortcuts() {
        let mut db = LibraryDb::open_in_memory().unwrap();
        let mut state = PersistedUiState {
            volume: 0.42,
            active_playlist_id: Some(7),
            playlist_sort_col: Some(("Title".into(), "%title%".into(), true)),
            resume_track_id: Some(42),
            resume_position_ms: 12_345,
            ..Default::default()
        };
        state.audio_cfg.limiter_enabled = true;
        state.shortcuts.remove(&ShortcutAction::EditTags);

        let mut backup = None;
        state.save_to_db(&mut db, &mut backup).unwrap();

        let mut logs = Vec::new();
        let (loaded, corrupt) = PersistedUiState::load_from_db(&db, &mut logs);
        assert!(corrupt.is_none());
        assert!(logs.is_empty());
        assert!((loaded.volume - 0.42).abs() < 1e-6);
        assert!(loaded.audio_cfg.limiter_enabled);
        assert!(loaded.shortcuts.contains_key(&ShortcutAction::EditTags));
        assert_eq!(loaded.active_playlist_id, Some(7));
        assert_eq!(
            loaded.playlist_sort_col,
            Some(("Title".into(), "%title%".into(), true))
        );
        assert_eq!(loaded.resume_track_id, Some(42));
        assert_eq!(loaded.resume_position_ms, 12_345);
    }

    #[test]
    fn corrupt_ui_state_in_db_is_backed_up_and_reset_to_defaults() {
        let mut db = LibraryDb::open_in_memory().unwrap();
        db.save_settings_batch(&[(UI_STATE_STORAGE_KEY, "{not valid json")])
            .unwrap();

        let mut logs = Vec::new();
        let (loaded, mut corrupt) = PersistedUiState::load_from_db(&db, &mut logs);
        assert_eq!(corrupt.as_deref(), Some("{not valid json"));
        assert_eq!(logs.len(), 1);

        loaded.save_to_db(&mut db, &mut corrupt).unwrap();
        assert!(corrupt.is_none());
        assert_eq!(
            db.load_setting(CORRUPT_BACKUP_STORAGE_KEY)
                .unwrap()
                .as_deref(),
            Some("{not valid json")
        );
    }

    #[test]
    fn restores_playlist_columns_even_if_primary_ui_state_fails_to_parse() {
        let mut db = LibraryDb::open_in_memory().unwrap();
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
            columns: custom_cols,
            ..Default::default()
        };
        let mut backup = None;
        state.save_to_db(&mut db, &mut backup).unwrap();

        // Simulate corrupt primary payload while keeping the dedicated columns key intact.
        db.save_settings_batch(&[(UI_STATE_STORAGE_KEY, "{corrupt")])
            .unwrap();
        let mut logs = Vec::new();
        let (loaded, _) = PersistedUiState::load_from_db(&db, &mut logs);
        assert_eq!(loaded.columns.len(), 2);
        assert_eq!(loaded.columns[1].title, "CustomTitle");
        assert!((loaded.columns[1].width - 333.0).abs() < 1e-3);
    }

    #[test]
    fn migrates_legacy_green_default_once_while_preserving_subsequent_user_choice() {
        let mut db = LibraryDb::open_in_memory().unwrap();
        let mut legacy = PersistedUiState::default();
        legacy.theme.preset = crate::theme::ThemePreset::GraphiteBlack;
        legacy.theme.accent_rgb = LEGACY_MINT_ACCENT;
        let json = serde_json::to_string(&legacy).unwrap();
        db.save_settings_batch(&[(UI_STATE_STORAGE_KEY, json.as_str())])
            .unwrap();

        let mut logs = Vec::new();
        let (mut loaded, _) = PersistedUiState::load_from_db(&db, &mut logs);
        assert_eq!(loaded.theme.accent_rgb, [58, 102, 152]);

        // Once saved, a user who explicitly picks the legacy mint color keeps their choice.
        loaded.theme.accent_rgb = LEGACY_MINT_ACCENT;
        let mut backup = None;
        loaded.save_to_db(&mut db, &mut backup).unwrap();
        let (reloaded, _) = PersistedUiState::load_from_db(&db, &mut logs);
        assert_eq!(reloaded.theme.accent_rgb, LEGACY_MINT_ACCENT);
    }

    #[test]
    fn loads_legacy_kassette_sqlite_keys_and_theme_preset_alias() {
        let mut db = LibraryDb::open_in_memory().unwrap();
        let legacy_json = serde_json::json!({
            "volume": 0.65,
            "columns": [],
            "theme": {
                "preset": "KassetteMidnight",
                "accent_rgb": [58, 102, 152],
                "ui_scale": 1.0
            }
        })
        .to_string();
        let legacy_cols = serde_json::to_string(&vec![ColumnSpec {
            title: "Artist".into(),
            pattern: "%artist%".into(),
            width: 180.0,
        }])
        .unwrap();
        db.save_settings_batch(&[
            (LEGACY_UI_STATE_STORAGE_KEY, legacy_json.as_str()),
            (LEGACY_COLUMNS_STORAGE_KEY, legacy_cols.as_str()),
        ])
        .unwrap();

        let mut logs = Vec::new();
        let (loaded, corrupt) = PersistedUiState::load_from_db(&db, &mut logs);
        assert!(corrupt.is_none());
        assert!((loaded.volume - 0.65).abs() < 1e-6);
        assert_eq!(loaded.theme.preset, crate::theme::ThemePreset::SondeMidnight);
        assert_eq!(loaded.columns.len(), 1);
        assert_eq!(loaded.columns[0].title, "Artist");
        assert!(!loaded.theme.alternating_row_bg);
    }
}

