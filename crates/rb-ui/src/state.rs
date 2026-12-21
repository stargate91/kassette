use crate::RustbarApp;
pub(crate) use crate::library_tree::{
    AlbumCard, AlbumSortMode, LibraryTreeNode, LibraryViewMode, build_album_cards,
    build_library_tree, filter_library_tree, push_unique_ci, resolve_library_artists,
    tracks_matching_album,
};
use crate::panes::{PaneKind, default_layout_tree};
use crate::panes::spectrum::SpectrumStyle;
use crate::panes::vumeter::VuMeterStyle;
pub(crate) use crate::playback_order::reorder_manual_track;
pub(crate) use crate::playlist_state::{PlaylistDisplayRow, PlaylistSortField};
use crate::shortcuts::{ShortcutAction, ShortcutCombo, default_shortcuts};
pub(crate) use crate::tag_draft::TagEditDraft;
use crate::theme::ThemeConfig;
use egui_tiles::Tree;
use rb_audio::OutputMode;
use rb_audio::dsp::{
    CrossfeedConfig, DownmixMode, DspKind, EqConfig, ParametricEqConfig, SkipSilenceConfig,
    TrackCrossfadeConfig,
};
use rb_core::{PlaybackOrder, ReplayGainMode, TagMap, Track, TrackId};
use rb_titlefmt::{StyledSpan, TitleFormat};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use tracing::{error, warn};

#[derive(Default)]
pub(crate) struct AlbumGridCache {
    pub(crate) cards_ptr: usize,
    pub(crate) cards_len: usize,
    pub(crate) query: String,
    pub(crate) sort_mode: AlbumSortMode,
    pub(crate) indices: Arc<Vec<usize>>,
}

#[derive(Default)]
pub(crate) struct LibraryTreeCache {
    pub(crate) tree_ptr: usize,
    pub(crate) tree_len: usize,
    pub(crate) query: String,
    pub(crate) nodes: Arc<Vec<LibraryTreeNode>>,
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
    ];

    pub(crate) fn defaults() -> Vec<Self> {
        let mut cols = vec![Self {
            title: "Playing".into(),
            pattern: String::new(),
            width: 48.0,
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
    #[serde(default)]
    pub(crate) rg_preamp_db: f32,
    #[serde(default = "default_true")]
    pub(crate) rg_prevent_clipping: bool,
    pub(crate) playback_order: PlaybackOrder,
    pub(crate) volume: f32,
    #[serde(default)]
    pub(crate) muted: bool,
    #[serde(default)]
    pub(crate) eq_config: EqConfig,
    #[serde(default)]
    pub(crate) parametric_eq: ParametricEqConfig,
    #[serde(default)]
    pub(crate) crossfeed: CrossfeedConfig,
    #[serde(default)]
    pub(crate) skip_silence: SkipSilenceConfig,
    #[serde(default)]
    pub(crate) downmix_mode: DownmixMode,
    #[serde(default = "default_dsp_order")]
    pub(crate) dsp_order: Vec<DspKind>,
    #[serde(default)]
    pub(crate) limiter_enabled: bool,
    #[serde(default)]
    pub(crate) track_crossfade: TrackCrossfadeConfig,
    #[serde(default)]
    pub(crate) output_device: Option<String>,
    #[serde(default)]
    pub(crate) output_mode: OutputMode,
    #[serde(default)]
    pub(crate) theme: ThemeConfig,
    #[serde(default)]
    pub(crate) playback_follows_cursor: bool,
    #[serde(default)]
    pub(crate) group_by_album: bool,
    #[serde(default)]
    pub(crate) collapsed_album_groups: BTreeSet<String>,
    #[serde(default)]
    pub(crate) album_grid_sort: AlbumSortMode,
    #[serde(default)]
    pub(crate) library_view_mode: LibraryViewMode,
    #[serde(default)]
    pub(crate) spectrum_style: SpectrumStyle,
    #[serde(default)]
    pub(crate) vu_meter_style: VuMeterStyle,
    #[serde(default)]
    pub(crate) lyrics_backdrop: bool,
    #[serde(default = "default_facet_patterns")]
    pub(crate) facet_patterns: Vec<String>,
    #[serde(default = "default_shortcuts")]
    pub(crate) shortcuts: BTreeMap<ShortcutAction, ShortcutCombo>,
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
            theme: ThemeConfig::default(),
            playback_follows_cursor: false,
            group_by_album: false,
            collapsed_album_groups: BTreeSet::new(),
            album_grid_sort: AlbumSortMode::Artist,
            library_view_mode: LibraryViewMode::default(),
            spectrum_style: SpectrumStyle::default(),
            vu_meter_style: VuMeterStyle::default(),
            lyrics_backdrop: true,
            facet_patterns: default_facet_patterns(),
            shortcuts: default_shortcuts(),
        }
    }
}

