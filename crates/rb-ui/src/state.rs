use crate::RustbarApp;
pub(crate) use crate::library_tree::{
    AlbumCard, AlbumSortMode, LibraryTreeNode, LibraryViewMode, build_album_cards,
    build_library_tree, filter_library_tree, push_unique_ci, resolve_library_artists,
    tracks_matching_album,
};
use crate::panes::{PaneKind, default_layout_tree};
use crate::panes::spectrum::SpectrumStyle;
use crate::panes::vumeter::VuMeterStyle;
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
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::Arc;
use tracing::{error, warn};

type CachedRowCells = Arc<Vec<Vec<StyledSpan>>>;

pub(crate) struct CellCache {
    map: HashMap<TrackId, (u64, CachedRowCells)>,
    order: VecDeque<(TrackId, u64)>,
    tick: u64,
    max_entries: usize,
}

impl Default for CellCache {
    fn default() -> Self {
        Self::new(4096)
    }
}

impl CellCache {
    pub(crate) fn new(max_entries: usize) -> Self {
        Self {
            map: HashMap::with_capacity(max_entries.min(512)),
            order: VecDeque::with_capacity(max_entries.min(512)),
            tick: 0,
            max_entries: max_entries.max(1),
        }
    }

    pub(crate) fn get(&mut self, tid: &TrackId) -> Option<CachedRowCells> {
        let entry = self.map.get_mut(tid)?;
        self.tick = self.tick.wrapping_add(1);
        entry.0 = self.tick;
        let cloned = Arc::clone(&entry.1);
        self.order.push_back((*tid, self.tick));
        if self.order.len() > self.max_entries.saturating_mul(2) {
            self.compact_order();
        }
        Some(cloned)
    }

    pub(crate) fn insert(&mut self, tid: TrackId, val: CachedRowCells) {
        if !self.map.contains_key(&tid) && self.map.len() >= self.max_entries {
            self.evict_one();
        }
        self.tick = self.tick.wrapping_add(1);
        self.map.insert(tid, (self.tick, val));
        self.order.push_back((tid, self.tick));
        if self.order.len() > self.max_entries.saturating_mul(2) {
            self.compact_order();
        }
    }

    pub(crate) fn remove(&mut self, tid: &TrackId) {
        self.map.remove(tid);
    }

    pub(crate) fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
    }

    fn evict_one(&mut self) {
        while let Some((tid, gen_tick)) = self.order.pop_front() {
            if let Some(&(cur_tick, _)) = self.map.get(&tid)
                && cur_tick == gen_tick
            {
                self.map.remove(&tid);
                return;
            }
        }
        if let Some(&any_tid) = self.map.keys().next() {
            self.map.remove(&any_tid);
        }
    }

    fn compact_order(&mut self) {
        let map = &self.map;
        self.order
            .retain(|&(tid, gen_tick)| map.get(&tid).is_some_and(|&(t, _)| t == gen_tick));
    }
}

#[derive(Default, Clone)]
pub(crate) struct TrackedSelection {
    rows: BTreeSet<usize>,
    rev: u64,
}

impl std::ops::Deref for TrackedSelection {
    type Target = BTreeSet<usize>;
    fn deref(&self) -> &Self::Target {
        &self.rows
    }
}

impl TrackedSelection {
    pub(crate) fn clear(&mut self) {
        if !self.rows.is_empty() {
            self.rows.clear();
            self.rev = self.rev.wrapping_add(1);
        }
    }

    pub(crate) fn insert(&mut self, value: usize) -> bool {
        let changed = self.rows.insert(value);
        if changed {
            self.rev = self.rev.wrapping_add(1);
        }
        changed
    }

    pub(crate) fn remove(&mut self, value: &usize) -> bool {
        let changed = self.rows.remove(value);
        if changed {
            self.rev = self.rev.wrapping_add(1);
        }
        changed
    }

    pub(crate) fn replace(&mut self, new_rows: BTreeSet<usize>) {
        self.rows = new_rows;
        self.rev = self.rev.wrapping_add(1);
    }

