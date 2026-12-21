use crate::RustbarApp;
pub(crate) use crate::library_tree::{
    AlbumCard, AlbumSortMode, LibraryTreeNode, LibraryViewMode, build_album_cards,
    build_library_tree, filter_library_tree, push_unique_ci, resolve_library_artists,
    track_matches_album_filter, tracks_matching_album,
};
use crate::panes::PaneKind;
use crate::panes::visuals::SpectrumStyle;
use crate::panes::vumeter::VuMeterStyle;
pub(crate) use crate::playback_order::{
    PlaylistSnapshot, mix_seed, reorder_manual_track, reorder_selected_indices,
};
use crate::shortcuts::{ShortcutAction, ShortcutCombo, default_shortcuts};
pub(crate) use crate::tag_draft::TagEditDraft;
use crate::theme::ThemeConfig;
use egui_tiles::Tree;
use rb_audio::OutputMode;
use rb_audio::dsp::{
    CrossfeedConfig, DownmixMode, DspKind, EqConfig, ParametricEqConfig, SkipSilenceConfig,
    TrackCrossfadeConfig,
};
use rb_core::{PlaybackOrder, Playlist, PlaylistId, ReplayGainMode, TagMap, Track, TrackId};
use rb_titlefmt::{QueryExpr, StyledSpan, TitleFormat};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;
use tracing::{error, warn};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ColumnSpec {
    pub title: String,
    pub pattern: String,
    pub width: f32,
}