pub(crate) fn default_facet_patterns() -> Vec<String> {
    vec![
        "%genre%".into(),
        "%album artist%".into(),
        "%album%".into(),
    ]
}

pub(crate) fn default_dsp_order() -> Vec<DspKind> {
    DspKind::DEFAULT_ORDER.to_vec()
}

pub(crate) struct FacetState {
    pub(crate) patterns: Vec<String>,
    pub(crate) compiled: Vec<Option<TitleFormat>>,
    pub(crate) selected: Vec<Option<String>>,
    pub(crate) cached_cols: Vec<Vec<(String, usize)>>,
}

impl FacetState {
    pub(crate) fn new(patterns: Vec<String>) -> Self {
        let len = patterns.len();
        let compiled = compile_facet_patterns(&patterns);
        Self {
            patterns,
            compiled,
            selected: vec![None; len],
            cached_cols: vec![Vec::new(); len],
        }
    }

    pub(crate) fn has_active_filter(&self) -> bool {
        self.selected.iter().any(Option::is_some)
    }

    pub(crate) fn recompile(&mut self) {
        self.compiled = compile_facet_patterns(&self.patterns);
        self.selected.resize(self.patterns.len(), None);
        self.cached_cols.resize(self.patterns.len(), Vec::new());
    }

    pub(crate) fn matches_track(&self, track: &Track, up_to_col: usize) -> bool {
        for col in 0..up_to_col.min(self.selected.len()) {
            if let Some(ref target) = self.selected[col]
                && let Some(Some(tf)) = self.compiled.get(col)
            {
                let pat = self.patterns.get(col).map(String::as_str).unwrap_or("");
                if !eval_facet_values(pat, tf, track)
                    .iter()
                    .any(|val| val == target)
                {
                    return false;
                }
            }
        }
        true
    }
}

fn compile_facet_patterns(patterns: &[String]) -> Vec<Option<TitleFormat>> {
    patterns
        .iter()
        .map(|p| TitleFormat::compile(p).ok())
        .collect()
}

fn default_true() -> bool {
    true
}

pub(crate) fn eval_facet_value(tf: &TitleFormat, track: &Track) -> String {
    let raw = tf.evaluate(track);
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        "[Unknown]".to_string()
    } else {
        trimmed.to_string()
    }
}