    pub(crate) fn rev(&self) -> u64 {
        self.rev
    }
}

#[derive(Default)]
pub(crate) struct AlbumGridCache {
    pub(crate) cards_ptr: usize,
    pub(crate) cards_len: usize,
    pub(crate) query: String,
    pub(crate) sort_mode: AlbumSortMode,
    pub(crate) indices: Arc<Vec<usize>>,
}

#[derive(Clone)]
pub(crate) struct FlatLibraryRow {
    pub(crate) depth: usize,
    pub(crate) indices: Vec<usize>,
    pub(crate) sibling_ids: Arc<Vec<TrackId>>,
}

#[derive(Default)]
pub(crate) struct LibraryTreeCache {
    pub(crate) tree_ptr: usize,
    pub(crate) tree_len: usize,
    pub(crate) query: String,
    pub(crate) nodes: Arc<Vec<LibraryTreeNode>>,
    pub(crate) expanded_keys: BTreeSet<String>,
    pub(crate) flat_tree_ptr: usize,
    pub(crate) flat_tree_len: usize,
    pub(crate) flat_force_open: bool,
    pub(crate) flat_dirty: bool,
    pub(crate) flat_rows: Vec<FlatLibraryRow>,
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
    pub(crate) matching_ids: Option<HashSet<TrackId>>,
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
            matching_ids: None,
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
        .map(|p| match TitleFormat::compile(p) {
            Ok(tf) => Some(tf),
            Err(e) => {
                warn!("Invalid facet TitleFormat pattern '{p}': {e}");
                None
            }
        })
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
        self.invalidate_album_tree();
        self.invalidate_album_cards();
        self.invalidate_facets();
        self.invalidate_insights();
        self.clear_cell_caches();
    }

    pub(crate) fn invalidate_album_tree(&mut self) {
        self.album_tree_dirty = true;
    }

    pub(crate) fn invalidate_album_cards(&mut self) {
        self.album_cards_dirty = true;
    }

    pub(crate) fn ensure_album_tree(&mut self) {
        if self.album_tree_dirty {
            self.cached_album_tree = Arc::new(build_library_tree(
                &self.tracks,
                self.library_view_mode,
                &self.library_roots,
            ));
            self.album_tree_dirty = false;
        }
    }

    pub(crate) fn ensure_album_cards(&mut self) {
        if self.album_cards_dirty {
            self.cached_album_cards = Arc::new(build_album_cards(&self.tracks));
            self.album_cards_dirty = false;
        }
    }

    pub(crate) fn rebuild_album_tree(&mut self) {
        self.invalidate_album_tree();
        self.invalidate_album_cards();
        self.invalidate_insights();
    }

    pub(crate) fn invalidate_facets(&mut self) {
        self.facets_dirty = true;
    }

    pub(crate) fn ensure_facets(&mut self) {
        if self.facets_dirty {
            self.rebuild_facets();
        }
    }

    pub(crate) fn invalidate_insights(&mut self) {
        self.insights_dirty = true;
    }

    pub(crate) fn ensure_insights(&mut self) {
        if self.insights_dirty {
            self.rebuild_insights();
        }
    }

    pub(crate) fn rebuild_insights(&mut self) {
        self.cached_insights = Arc::new(crate::panes::insights::compute_listening_insights(
            &self.tracks,
        ));
        self.insights_dirty = false;
    }

    pub(crate) fn rebuild_facets(&mut self) {
        self.facets_dirty = false;
        self.facets.recompile();
        let col_count = self.facets.patterns.len();
        let mut pool: Vec<&Track> = self.tracks.iter().filter(|t| t.in_library).collect();
        for col in 0..col_count {
            let Some(Some(tf)) = self.facets.compiled.get(col) else {
                self.facets.cached_cols[col].clear();
                continue;
            };
            let pat = self.facets.patterns.get(col).map(String::as_str).unwrap_or("");
            let mut counts: BTreeMap<String, usize> = BTreeMap::new();
            if let Some(target) = self.facets.selected.get(col).and_then(|s| s.as_ref()) {
                pool.retain(|&t| {
                    let mut matched = false;
                    for val in eval_facet_values(pat, tf, t) {
                        if &val == target {
                            matched = true;
                        }
                        *counts.entry(val).or_insert(0) += 1;
                    }
                    matched
                });
            } else {
                for &t in &pool {
                    for val in eval_facet_values(pat, tf, t) {
                        *counts.entry(val).or_insert(0) += 1;
                    }
                }
            }
            self.facets.cached_cols[col] = counts.into_iter().collect();
        }
        self.facets.matching_ids = if self.facets.has_active_filter() {
            Some(pool.into_iter().map(|t| t.id).collect())
        } else {
            None
        };
    }

    pub(crate) fn invalidate_cell_cache_for(&self, tid: TrackId) {
        self.cell_cache.borrow_mut().remove(&tid);
        self.metadata_rev.set(self.metadata_rev.get().wrapping_add(1));
    }

    pub(crate) fn clear_cell_caches(&self) {
        self.cell_cache.borrow_mut().clear();
        self.metadata_rev.set(self.metadata_rev.get().wrapping_add(1));
    }

    pub(crate) fn eval_track_cells(&self, track: &Track) -> Arc<Vec<Vec<StyledSpan>>> {
        if let Some(cached) = self.cell_cache.borrow_mut().get(&track.id) {
            return cached;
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
        if valid_ids.is_empty() {
            return;
        }
        let queued = self
            .db_writer_tx
            .as_ref()
            .is_some_and(|tx| tx.send(crate::jobs::DbWriteMsg::SetTracksRating(valid_ids.clone(), clamped)).is_ok());
        if !queued && let Err(e) = self.db.set_tracks_rating_batch(&valid_ids, clamped) {
            error!("Failed to update rating for {} track(s): {e}", valid_ids.len());
            self.log(format!("DB error updating rating: {e}"));
            return;
        }
        for tid in valid_ids {
            if let Some(&idx) = self.track_index.get(&tid) {
                self.tracks[idx].rating = clamped;
            }
            self.invalidate_cell_cache_for(tid);
        }
        self.invalidate_insights();
        self.refresh_autoplaylists();
        self.rebuild_visible_rows();
    }

    pub(crate) fn selected_total_duration_ms(&self) -> u64 {
        let sel_rev = self.selected_rows.rev();
        let meta_rev = self.metadata_rev.get();
        let (cached_sel, cached_meta, cached_ms) = self.sel_duration_cache.get();
        if cached_sel == sel_rev && cached_meta == meta_rev && meta_rev != 0 {
            return cached_ms;
        }
        let sum: u64 = self
            .selected_rows
            .iter()
            .filter_map(|&r| self.visible_track_ids.get(r).copied())
            .filter_map(|tid| self.get_track(tid))
            .map(Track::effective_duration_ms)
            .sum();
        self.sel_duration_cache.set((sel_rev, meta_rev, sum));
        sum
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_cache_evicts_least_recently_used_entry() {
        let mut cache = CellCache::new(2);
        let v1 = Arc::new(vec![vec![StyledSpan {
            text: "one".into(),
            color: None,
        }]]);
        let v2 = Arc::new(vec![vec![StyledSpan {
            text: "two".into(),
            color: None,
        }]]);
        let v3 = Arc::new(vec![vec![StyledSpan {
            text: "three".into(),
            color: None,
        }]]);

        cache.insert(TrackId(1), Arc::clone(&v1));
        cache.insert(TrackId(2), Arc::clone(&v2));
        // Access TrackId(1) so TrackId(2) becomes the least recently used entry.
        assert!(cache.get(&TrackId(1)).is_some());
        cache.insert(TrackId(3), Arc::clone(&v3));

        assert!(cache.get(&TrackId(1)).is_some());
        assert!(cache.get(&TrackId(2)).is_none());
        assert!(cache.get(&TrackId(3)).is_some());
    }
}

