pub(crate) use crate::album_cards::{
    AlbumCard, AlbumSortMode, ArtistCard, ArtistSortMode, GridEntityMode,
};
pub(crate) use crate::cell_cache::TrackedSelection;
pub(crate) use crate::facets_state::{FacetState, default_facet_patterns};
pub(crate) use crate::library_tree::{
    LibraryTreeNode, LibraryViewMode, filter_library_tree,
};
use crate::modals::properties::PropertiesSummaryCache;
use crate::panes::album_grid::{AlbumGridCache, ArtistGridCache};
use crate::panes::album_list::LibraryTreeCache;
use crate::panes::playlist::HeroBannerCache;
use crate::visualizers::{SpectrumStyle, VuMeterStyle};
use crate::panes::{PaneKind, default_layout_tree};
use crate::player_bar::DockTrackMeta;
pub(crate) use crate::playlist_state::{PlaylistDisplayRow, PlaylistSortField};
use crate::shortcuts::{ShortcutAction, ShortcutCombo, default_shortcuts};
pub(crate) use crate::tag_draft::TagEditDraft;
use crate::theme::ThemeConfig;
use egui_tiles::Tree;
use rb_audio::{DitherMode, OutputMode};
use rb_audio::dsp::{
    CrossfeedConfig, DownmixMode, DspKind, EqConfig, ParametricEqConfig, SkipSilenceConfig,
    TrackCrossfadeConfig,
};
use rb_core::{PlaybackOrder, ReplayGainMode, TrackId};
use rb_titlefmt::TitleFormat;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Instant;
use tracing::warn;

/// Owns library browser search/filter state, selection, view mode, and derived tree/grid caches.
#[derive(Default)]
pub(crate) struct LibraryBrowserState {
    pub(crate) focus_search_requested: bool,
    pub(crate) search_query: String,
    pub(crate) applied_search_query: String,
    pub(crate) pending_filter_at: Option<Instant>,
    pub(crate) selected_key: Option<String>,
    pub(crate) selected_track_id: Option<TrackId>,
    pub(crate) album_grid_cache: AlbumGridCache,
    pub(crate) artist_grid_cache: ArtistGridCache,
    pub(crate) tree_cache: LibraryTreeCache,
    pub(crate) grid_mode: GridEntityMode,
    pub(crate) album_grid_sort: AlbumSortMode,
    pub(crate) artist_grid_sort: ArtistSortMode,
    pub(crate) view_mode: LibraryViewMode,
}

impl LibraryBrowserState {
    pub(crate) fn new(
        grid_mode: GridEntityMode,
        album_grid_sort: AlbumSortMode,
        artist_grid_sort: ArtistSortMode,
        view_mode: LibraryViewMode,
    ) -> Self {
        Self {
            grid_mode,
            album_grid_sort,
            artist_grid_sort,
            view_mode,
            ..Self::default()
        }
    }
}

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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ColumnSpec {
    pub title: String,
    pub pattern: String,
    pub width: f32,
}