pub(crate) fn eval_facet_values(pattern: &str, tf: &TitleFormat, track: &Track) -> Vec<String> {
    let pat_norm = pattern.trim().to_ascii_lowercase();
    match pat_norm.as_str() {
        "%artist%" => {
            let mut out = Vec::new();
            for v in track.tags.get_all("ARTIST") {
                for part in TagMap::split_multi_value(v) {
                    push_unique_ci(&mut out, &part);
                }
            }
            if out.is_empty() {
                vec![eval_facet_value(tf, track)]
            } else {
                out
            }
        }
        "%album artist%" | "%albumartist%" => resolve_library_artists(track),
        "%genre%" => {
            let mut out = Vec::new();
            for v in track.tags.get_all("GENRE") {
                for part in TagMap::split_multi_value(v) {
                    push_unique_ci(&mut out, &part);
                }
            }
            if out.is_empty() {
                vec!["[Unknown]".to_string()]
            } else {
                out
            }
        }
        _ => vec![eval_facet_value(tf, track)],
    }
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

impl RustbarApp {
    pub(crate) fn rebuild_track_index(&mut self) {
        self.track_index.clear();
        let mut lib_ids = Vec::new();
        for (i, t) in self.tracks.iter().enumerate() {
            self.track_index.insert(t.id, i);
            if t.in_library {
                lib_ids.push(t.id);
            }
        }
        self.cached_library_count = lib_ids.len();
        self.cached_all_library_ids = Arc::new(lib_ids);
        self.rebuild_album_tree();
        self.rebuild_facets();
        self.cell_cache.borrow_mut().clear();
    }

    pub(crate) fn rebuild_album_tree(&mut self) {
        self.cached_album_tree = Arc::new(build_library_tree(
            &self.tracks,
            self.library_view_mode,
            &self.library_roots,
        ));
        self.cached_album_cards = Arc::new(build_album_cards(&self.tracks));
        self.rebuild_insights();
    }

    pub(crate) fn rebuild_insights(&mut self) {
        self.cached_insights = Arc::new(crate::panes::insights::compute_listening_insights(
            &self.tracks,
        ));
    }

    pub(crate) fn rebuild_facets(&mut self) {
        self.facets.recompile();
        let col_count = self.facets.patterns.len();
        for col in 0..col_count {
            let mut counts: BTreeMap<String, usize> = BTreeMap::new();
            let Some(Some(tf)) = self.facets.compiled.get(col) else {
                self.facets.cached_cols[col].clear();
                continue;
            };
            for t in self.tracks.iter().filter(|t| t.in_library) {
                if self.facets.matches_track(t, col) {
                    let pat = self.facets.patterns.get(col).map(String::as_str).unwrap_or("");
                    for val in eval_facet_values(pat, tf, t) {
                        *counts.entry(val).or_insert(0) += 1;
                    }
                }
            }
            self.facets.cached_cols[col] = counts.into_iter().collect();
        }
    }

    pub(crate) fn eval_track_cells(&self, track: &Track) -> Arc<Vec<Vec<StyledSpan>>> {
        if let Some(cached) = self.cell_cache.borrow().get(&track.id) {
            return Arc::clone(cached);
        }
        let cols = Arc::new(
            self.compiled_cols
                .iter()
                .map(|tf_opt| match tf_opt {
                    Some(tf) => tf.evaluate_styled(track),
                    None => Vec::new(),
                })
                .collect(),
        );
        self.cell_cache
            .borrow_mut()
            .insert(track.id, Arc::clone(&cols));
        cols
    }

    pub(crate) fn tracks_for_album_filter(&self, artist: &str, album: Option<&str>) -> Vec<TrackId> {
        tracks_matching_album(&self.tracks, artist, album)
    }

    pub(crate) fn set_tracks_rating(&mut self, ids: &[TrackId], rating: Option<u8>) {
        let clamped = rating.map(|r| r.clamp(1, 5));
        let valid_ids: Vec<TrackId> = ids
            .iter()
            .copied()
            .filter(|tid| self.track_index.contains_key(tid))
            .collect();
        if let Err(e) = self.db.set_tracks_rating_batch(&valid_ids, clamped) {
            error!("Failed to update rating for {} track(s): {e}", valid_ids.len());
            self.log(format!("DB error updating rating: {e}"));
            return;
        }
        for tid in valid_ids {
            if let Some(&idx) = self.track_index.get(&tid) {
                self.tracks[idx].rating = clamped;
            }
            self.cell_cache.borrow_mut().remove(&tid);
        }
        self.rebuild_insights();
        self.refresh_autoplaylists();
        self.rebuild_visible_rows();
    }

    pub(crate) fn selected_total_duration_ms(&self) -> u64 {
        self.selected_rows
            .iter()
            .filter_map(|&r| self.visible_track_ids.get(r).copied())
            .filter_map(|tid| self.get_track(tid))
            .map(Track::effective_duration_ms)
            .sum()
    }

    pub(crate) fn get_track(&self, id: TrackId) -> Option<&Track> {
        self.track_index.get(&id).and_then(|&idx| self.tracks.get(idx))
    }

    pub(crate) fn selected_track_ids(&self) -> Vec<TrackId> {
        let mut out: Vec<TrackId> = self
            .selected_rows
            .iter()
            .filter_map(|&r| self.visible_track_ids.get(r).copied())
            .filter(|tid| self.track_index.contains_key(tid))
            .collect();
        if out.is_empty()
            && let Some(tid) = self.selected_library_track_id
            && self.track_index.contains_key(&tid)
        {
            out.push(tid);
        }
        if out.is_empty()
            && let Some(tid) = self.playback.playing_track_id
            && self.track_index.contains_key(&tid)
        {
            out.push(tid);
        }
        out
    }

    pub(crate) fn selected_tracks(&self) -> Vec<Track> {
        let mut out: Vec<Track> = self
            .selected_rows
            .iter()
            .filter_map(|&r| self.visible_track_ids.get(r).copied())
            .filter_map(|tid| self.get_track(tid).cloned())
            .collect();
        if out.is_empty()
            && let Some(tid) = self.selected_library_track_id
            && let Some(t) = self.get_track(tid)
        {
            out.push(t.clone());
        }
        if out.is_empty()
            && let Some(tid) = self.playback.playing_track_id
            && let Some(t) = self.get_track(tid)
        {
            out.push(t.clone());
        }
        out
    }

    pub(crate) fn log(&mut self, line: impl Into<String>) {
        self.console_log.push(line.into());
        if self.console_log.len() > 250 {
            self.console_log.drain(0..50);
        }
    }
}