impl ColumnSpec {
    pub(crate) fn defaults() -> Vec<Self> {
        vec![
            Self {
                title: "Playing".into(),
                pattern: String::new(),
                width: 48.0,
            },
            Self {
                title: "Artist / Album".into(),
                pattern: "[%album artist% - ][%album%]".into(),
                width: 240.0,
            },
            Self {
                title: "Track".into(),
                pattern: "[%discnumber%.]%tracknumber%".into(),
                width: 56.0,
            },
            Self {
                title: "Title".into(),
                pattern: "$if2(%title%,%filename%)".into(),
                width: 280.0,
            },
            Self {
                title: "Duration".into(),
                pattern: "%length%".into(),
                width: 72.0,
            },
            Self {
                title: "Codec".into(),
                pattern: "%codec% [%samplerate%Hz]".into(),
                width: 120.0,
            },
            Self {
                title: "RG".into(),
                pattern: "[%replaygain_track_gain%]".into(),
                width: 80.0,
            },
        ]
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

pub(crate) const GROUP_HEADER_HEIGHT: f32 = 54.0;

fn default_true() -> bool {
    true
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

#[derive(Clone)]
pub(crate) enum PlaylistDisplayRow {
    GroupHeader {
        group_key: String,
        sample_track_id: TrackId,
        artist: String,
        album: String,
        date: String,
        codec: String,
        track_rows: std::ops::Range<usize>,
        total_ms: u64,
        collapsed: bool,
    },
    TrackRow(usize),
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlaylistSortField {
    Artist,
    Album,
    Title,
    Randomize,
}

pub(crate) fn compute_display_row_offsets(rows: &[PlaylistDisplayRow], row_height: f32) -> Vec<f32> {
    let mut offsets = Vec::with_capacity(rows.len() + 1);
    let mut y = 0.0_f32;
    offsets.push(y);
    for row in rows {
        y += match row {
            PlaylistDisplayRow::GroupHeader { .. } => GROUP_HEADER_HEIGHT,
            PlaylistDisplayRow::TrackRow(_) => row_height,
        };
        offsets.push(y);
    }
    offsets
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
        for (i, t) in self.tracks.iter().enumerate() {
            self.track_index.insert(t.id, i);
        }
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
            for t in &self.tracks {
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

    pub(crate) fn toggle_album_group(&mut self, key: &str) {
        if !self.collapsed_album_groups.remove(key) {
            self.collapsed_album_groups.insert(key.to_string());
        }
        self.rebuild_display_rows();
    }

    pub(crate) fn rebuild_display_rows(&mut self) {
        self.display_rows.clear();
        self.display_row_offsets.clear();
        if !self.group_by_album {
            return;
        }
        let mut idx = 0;
        let len = self.visible_track_ids.len();
        while idx < len {
            let Some(first) = self.get_track(self.visible_track_ids[idx]) else {
                idx += 1;
                continue;
            };
            let artist = rb_titlefmt::resolve_field("album artist", first).text;
            let album_raw = rb_titlefmt::resolve_field("album", first).text;
            let album = if album_raw.is_empty() {
                "[Single Tracks]".to_string()
            } else {
                album_raw
            };
            let date = first.tags.get_first("DATE").unwrap_or("").to_string();
            let codec = first.audio.codec.clone();
            let sample_track_id = first.id;
            let mut end = idx + 1;
            let mut total_ms = first.effective_duration_ms();
            while end < len {
                let Some(nxt) = self.get_track(self.visible_track_ids[end]) else {
                    break;
                };
                let n_art = rb_titlefmt::resolve_field("album artist", nxt).text;
                let n_alb_raw = rb_titlefmt::resolve_field("album", nxt).text;
                let n_alb = if n_alb_raw.is_empty() {
                    "[Single Tracks]".to_string()
                } else {
                    n_alb_raw
                };
                if !n_art.eq_ignore_ascii_case(&artist) || !n_alb.eq_ignore_ascii_case(&album) {
                    break;
                }
                total_ms = total_ms.saturating_add(nxt.effective_duration_ms());
                end += 1;
            }
            let group_key = format!(
                "{}\0{}",
                artist.to_ascii_lowercase(),
                album.to_ascii_lowercase()
            );
            let collapsed = self.collapsed_album_groups.contains(&group_key);
            self.display_rows.push(PlaylistDisplayRow::GroupHeader {
                group_key,
                sample_track_id,
                artist,
                album,
                date,
                codec,
                track_rows: idx..end,
                total_ms,
                collapsed,
            });
            if !collapsed {
                for r in idx..end {
                    self.display_rows.push(PlaylistDisplayRow::TrackRow(r));
                }
            }
            idx = end;
        }
        self.display_row_offsets = compute_display_row_offsets(&self.display_rows, self.theme.row_height);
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

    pub(crate) fn save_playlist_persist(&mut self, pl_idx: usize) {
        let Some(pl) = self.playlists.get_mut(pl_idx) else {
            return;
        };
        if pl.id.0 > 0
            && let Some(ref tx) = self.db_writer_tx
        {
            if let Err(e) = tx.send(pl.clone()) {
                error!("Playlist writer channel closed: {e}");
                self.console_log
                    .push(format!("Warning: failed to queue playlist save: {e}"));
            } else {
                return;
            }
        }
        match self.db.save_playlist(pl) {
            Ok(pid) => pl.id = pid,
            Err(e) => {
                error!("Failed to save playlist '{}': {e}", pl.name);
                self.console_log
                    .push(format!("Failed to save playlist '{}': {e}", pl.name));
            }
        }
    }

    pub(crate) fn tracks_for_album_filter(&self, artist: &str, album: Option<&str>) -> Vec<TrackId> {
        tracks_matching_album(&self.tracks, artist, album)
    }

    pub(crate) fn manual_reorder_allowed(&self) -> bool {
        !self.group_by_album
            && !self.facets.has_active_filter()
            && self.sort_col.is_none()
            && self.album_filter.is_none()
            && self.search_query.trim().is_empty()
            && self
                .playlists
                .get(self.active_playlist_idx)
                .is_some_and(|pl| pl.auto_query.is_none() && pl.tracks.len() >= 2)
    }

    pub(crate) fn can_remove_from_active_playlist(&self) -> bool {
        self.playlists
            .get(self.active_playlist_idx)
            .is_some_and(|pl| pl.auto_query.is_none())
    }

    pub(crate) fn create_manual_playlist(&mut self) {
        let idx = self.playlists.len() + 1;
        let mut pl = Playlist {
            id: PlaylistId(0),
            name: format!("Playlist {idx}"),
            tracks: Vec::new(),
            active_index: None,
            auto_query: None,
        };
        if let Ok(pid) = self.db.save_playlist(&pl) {
            pl.id = pid;
        }
        self.playlists.push(pl);
        self.active_playlist_idx = self.playlists.len() - 1;
        self.selected_rows.clear();
        self.primary_row = None;
        self.rebuild_visible_rows();
    }

    pub(crate) fn set_tracks_rating(&mut self, ids: &[TrackId], rating: Option<u8>) {
        let clamped = rating.map(|r| r.clamp(1, 5));
        for &tid in ids {
            if let Err(e) = self.db.set_track_rating(tid, clamped) {
                error!("Failed to update rating for track {}: {e}", tid.0);
                self.log(format!("DB error updating rating for track {}: {e}", tid.0));
                continue;
            }
            if let Some(&idx) = self.track_index.get(&tid) {
                self.tracks[idx].rating = clamped;
            }
            self.cell_cache.borrow_mut().remove(&tid);
        }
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

    pub(crate) fn refresh_autoplaylists(&mut self) {
        for pl in &mut self.playlists {
            if let Some(ref q) = pl.auto_query
                && let Ok(Some(expr)) = QueryExpr::parse(q)
            {
                pl.tracks = self
                    .tracks
                    .iter()
                    .filter(|t| expr.matches(t))
                    .map(|t| t.id)
                    .collect();
            }
        }
    }

    pub(crate) fn rebuild_visible_rows(&mut self) {
        let Some(pl) = self.playlists.get(self.active_playlist_idx) else {
            self.visible_track_ids.clear();
            return;
        };

        let node_filter_set: Option<HashSet<TrackId>> = self
            .library_node_filter
            .as_ref()
            .map(|(_, ids)| ids.iter().copied().collect());
        let query = QueryExpr::parse(&self.search_query).ok().flatten();
        self.visible_track_ids = pl
            .tracks
            .iter()
            .copied()
            .filter(|tid| {
                let Some(t) = self.get_track(*tid) else {
                    return false;
                };
                if let Some(ref allow) = node_filter_set
                    && !allow.contains(tid)
                {
                    return false;
                }
                if !self.facets.matches_track(t, self.facets.patterns.len()) {
                    return false;
                }
                if let Some((ref art, ref alb_opt)) = self.album_filter
                    && !track_matches_album_filter(t, art, alb_opt.as_deref())
                {
                    return false;
                }
                if let Some(ref q) = query {
                    return q.matches(t);
                }
                true
            })
            .collect();

        if let Some((col_nr, asc)) = self.sort_col {
            self.apply_sort(col_nr, asc);
        }
        self.rebuild_display_rows();
        self.sync_playing_row_idx();
        self.rebuild_shuffle_deck();
    }

    pub(crate) fn apply_sort(&mut self, col_nr: usize, asc: bool) {
        if col_nr == 0 {
            return;
        }
        let is_rating_stars = self
            .columns
            .get(col_nr)
            .is_some_and(|c| c.pattern.trim().eq_ignore_ascii_case("%rating_stars%"));
        if is_rating_stars {
            let mut keyed: Vec<(TrackId, u8)> = self
                .visible_track_ids
                .iter()
                .filter_map(|&tid| self.get_track(tid).map(|t| (tid, t.rating.unwrap_or(0))))
                .collect();
            keyed.sort_by(|a, b| {
                let ord = a.1.cmp(&b.1);
                if asc { ord } else { ord.reverse() }
            });
            self.visible_track_ids = keyed.into_iter().map(|(id, _)| id).collect();
            self.rebuild_display_rows();
            self.sync_playing_row_idx();
            return;
        }
        let Some(Some(tf)) = self.compiled_cols.get(col_nr) else {
            return;
        };
        let mut keyed: Vec<(TrackId, String)> = self
            .visible_track_ids
            .iter()
            .filter_map(|&tid| self.get_track(tid).map(|t| (tid, tf.evaluate(t))))
            .collect();

        keyed.sort_by(|a, b| {
            let ord = a.1.to_lowercase().cmp(&b.1.to_lowercase());
            if asc { ord } else { ord.reverse() }
        });
        self.visible_track_ids = keyed.into_iter().map(|(id, _)| id).collect();
        self.rebuild_display_rows();
        self.sync_playing_row_idx();
    }

    pub(crate) fn duplicate_playlist(&mut self, idx: usize) {
        let Some(src) = self.playlists.get(idx) else {
            return;
        };
        let tracks = if idx == self.active_playlist_idx && !self.visible_track_ids.is_empty() {
            self.visible_track_ids.clone()
        } else {
            src.tracks.clone()
        };
        let mut pl = Playlist {
            id: PlaylistId(0),
            name: format!("{} (Copy)", src.name),
            tracks,
            active_index: None,
            auto_query: None,
        };
        if let Ok(pid) = self.db.save_playlist(&pl) {
            pl.id = pid;
        }
        self.playlists.push(pl);
        self.active_playlist_idx = self.playlists.len() - 1;
        self.selected_rows.clear();
        self.primary_row = None;
        self.rebuild_visible_rows();
    }

    pub(crate) fn reorder_playlist_tab(&mut self, from: usize, to: usize) {
        if from == to || from >= self.playlists.len() || to >= self.playlists.len() {
            return;
        }
        let moved = self.playlists.remove(from);
        self.playlists.insert(to, moved);
        if self.active_playlist_idx == from {
            self.active_playlist_idx = to;
        } else if from < self.active_playlist_idx && self.active_playlist_idx <= to {
            self.active_playlist_idx -= 1;
        } else if to <= self.active_playlist_idx && self.active_playlist_idx < from {
            self.active_playlist_idx += 1;
        }
    }

    pub(crate) fn sort_manual_playlist(&mut self, idx: usize, field: PlaylistSortField) {
        let Some(pl) = self.playlists.get(idx) else {
            return;
        };
        if pl.auto_query.is_some() || pl.tracks.len() < 2 {
            return;
        }
        let mut new_tracks = pl.tracks.clone();
        self.undo_stack.push(PlaylistSnapshot {
            playlist_idx: idx,
            tracks: new_tracks.clone(),
        });
        if self.undo_stack.len() > 50 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
        match field {
            PlaylistSortField::Randomize => {
                self.playback.random_seed = mix_seed(self.playback.random_seed ^ (idx as u64 + 1));
                crate::playback_order::fisher_yates(&mut new_tracks, self.playback.random_seed);
            }
            PlaylistSortField::Artist | PlaylistSortField::Album | PlaylistSortField::Title => {
                let mut keyed: Vec<(TrackId, String, String, u32)> = new_tracks
                    .iter()
                    .map(|&tid| {
                        let (k1, k2, trk) = self
                            .get_track(tid)
                            .map(|t| {
                                let art = rb_titlefmt::resolve_field("album artist", t)
                                    .text
                                    .to_ascii_lowercase();
                                let alb = rb_titlefmt::resolve_field("album", t)
                                    .text
                                    .to_ascii_lowercase();
                                let tit = rb_titlefmt::resolve_field("title", t)
                                    .text
                                    .to_ascii_lowercase();
                                let trk_no = t
                                    .tags
                                    .get_first("TRACKNUMBER")
                                    .and_then(|s| s.split('/').next())
                                    .and_then(|s| s.trim().parse::<u32>().ok())
                                    .unwrap_or(0);
                                match field {
                                    PlaylistSortField::Artist => (art, alb, trk_no),
                                    PlaylistSortField::Album => (alb, art, trk_no),
                                    PlaylistSortField::Title => (tit, art, trk_no),
                                    PlaylistSortField::Randomize => unreachable!(),
                                }
                            })
                            .unwrap_or_default();
                        (tid, k1, k2, trk)
                    })
                    .collect();
                keyed.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.2.cmp(&b.2)).then_with(|| a.3.cmp(&b.3)));
                new_tracks = keyed.into_iter().map(|(id, _, _, _)| id).collect();
            }
        }
        if let Some(pl) = self.playlists.get_mut(idx) {
            pl.tracks = new_tracks;
        }
        self.save_playlist_persist(idx);
        if idx == self.active_playlist_idx {
            self.rebuild_visible_rows();
            self.queue_next_track();
        }
    }

    pub(crate) fn push_undo_snapshot(&mut self) {
        let Some(pl) = self.playlists.get(self.active_playlist_idx) else {
            return;
        };
        if pl.auto_query.is_some() {
            return;
        }
        self.undo_stack.push(PlaylistSnapshot {
            playlist_idx: self.active_playlist_idx,
            tracks: pl.tracks.clone(),
        });
        if self.undo_stack.len() > 50 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    pub(crate) fn undo_playlist_edit(&mut self) {
        let Some(snap) = self.undo_stack.pop() else {
            return;
        };
        let Some(pl) = self.playlists.get_mut(snap.playlist_idx) else {
            return;
        };
        self.redo_stack.push(PlaylistSnapshot {
            playlist_idx: snap.playlist_idx,
            tracks: std::mem::replace(&mut pl.tracks, snap.tracks),
        });
        self.active_playlist_idx = snap.playlist_idx;
        self.save_playlist_persist(snap.playlist_idx);
        self.selected_rows.clear();
        self.primary_row = None;
        self.rebuild_visible_rows();
        self.queue_next_track();
        self.log("Undid playlist edit.");
    }

    pub(crate) fn redo_playlist_edit(&mut self) {
        let Some(snap) = self.redo_stack.pop() else {
            return;
        };
        let Some(pl) = self.playlists.get_mut(snap.playlist_idx) else {
            return;
        };
        self.undo_stack.push(PlaylistSnapshot {
            playlist_idx: snap.playlist_idx,
            tracks: std::mem::replace(&mut pl.tracks, snap.tracks),
        });
        self.active_playlist_idx = snap.playlist_idx;
        self.save_playlist_persist(snap.playlist_idx);
        self.selected_rows.clear();
        self.primary_row = None;
        self.rebuild_visible_rows();
        self.queue_next_track();
        self.log("Redid playlist edit.");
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

    pub(crate) fn remove_selected_from_playlist(&mut self) {
        if self.selected_rows.is_empty() || !self.can_remove_from_active_playlist() {
            return;
        }
        let remove_ids: BTreeSet<TrackId> = self
            .selected_rows
            .iter()
            .filter_map(|&r| self.visible_track_ids.get(r).copied())
            .collect();
        self.push_undo_snapshot();
        if let Some(pl) = self.playlists.get_mut(self.active_playlist_idx) {
            pl.tracks.retain(|id| !remove_ids.contains(id));
            self.save_playlist_persist(self.active_playlist_idx);
            self.selected_rows.clear();
            self.primary_row = None;
            self.rebuild_visible_rows();
            self.queue_next_track();
        }
    }

    pub(crate) fn move_selected_rows(&mut self, delta: isize) {
        if !self.manual_reorder_allowed() {
            return;
        }
        let mut sel = self.selected_rows.clone();
        if sel.is_empty()
            && let Some(r) = self.primary_row
        {
            sel.insert(r);
        }
        self.push_undo_snapshot();
        let Some(pl) = self.playlists.get_mut(self.active_playlist_idx) else {
            self.undo_stack.pop();
            return;
        };
        let Some(new_sel) = reorder_selected_indices(&mut pl.tracks, &sel, delta) else {
            self.undo_stack.pop();
            return;
        };
        self.save_playlist_persist(self.active_playlist_idx);
        let new_primary = if delta < 0 {
            new_sel.iter().next().copied()
        } else {
            new_sel.iter().next_back().copied()
        };
        self.primary_row = new_primary;
        self.selected_rows = new_sel;
        if let Some(p) = new_primary {
            self.scroll_to_row = Some(p);
        }
        self.rebuild_visible_rows();
        self.queue_next_track();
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
    fn compute_display_row_offsets_tracks_header_and_track_heights() {
        let rows = vec![
            PlaylistDisplayRow::GroupHeader {
                group_key: "a\0b".into(),
                sample_track_id: TrackId(1),
                artist: "A".into(),
                album: "B".into(),
                date: "2020".into(),
                codec: "FLAC".into(),
                track_rows: 0..2,
                total_ms: 1000,
                collapsed: false,
            },
            PlaylistDisplayRow::TrackRow(0),
            PlaylistDisplayRow::TrackRow(1),
        ];
        let offsets = compute_display_row_offsets(&rows, 22.0);
        assert_eq!(offsets, vec![0.0, 54.0, 76.0, 98.0]);
    }
}

