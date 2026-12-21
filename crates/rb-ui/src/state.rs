use crate::RustbarApp;
pub(crate) use crate::album_cards::{
    AlbumCard, AlbumSortMode, build_album_cards, tracks_matching_album,
};
pub(crate) use crate::cell_cache::{CellCache, TrackedSelection};
pub(crate) use crate::facets_state::{FacetState, default_facet_patterns, eval_facet_values};
pub(crate) use crate::library_tree::{
    LibraryTreeNode, LibraryViewMode, build_library_tree, filter_library_tree,
};
use crate::panes::spectrum::SpectrumStyle;
use crate::panes::vumeter::VuMeterStyle;
use crate::panes::{PaneKind, default_layout_tree};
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
use rb_core::{PlaybackOrder, ReplayGainMode, Track, TrackId};
use rb_titlefmt::{StyledSpan, TitleFormat};
use serde::{Deserialize, Serialize};
use std::borrow::Borrow;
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

pub(crate) fn default_dsp_order() -> Vec<DspKind> {
    DspKind::DEFAULT_ORDER.to_vec()
}

fn default_true() -> bool {
    true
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
        self.path_index.clear();
        self.cached_lib_snapshot = None;
        let mut lib_ids = Vec::new();
        for (i, t) in self.tracks.iter().enumerate() {
            self.track_index.insert(t.id, i);
            if t.subsong_index.is_none() {
                self.path_index.insert(t.path.clone(), t.id);
            }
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

    pub(crate) fn library_snapshot(&mut self) -> Arc<Vec<Arc<Track>>> {
        if let Some(ref snap) = self.cached_lib_snapshot {
            return Arc::clone(snap);
        }
        let lib_tracks: Vec<Arc<Track>> = self
            .tracks
            .iter()
            .filter(|t| t.in_library)
            .map(Arc::clone)
            .collect();
        let snap = Arc::new(lib_tracks);
        self.cached_lib_snapshot = Some(Arc::clone(&snap));
        snap
    }

    pub(crate) fn invalidate_album_tree(&mut self) {
        self.cached_lib_snapshot = None;
        self.album_tree_gen = self.album_tree_gen.wrapping_add(1);
        self.album_tree_dirty = true;
        self.album_tree_building = false;
    }

    pub(crate) fn invalidate_album_cards(&mut self) {
        self.cached_lib_snapshot = None;
        self.album_cards_gen = self.album_cards_gen.wrapping_add(1);
        self.album_cards_dirty = true;
        self.album_cards_building = false;
    }

    pub(crate) fn ensure_album_tree(&mut self) {
        if !self.album_tree_dirty || self.album_tree_building {
            return;
        }
        if self.tracks.len() <= 1000 {
            self.cached_album_tree = Arc::new(build_library_tree(
                &self.tracks,
                self.library_view_mode,
                &self.library_roots,
            ));
            self.album_tree_dirty = false;
        } else {
            self.album_tree_building = true;
            let lib_tracks = self.library_snapshot();
            crate::jobs::spawn_rebuild_album_tree(
                self.album_tree_gen,
                lib_tracks,
                self.library_view_mode,
                self.library_roots.clone(),
                self.bg_tx.clone(),
            );
        }
    }

    pub(crate) fn ensure_album_cards(&mut self) {
        if !self.album_cards_dirty || self.album_cards_building {
            return;
        }
        if self.tracks.len() <= 1000 {
            self.cached_album_cards = Arc::new(build_album_cards(&self.tracks));
            self.album_cards_dirty = false;
        } else {
            self.album_cards_building = true;
            let lib_tracks = self.library_snapshot();
            crate::jobs::spawn_rebuild_album_cards(
                self.album_cards_gen,
                lib_tracks,
                self.bg_tx.clone(),
            );
        }
    }

    pub(crate) fn rebuild_album_tree(&mut self) {
        self.invalidate_album_tree();
        self.invalidate_album_cards();
        self.invalidate_insights();
    }

    pub(crate) fn invalidate_insights(&mut self) {
        self.cached_lib_snapshot = None;
        self.insights_gen = self.insights_gen.wrapping_add(1);
        self.insights_dirty = true;
        self.insights_building = false;
    }

    pub(crate) fn ensure_insights(&mut self) {
        if !self.insights_dirty || self.insights_building {
            return;
        }
        if self.tracks.len() <= 1000 {
            self.rebuild_insights();
        } else {
            self.insights_building = true;
            let lib_tracks = self.library_snapshot();
            crate::jobs::spawn_rebuild_insights(
                self.insights_gen,
                lib_tracks,
                self.bg_tx.clone(),
            );
        }
    }

    pub(crate) fn rebuild_insights(&mut self) {
        self.cached_insights = Arc::new(crate::panes::insights::compute_listening_insights(
            &self.tracks,
        ));
        self.insights_dirty = false;
        self.insights_building = false;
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
                Arc::make_mut(&mut self.tracks[idx]).rating = clamped;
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
        self.track_index
            .get(&id)
            .and_then(|&idx| self.tracks.get(idx))
            .map(Borrow::borrow)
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