impl ColumnSpec {
    pub(crate) const PRESETS: &'static [(&'static str, &'static str, f32)] = &[
        ("Artist / Album", "[%album artist% - ][%album%]", 240.0),
        ("Track", "[%discnumber%.]%tracknumber%", 56.0),
        ("Title", "$if2(%title%,%filename%)", 280.0),
        ("Duration", "%length%", 72.0),
        ("Codec", "%codec% [%samplerate%Hz]", 120.0),
        ("RG", "[%replaygain_track_gain%]", 80.0),
        ("Artist", "%artist%", 180.0),
        ("Album Artist", "%album artist%", 170.0),
        ("Album", "%album%", 180.0),
        ("Rating", "%rating_stars%", 92.0),
        ("Play Count", "%play_count%", 72.0),
        ("Genre", "%genre%", 110.0),
        ("Year", "%date%", 58.0),
        ("Path", "%path%", 320.0),
    ];

    pub(crate) fn matches_preset(&self, title: &str, pattern: &str) -> bool {
        self.pattern.eq_ignore_ascii_case(pattern) || self.title.eq_ignore_ascii_case(title)
    }

    pub(crate) fn toggle_preset(columns: &mut Vec<Self>, title: &str, pattern: &str, width: f32) {
        if let Some(pos) = columns.iter().position(|c| c.matches_preset(title, pattern))
            && pos > 0
        {
            columns.remove(pos);
        } else {
            columns.push(Self {
                title: title.into(),
                pattern: pattern.into(),
                width,
            });
        }
    }

    pub(crate) fn defaults() -> Vec<Self> {
        let mut cols = vec![Self {
            title: "Playing".into(),
            pattern: String::new(),
            width: 56.0,
        }];
        for &(title, pattern, width) in Self::PRESETS.iter().take(6) {
            cols.push(Self {
                title: title.into(),
                pattern: pattern.into(),
                width,
            });
        }
        cols
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct PersistedUiState {
    pub(crate) tree: Tree<PaneKind>,
    pub(crate) columns: Vec<ColumnSpec>,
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
    pub(crate) output_mode: OutputMode,
    #[serde(default)]
    pub(crate) dither_mode: DitherMode,
    pub(crate) theme: ThemeConfig,
    pub(crate) playback_follows_cursor: bool,
    #[serde(default = "default_true")]
    pub(crate) cursor_follows_playback: bool,
    pub(crate) group_by_album: bool,
    pub(crate) collapsed_album_groups: BTreeSet<String>,
    #[serde(default)]
    pub(crate) grid_mode: GridEntityMode,
    pub(crate) album_grid_sort: AlbumSortMode,
    #[serde(default)]
    pub(crate) artist_grid_sort: ArtistSortMode,
    pub(crate) library_view_mode: LibraryViewMode,
    pub(crate) spectrum_style: SpectrumStyle,
    pub(crate) vu_meter_style: VuMeterStyle,
    pub(crate) lyrics_backdrop: bool,
    pub(crate) facet_patterns: Vec<String>,
    #[serde(default)]
    pub(crate) shortcuts: BTreeMap<ShortcutAction, ShortcutCombo>,
    #[serde(default)]
    pub(crate) lastfm: crate::lastfm::LastfmConfig,
    #[serde(default)]
    pub(crate) acoustid: crate::acoustid::AcoustIdConfig,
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
            eq_config: EqConfig::default(),
            parametric_eq: ParametricEqConfig::default(),
            crossfeed: CrossfeedConfig::default(),
            skip_silence: SkipSilenceConfig::default(),
            downmix_mode: DownmixMode::Off,
            dsp_order: default_dsp_order(),
            limiter_enabled: false,
            track_crossfade: TrackCrossfadeConfig::default(),
            output_device: None,
            output_mode: OutputMode::Shared,
            dither_mode: DitherMode::Tpdf,
            theme: ThemeConfig::default(),
            playback_follows_cursor: false,
            cursor_follows_playback: true,
            group_by_album: false,
            collapsed_album_groups: BTreeSet::new(),
            grid_mode: GridEntityMode::Albums,
            album_grid_sort: AlbumSortMode::Artist,
            artist_grid_sort: ArtistSortMode::Name,
            library_view_mode: LibraryViewMode::default(),
            spectrum_style: SpectrumStyle::default(),
            vu_meter_style: VuMeterStyle::default(),
            lyrics_backdrop: true,
            facet_patterns: default_facet_patterns(),
            shortcuts: default_shortcuts(),
            lastfm: crate::lastfm::LastfmConfig::default(),
            acoustid: crate::acoustid::AcoustIdConfig::default(),
        }
    }
}

fn default_true() -> bool {
    true
}

pub(crate) fn default_dsp_order() -> Vec<DspKind> {
    DspKind::DEFAULT_ORDER.to_vec()
}

pub(crate) fn compile_columns(cols: &[ColumnSpec]) -> Vec<Option<TitleFormat>> {
    cols.iter()
        .map(|c| {
            if c.pattern.is_empty() {
                None
            } else {
                match TitleFormat::compile(&c.pattern) {
                    Ok(tf) => Some(tf),
                    Err(e) => {
                        warn!("Invalid column pattern '{}' ({}): {e}", c.title, c.pattern);
                        None
                    }
                }
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_presets_include_path_and_toggle_cleanly() {
        let mut cols = ColumnSpec::defaults();
        let path_preset = ColumnSpec::PRESETS
            .iter()
            .find(|&&(t, _, _)| t == "Path")
            .expect("Path preset present");
        assert_eq!(path_preset.1, "%path%");
        assert!(!cols.iter().any(|c| c.matches_preset(path_preset.0, path_preset.1)));

        ColumnSpec::toggle_preset(&mut cols, path_preset.0, path_preset.1, path_preset.2);
        assert!(cols.iter().any(|c| c.matches_preset(path_preset.0, path_preset.1)));

        ColumnSpec::toggle_preset(&mut cols, path_preset.0, path_preset.1, path_preset.2);
        assert!(!cols.iter().any(|c| c.matches_preset(path_preset.0, path_preset.1)));
    }
}
