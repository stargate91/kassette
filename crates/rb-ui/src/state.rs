use crate::RustbarApp;
use crate::extra_panes::VuMeterStyle;
use crate::panes::PaneKind;
use crate::panes::visuals::SpectrumStyle;
use crate::shortcuts::{ShortcutAction, ShortcutCombo, default_shortcuts};
use crate::theme::ThemeConfig;
use egui_tiles::Tree;
use rb_audio::AudioCommand;
use rb_audio::OutputMode;
use rb_audio::dsp::{
    CrossfeedConfig, DownmixMode, DspKind, EqConfig, ParametricEqConfig, SkipSilenceConfig,
    TrackCrossfadeConfig,
};
use rb_core::{PlaybackOrder, Playlist, PlaylistId, ReplayGainMode, TagMap, Track, TrackId};
use rb_titlefmt::{QueryExpr, StyledSpan, TitleFormat};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AlbumSortMode {
    #[default]
    Artist,
    Album,
    YearDesc,
    RecentlyAdded,
    MostPlayed,
}

impl AlbumSortMode {
    pub const ALL: [Self; 5] = [
        Self::Artist,
        Self::Album,
        Self::YearDesc,
        Self::RecentlyAdded,
        Self::MostPlayed,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Artist => "Artist (A–Z)",
            Self::Album => "Album (A–Z)",
            Self::YearDesc => "Year (Newest)",
            Self::RecentlyAdded => "Recently Added",
            Self::MostPlayed => "Most Played",
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct AlbumCard {
    pub(crate) artist: String,
    pub(crate) album: String,
    pub(crate) year: String,
    pub(crate) sample_track_id: TrackId,
    pub(crate) track_ids: Vec<TrackId>,
    pub(crate) total_ms: u64,
    pub(crate) added_max: i64,
    pub(crate) play_count_sum: u32,
    pub(crate) codec: String,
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

fn push_unique_ci(out: &mut Vec<String>, val: &str) {
    let trimmed = val.trim();
    if !trimmed.is_empty() && !out.iter().any(|x| x.eq_ignore_ascii_case(trimmed)) {
        out.push(trimmed.to_string());
    }
}

pub(crate) fn resolve_library_artists(track: &Track) -> Vec<String> {
    let mut out = Vec::new();
    for key in ["ALBUM ARTIST", "ALBUMARTIST"] {
        for v in track.tags.get_all(key) {
            for part in TagMap::split_multi_value(v) {
                push_unique_ci(&mut out, &part);
            }
        }
        if !out.is_empty() {
            return out;
        }
    }
    for v in track.tags.get_all("ARTIST") {
        for part in TagMap::split_multi_value(v) {
            push_unique_ci(&mut out, &part);
        }
    }
    if out.is_empty() {
        out.push(rb_titlefmt::resolve_field("album artist", track).text);
    }
    out
}

pub(crate) fn resolve_track_genres(track: &Track) -> Vec<String> {
    let mut out = Vec::new();
    for v in track.tags.get_all("GENRE") {
        for part in TagMap::split_multi_value(v) {
            push_unique_ci(&mut out, &part);
        }
    }
    if out.is_empty() {
        out.push("[Unknown Genre]".to_string());
    }
    out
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

#[derive(Clone)]
pub(crate) struct TagFieldEntry {
    pub(crate) key: String,
    pub(crate) label: String,
    pub(crate) value: String,
    pub(crate) mixed: bool,
    pub(crate) changed: bool,
    pub(crate) is_custom: bool,
    pub(crate) removed: bool,
}

#[derive(Clone)]
pub(crate) struct TagEditDraft {
    pub(crate) track_ids: Vec<TrackId>,
    pub(crate) fields: Vec<TagFieldEntry>,
    pub(crate) new_key: String,
    pub(crate) new_value: String,
    pub(crate) dirty: bool,
}

impl TagEditDraft {
    pub(crate) fn from_tracks(tracks: &[Track]) -> Self {
        const STANDARD: &[(&str, &str)] = &[
            ("TITLE", "Title"),
            ("ARTIST", "Artist"),
            ("ALBUM", "Album"),
            ("ALBUM ARTIST", "Album Artist"),
            ("DATE", "Date"),
            ("TRACKNUMBER", "Track #"),
            ("DISCNUMBER", "Disc #"),
            ("GENRE", "Genre"),
            ("COMMENT", "Comment"),
            ("COMPOSER", "Composer"),
            ("PUBLISHER", "Publisher"),
            ("LYRICS", "Lyrics"),
        ];

        let mut fields = Vec::new();
        let mut seen = BTreeSet::new();

        for &(key, label) in STANDARD {
            seen.insert(key.to_string());
            fields.push(Self::build_entry(key, label, false, tracks));
        }

        let mut extra_keys = BTreeSet::new();
        for t in tracks {
            for (k, _) in t.tags.iter() {
                if !seen.contains(k) && !k.starts_with("REPLAYGAIN_") {
                    extra_keys.insert(k.to_string());
                }
            }
        }
        for key in extra_keys {
            fields.push(Self::build_entry(&key, &key, true, tracks));
        }

        Self {
            track_ids: tracks.iter().map(|t| t.id).collect(),
            fields,
            new_key: String::new(),
            new_value: String::new(),
            dirty: false,
        }
    }

    fn build_entry(key: &str, label: &str, is_custom: bool, tracks: &[Track]) -> TagFieldEntry {
        let mut first_val: Option<String> = None;
        let mut mixed = false;
        for (i, t) in tracks.iter().enumerate() {
            let sep = if TagMap::is_multi_value_key(key) { "; " } else { ", " };
            let v = t.tags.joined(key, sep).unwrap_or_default();
            if i == 0 {
                first_val = Some(v);
            } else if first_val.as_deref() != Some(v.as_str()) {
                mixed = true;
                break;
            }
        }
        TagFieldEntry {
            key: key.to_string(),
            label: label.to_string(),
            value: if mixed {
                String::new()
            } else {
                first_val.unwrap_or_default()
            },
            mixed,
            changed: false,
            is_custom,
            removed: false,
        }
    }

    pub(crate) fn add_custom_field(&mut self) {
        let key = TagMap::normalize_key(&self.new_key);
        if key.is_empty() {
            return;
        }
        if let Some(existing) = self.fields.iter_mut().find(|f| f.key == key) {
            existing.value = self.new_value.clone();
            existing.mixed = false;
            existing.changed = true;
            existing.removed = false;
        } else {
            self.fields.push(TagFieldEntry {
                label: key.clone(),
                key,
                value: self.new_value.clone(),
                mixed: false,
                changed: true,
                is_custom: true,
                removed: false,
            });
        }
        self.new_key.clear();
        self.new_value.clear();
        self.dirty = true;
    }

    pub(crate) fn apply_to_tag_map(&self, tags: &mut TagMap) {
        for f in &self.fields {
            if f.removed {
                tags.set_multi(&f.key, "");
            } else if f.changed {
                tags.set_multi(&f.key, f.value.trim());
            }
        }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LibraryViewMode {
    #[default]
    ArtistAlbum,
    Album,
    Artist,
    Genre,
    Year,
    FolderStructure,
}

impl LibraryViewMode {
    pub const ALL: [Self; 6] = [
        Self::ArtistAlbum,
        Self::Album,
        Self::Artist,
        Self::Genre,
        Self::Year,
        Self::FolderStructure,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::ArtistAlbum => "Artist / Album",
            Self::Album => "Album",
            Self::Artist => "Artist",
            Self::Genre => "Genre",
            Self::Year => "Year",
            Self::FolderStructure => "Folder Structure",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct LibraryTreeNode {
    pub(crate) label: String,
    pub(crate) key: String,
    pub(crate) filter_artist_album: Option<(String, Option<String>)>,
    pub(crate) track_ids: Vec<TrackId>,
    pub(crate) children: Vec<LibraryTreeNode>,
}

#[derive(Default)]
struct FolderBuildNode {
    track_ids: Vec<TrackId>,
    children: BTreeMap<String, FolderBuildNode>,
}

impl FolderBuildNode {
    fn into_tree(self, prefix: &str) -> Vec<LibraryTreeNode> {
        self.children
            .into_iter()
            .map(|(name, child)| {
                let key = if prefix.is_empty() {
                    name.clone()
                } else {
                    format!("{prefix}/{name}")
                };
                let mut all_ids = child.track_ids.clone();
                let children = child.into_tree(&key);
                for c in &children {
                    all_ids.extend_from_slice(&c.track_ids);
                }
                LibraryTreeNode {
                    label: name,
                    key,
                    filter_artist_album: None,
                    track_ids: all_ids,
                    children,
                }
            })
            .collect()
    }
}

fn relative_folder_segments(track: &Track, roots: &[PathBuf]) -> Vec<String> {
    if track.is_stream() {
        return vec!["[Radio / Streams]".to_string()];
    }
    let Some(parent) = track.path.parent() else {
        return vec!["[Root]".to_string()];
    };
    let best_root = roots
        .iter()
        .filter(|r| parent.starts_with(r))
        .max_by_key(|r| r.as_os_str().len());
    let mut segs: Vec<String> = Vec::new();
    if let Some(root) = best_root {
        let root_name = root
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| root.to_string_lossy().into_owned());
        segs.push(root_name);
        if let Ok(rel) = parent.strip_prefix(root) {
            for comp in rel.components() {
                if let std::path::Component::Normal(s) = comp {
                    segs.push(s.to_string_lossy().into_owned());
                }
            }
        }
    } else {
        for comp in parent.components() {
            match comp {
                std::path::Component::Prefix(p) => {
                    segs.push(p.as_os_str().to_string_lossy().into_owned());
                }
                std::path::Component::Normal(s) => {
                    segs.push(s.to_string_lossy().into_owned());
                }
                _ => {}
            }
        }
    }
    if segs.is_empty() {
        segs.push("[Root]".to_string());
    }
    segs
}

pub(crate) fn build_library_tree(
    tracks: &[Track],
    mode: LibraryViewMode,
    roots: &[PathBuf],
) -> Vec<LibraryTreeNode> {
    match mode {
        LibraryViewMode::ArtistAlbum => {
            let mut tree: BTreeMap<String, BTreeMap<String, Vec<TrackId>>> = BTreeMap::new();
            for t in tracks {
                let alb = {
                    let a = rb_titlefmt::resolve_field("album", t).text;
                    if a.is_empty() { "[Single Tracks]".into() } else { a }
                };
                for art in resolve_library_artists(t) {
                    tree.entry(art).or_default().entry(alb.clone()).or_default().push(t.id);
                }
            }
            tree.into_iter()
                .map(|(art, albs)| {
                    let mut all_ids = Vec::new();
                    let children: Vec<LibraryTreeNode> = albs
                        .into_iter()
                        .map(|(alb, ids)| {
                            all_ids.extend_from_slice(&ids);
                            LibraryTreeNode {
                                label: alb.clone(),
                                key: format!("aa:{art}\0{alb}"),
                                filter_artist_album: Some((art.clone(), Some(alb))),
                                track_ids: ids,
                                children: Vec::new(),
                            }
                        })
                        .collect();
                    LibraryTreeNode {
                        label: art.clone(),
                        key: format!("aa:{art}"),
                        filter_artist_album: Some((art, None)),
                        track_ids: all_ids,
                        children,
                    }
                })
                .collect()
        }
        LibraryViewMode::Album => {
            let mut map: BTreeMap<String, Vec<TrackId>> = BTreeMap::new();
            for t in tracks {
                let alb = {
                    let a = rb_titlefmt::resolve_field("album", t).text;
                    if a.is_empty() { "[Single Tracks]".into() } else { a }
                };
                map.entry(alb).or_default().push(t.id);
            }
            map.into_iter()
                .map(|(alb, ids)| LibraryTreeNode {
                    key: format!("alb:{alb}"),
                    label: alb,
                    filter_artist_album: None,
                    track_ids: ids,
                    children: Vec::new(),
                })
                .collect()
        }
        LibraryViewMode::Artist => {
            let mut map: BTreeMap<String, Vec<TrackId>> = BTreeMap::new();
            for t in tracks {
                for art in resolve_library_artists(t) {
                    map.entry(art).or_default().push(t.id);
                }
            }
            map.into_iter()
                .map(|(art, ids)| LibraryTreeNode {
                    key: format!("art:{art}"),
                    filter_artist_album: Some((art.clone(), None)),
                    label: art,
                    track_ids: ids,
                    children: Vec::new(),
                })
                .collect()
        }
        LibraryViewMode::Genre | LibraryViewMode::Year => {
            type GroupedAlbumMap = BTreeMap<String, BTreeMap<String, (String, String, Vec<TrackId>)>>;
            let mut tree: GroupedAlbumMap = BTreeMap::new();
            for t in tracks {
                let groups: Vec<String> = if mode == LibraryViewMode::Genre {
                    resolve_track_genres(t)
                } else {
                    let d = t.tags.get_first("DATE").unwrap_or("").trim();
                    let yr: String = d.chars().take(4).collect();
                    let label = if yr.len() == 4 && yr.chars().all(|c| c.is_ascii_digit()) {
                        yr
                    } else if !d.is_empty() {
                        d.to_string()
                    } else {
                        "[Unknown Year]".into()
                    };
                    vec![label]
                };
                let art = rb_titlefmt::resolve_field("album artist", t).text;
                let alb = {
                    let a = rb_titlefmt::resolve_field("album", t).text;
                    if a.is_empty() { "[Single Tracks]".into() } else { a }
                };
                let sub_label = if art.is_empty() {
                    alb.clone()
                } else {
                    format!("{art} - {alb}")
                };
                for group in groups {
                    let entry = tree
                        .entry(group)
                        .or_default()
                        .entry(sub_label.clone())
                        .or_insert_with(|| (art.clone(), alb.clone(), Vec::new()));
                    entry.2.push(t.id);
                }
            }
            let mut nodes: Vec<LibraryTreeNode> = tree
                .into_iter()
                .map(|(grp, subs)| {
                    let mut all_ids = Vec::new();
                    let children: Vec<LibraryTreeNode> = subs
                        .into_iter()
                        .map(|(sub_lbl, (art, alb, ids))| {
                            all_ids.extend_from_slice(&ids);
                            LibraryTreeNode {
                                key: format!("{}:{grp}\0{sub_lbl}", mode.label()),
                                label: sub_lbl,
                                filter_artist_album: (!art.is_empty()).then_some((art, Some(alb))),
                                track_ids: ids,
                                children: Vec::new(),
                            }
                        })
                        .collect();
                    LibraryTreeNode {
                        key: format!("{}:{grp}", mode.label()),
                        label: grp,
                        filter_artist_album: None,
                        track_ids: all_ids,
                        children,
                    }
                })
                .collect();
            if mode == LibraryViewMode::Year {
                nodes.sort_by(|a, b| b.label.cmp(&a.label));
            }
            nodes
        }
        LibraryViewMode::FolderStructure => {
            let mut root = FolderBuildNode::default();
            for t in tracks {
                let segs = relative_folder_segments(t, roots);
                let mut cur = &mut root;
                for seg in segs {
                    cur = cur.children.entry(seg).or_default();
                }
                cur.track_ids.push(t.id);
            }
            root.into_tree("dir")
        }
    }
}

pub(crate) fn build_album_cards(tracks: &[Track]) -> Vec<AlbumCard> {
    let mut map: BTreeMap<(String, String), AlbumCard> = BTreeMap::new();
    for t in tracks {
        let artist = rb_titlefmt::resolve_field("album artist", t).text;
        let album_raw = rb_titlefmt::resolve_field("album", t).text;
        let album = if album_raw.is_empty() {
            "[Single Tracks]".to_string()
        } else {
            album_raw
        };
        let key = (artist.to_ascii_lowercase(), album.to_ascii_lowercase());
        let year = t.tags.get_first("DATE").unwrap_or("").to_string();
        let entry = map.entry(key).or_insert_with(|| AlbumCard {
            artist: artist.clone(),
            album: album.clone(),
            year: year.clone(),
            sample_track_id: t.id,
            track_ids: Vec::new(),
            total_ms: 0,
            added_max: t.added_unix_secs,
            play_count_sum: 0,
            codec: t.audio.codec.clone(),
        });
        if entry.year.is_empty() && !year.is_empty() {
            entry.year = year;
        }
        entry.track_ids.push(t.id);
        entry.total_ms = entry.total_ms.saturating_add(t.effective_duration_ms());
        entry.added_max = entry.added_max.max(t.added_unix_secs);
        entry.play_count_sum = entry.play_count_sum.saturating_add(t.play_count);
    }
    map.into_values().collect()
}

pub(crate) fn track_matches_album_filter(
    t: &Track,
    artist: &str,
    album: Option<&str>,
) -> bool {
    let joined_art = rb_titlefmt::resolve_field("album artist", t).text;
    let matches_art = joined_art.eq_ignore_ascii_case(artist)
        || resolve_library_artists(t)
            .iter()
            .any(|a| a.eq_ignore_ascii_case(artist));
    if !matches_art {
        return false;
    }
    if let Some(alb) = album {
        let t_alb = rb_titlefmt::resolve_field("album", t).text;
        let eff_alb = if t_alb.is_empty() { "[Single Tracks]" } else { t_alb.as_str() };
        if !eff_alb.eq_ignore_ascii_case(alb) {
            return false;
        }
    }
    true
}

pub(crate) fn tracks_matching_album(
    tracks: &[Track],
    artist: &str,
    album: Option<&str>,
) -> Vec<TrackId> {
    tracks
        .iter()
        .filter(|t| track_matches_album_filter(t, artist, album))
        .map(|t| t.id)
        .collect()
}

#[derive(Clone)]
pub(crate) struct PlaylistSnapshot {
    pub(crate) playlist_idx: usize,
    pub(crate) tracks: Vec<TrackId>,
}

pub(crate) fn mix_seed(mut x: u64) -> u64 {
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    if x == 0 { 0x9e37_79b9_7f4a_7c15 } else { x }
}

fn fisher_yates<T>(items: &mut [T], mut seed: u64) {
    let len = items.len();
    for i in (1..len).rev() {
        seed = mix_seed(seed);
        let j = (seed as usize) % (i + 1);
        items.swap(i, j);
    }
}

pub(crate) fn build_shuffle_order(
    order: PlaybackOrder,
    visible: &[TrackId],
    track_index: &std::collections::HashMap<TrackId, usize>,
    all_tracks: &[Track],
    seed: u64,
) -> Vec<usize> {
    let len = visible.len();
    if len <= 1 {
        return (0..len).collect();
    }
    match order {
        PlaybackOrder::ShuffleAlbums | PlaybackOrder::ShuffleFolders => {
            let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
            for (row_idx, &tid) in visible.iter().enumerate() {
                let key = if let Some(&ti) = track_index.get(&tid)
                    && let Some(t) = all_tracks.get(ti)
                {
                    if order == PlaybackOrder::ShuffleAlbums {
                        let art = rb_titlefmt::resolve_field("album artist", t).text;
                        let alb = rb_titlefmt::resolve_field("album", t).text;
                        format!("{}\0{}", art.to_ascii_lowercase(), alb.to_ascii_lowercase())
                    } else {
                        t.path
                            .parent()
                            .map(|p| p.to_string_lossy().to_ascii_lowercase())
                            .unwrap_or_default()
                    }
                } else {
                    format!("__row_{row_idx}")
                };
                groups.entry(key).or_default().push(row_idx);
            }
            let mut group_vecs: Vec<Vec<usize>> = groups.into_values().collect();
            fisher_yates(&mut group_vecs, seed);
            group_vecs.into_iter().flatten().collect()
        }
        _ => {
            let mut flat: Vec<usize> = (0..len).collect();
            fisher_yates(&mut flat, seed);
            flat
        }
    }
}

pub(crate) fn next_index_for_order(
    order: PlaybackOrder,
    current: usize,
    len: usize,
    shuffle_order: &[usize],
    shuffle_cursor: usize,
    random_seed: u64,
) -> Option<usize> {
    if len == 0 {
        return None;
    }
    match order {
        PlaybackOrder::Default => (current + 1 < len).then_some(current + 1),
        PlaybackOrder::RepeatPlaylist => Some((current + 1) % len),
        PlaybackOrder::RepeatTrack => Some(current.min(len - 1)),
        PlaybackOrder::Random => {
            if len == 1 {
                Some(0)
            } else {
                let mixed = mix_seed(random_seed ^ (current as u64).wrapping_add(1));
                let mut pick = (mixed as usize) % len;
                if pick == current {
                    pick = (current + 1) % len;
                }
                Some(pick)
            }
        }
        PlaybackOrder::ShuffleTracks
        | PlaybackOrder::ShuffleAlbums
        | PlaybackOrder::ShuffleFolders => {
            if shuffle_order.is_empty() {
                None
            } else {
                let pos = shuffle_order
                    .iter()
                    .position(|&r| r == current)
                    .unwrap_or(shuffle_cursor);
                Some(shuffle_order[(pos + 1) % shuffle_order.len()])
            }
        }
    }
}

pub(crate) fn reorder_manual_track(tracks: &mut Vec<TrackId>, from: usize, to: usize) -> bool {
    if from == to || from >= tracks.len() || to >= tracks.len() {
        return false;
    }
    let moved = tracks.remove(from);
    tracks.insert(to, moved);
    true
}

pub(crate) fn reorder_selected_indices(
    tracks: &mut [TrackId],
    selected: &BTreeSet<usize>,
    delta: isize,
) -> Option<BTreeSet<usize>> {
    if tracks.len() < 2 || selected.is_empty() || delta == 0 {
        return None;
    }
    let mut new_sel = BTreeSet::new();
    let mut changed = false;
    if delta < 0 {
        let mut sorted: Vec<usize> = selected.iter().copied().filter(|&i| i < tracks.len()).collect();
        sorted.sort_unstable();
        for idx in sorted {
            if idx > 0 && !new_sel.contains(&(idx - 1)) {
                tracks.swap(idx, idx - 1);
                new_sel.insert(idx - 1);
                changed = true;
            } else {
                new_sel.insert(idx);
            }
        }
    } else {
        let mut sorted: Vec<usize> = selected.iter().copied().filter(|&i| i < tracks.len()).collect();
        sorted.sort_unstable();
        for idx in sorted.into_iter().rev() {
            if idx + 1 < tracks.len() && !new_sel.contains(&(idx + 1)) {
                tracks.swap(idx, idx + 1);
                new_sel.insert(idx + 1);
                changed = true;
            } else {
                new_sel.insert(idx);
            }
        }
    }
    changed.then_some(new_sel)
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
        self.active_playlist_idx > 0
            && self
                .playlists
                .get(self.active_playlist_idx)
                .is_some_and(|pl| pl.auto_query.is_none())
    }

    pub(crate) fn sync_playing_row_idx(&mut self) {
        self.playing_row_idx = self
            .playing_track_id
            .and_then(|tid| self.visible_track_ids.iter().position(|&id| id == tid));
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

    pub(crate) fn toggle_mute(&mut self) {
        self.muted = !self.muted;
        let effective = if self.muted { 0.0 } else { self.volume };
        self.audio.send(AudioCommand::SetVolume(effective));
    }

    pub(crate) fn apply_volume_change(&mut self, new_vol: f32) {
        self.volume = new_vol.clamp(0.0, 1.0);
        if self.volume > 0.0 {
            self.muted = false;
        }
        let effective = if self.muted { 0.0 } else { self.volume };
        self.audio.send(AudioCommand::SetVolume(effective));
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
        if from == 0 || to == 0 || from == to || from >= self.playlists.len() || to >= self.playlists.len() {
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
        if idx == 0 || pl.auto_query.is_some() || pl.tracks.len() < 2 {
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
                self.random_seed = mix_seed(self.random_seed ^ (idx as u64 + 1));
                fisher_yates(&mut new_tracks, self.random_seed);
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

    pub(crate) fn rebuild_shuffle_deck(&mut self) {
        self.random_seed = mix_seed(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0x9e37_79b9_7f4a_7c15),
        );
        self.shuffle_order = build_shuffle_order(
            self.playback_order,
            &self.visible_track_ids,
            &self.track_index,
            &self.tracks,
            self.random_seed,
        );
        self.shuffle_cursor = 0;
    }

    pub(crate) fn play_visible_row(&mut self, row_idx: usize) {
        let Some(&tid) = self.visible_track_ids.get(row_idx) else {
            return;
        };
        self.play_track_id(tid, Some(row_idx), true);
    }

    pub(crate) fn play_track_id(
        &mut self,
        tid: TrackId,
        row_idx: Option<usize>,
        record_history: bool,
    ) {
        let Some(track) = self.get_track(tid).cloned() else {
            return;
        };
        self.abx_playback_active = false;
        self.queued_next_from_queue = None;
        self.random_seed = mix_seed(self.random_seed ^ (tid.0 as u64));
        if record_history
            && let Some(prev) = self.playing_track_id
            && prev != tid
        {
            self.play_history.push(prev);
            if self.play_history.len() > 200 {
                self.play_history.remove(0);
            }
        }
        let rg = track.replay_gain.linear_gain(
            self.replay_gain_mode,
            self.rg_preamp_db,
            self.rg_prevent_clipping,
        );
        self.audio.send(AudioCommand::PlayTrack {
            track,
            replay_gain_linear: rg,
        });
        self.playing_track_id = Some(tid);
        self.playing_row_idx = row_idx.or_else(|| {
            self.visible_track_ids.iter().position(|&id| id == tid)
        });
        self.queue_next_track();
    }

    pub(crate) fn next_row_index(&self, current: usize) -> Option<usize> {
        next_index_for_order(
            self.playback_order,
            current,
            self.visible_track_ids.len(),
            &self.shuffle_order,
            self.shuffle_cursor,
            self.random_seed,
        )
    }

    fn resolve_next_track_candidate(&self) -> Option<(TrackId, bool)> {
        if self.stop_after_current {
            return None;
        }
        if let Some(&q_tid) = self.playback_queue.first()
            && self.get_track(q_tid).is_some()
        {
            return Some((q_tid, true));
        }
        if self.playback_follows_cursor
            && let Some(cursor_row) = self.primary_row
            && Some(cursor_row) != self.playing_row_idx
            && let Some(&tid) = self.visible_track_ids.get(cursor_row)
        {
            return Some((tid, false));
        }
        let cur_row = self.playing_row_idx?;
        let next_idx = self.next_row_index(cur_row)?;
        let tid = self.visible_track_ids.get(next_idx).copied()?;
        Some((tid, false))
    }

    pub(crate) fn queue_next_track(&mut self) {
        let Some((tid, from_queue)) = self.resolve_next_track_candidate() else {
            self.queued_next_from_queue = None;
            self.audio.send(AudioCommand::QueueNext(None));
            return;
        };
        let Some((track_clone, rg)) = self.get_track(tid).map(|t| {
            let rg = t.replay_gain.linear_gain(
                self.replay_gain_mode,
                self.rg_preamp_db,
                self.rg_prevent_clipping,
            );
            (t.clone(), rg)
        }) else {
            self.queued_next_from_queue = None;
            self.audio.send(AudioCommand::QueueNext(None));
            return;
        };
        self.queued_next_from_queue = from_queue.then_some(tid);
        self.audio.send(AudioCommand::QueueNext(Some((track_clone, rg))));
    }

    pub(crate) fn enqueue_tracks(&mut self, tids: &[TrackId], front: bool) {
        if tids.is_empty() {
            return;
        }
        if front {
            for &tid in tids.iter().rev() {
                self.playback_queue.insert(0, tid);
            }
        } else {
            self.playback_queue.extend_from_slice(tids);
        }
        self.queue_next_track();
    }

    pub(crate) fn remove_tracks_from_queue(&mut self, tids: &[TrackId]) {
        if tids.is_empty() {
            return;
        }
        self.playback_queue.retain(|id| !tids.contains(id));
        self.queue_next_track();
    }

    pub(crate) fn flush_queue(&mut self) {
        self.playback_queue.clear();
        self.queue_next_track();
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

    pub(crate) fn play_next(&mut self) {
        if !self.playback_queue.is_empty() {
            let tid = self.playback_queue.remove(0);
            self.play_track_id(tid, None, true);
            return;
        }
        if self.playback_follows_cursor
            && let Some(cursor_row) = self.primary_row
            && Some(cursor_row) != self.playing_row_idx
            && cursor_row < self.visible_track_ids.len()
        {
            self.play_visible_row(cursor_row);
            return;
        }
        let next_idx = match self.playing_row_idx {
            Some(r) => self.next_row_index(r),
            None => (!self.visible_track_ids.is_empty()).then_some(0),
        };
        if let Some(idx) = next_idx {
            self.play_visible_row(idx);
        }
    }

    pub(crate) fn play_prev(&mut self) {
        if matches!(
            self.playback_order,
            PlaybackOrder::Random
                | PlaybackOrder::ShuffleTracks
                | PlaybackOrder::ShuffleAlbums
                | PlaybackOrder::ShuffleFolders
        ) && let Some(prev_id) = self.play_history.pop()
        {
            self.play_track_id(prev_id, None, false);
            return;
        }
        if self.visible_track_ids.is_empty() {
            return;
        }
        let prev_idx = match self.playing_row_idx {
            Some(r) if r > 0 => r - 1,
            _ => 0,
        };
        self.play_visible_row(prev_idx);
    }

    pub(crate) fn selected_tracks(&self) -> Vec<Track> {
        let mut out: Vec<Track> = self
            .selected_rows
            .iter()
            .filter_map(|&r| self.visible_track_ids.get(r).copied())
            .filter_map(|tid| self.get_track(tid).cloned())
            .collect();
        if out.is_empty()
            && let Some(tid) = self.playing_track_id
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
    use rb_core::{AudioProperties, ReplayGainInfo};
    use std::path::PathBuf;

    fn make_track(id: i64, artist: &str, album: &str) -> Track {
        let mut tags = TagMap::new();
        tags.set_single("ARTIST", artist);
        if !album.is_empty() {
            tags.set_single("ALBUM", album);
        }
        Track {
            id: TrackId(id),
            path: PathBuf::from(format!("/music/{id}.flac")),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 100,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties::default(),
            replay_gain: ReplayGainInfo::default(),
            tags,
            rating: None,
            play_count: 0,
        }
    }

    #[test]
    fn build_album_tree_and_matching_handles_single_tracks() {
        let tracks = vec![
            make_track(1, "Autechre", "Amber"),
            make_track(2, "Autechre", ""),
            make_track(3, "Boards of Canada", "Geogaddi"),
        ];
        let tree = build_library_tree(&tracks, LibraryViewMode::ArtistAlbum, &[]);
        assert_eq!(tree.len(), 2);
        assert_eq!(tree[0].label, "Autechre");
        assert_eq!(tree[0].children.len(), 2);
        assert_eq!(tree[0].children[0].label, "Amber");
        assert_eq!(tree[0].children[0].track_ids.len(), 1);
        assert_eq!(tree[0].children[1].label, "[Single Tracks]");
        assert_eq!(tree[0].children[1].track_ids.len(), 1);
        assert_eq!(
            tracks_matching_album(&tracks, "autechre", Some("[Single Tracks]")),
            vec![TrackId(2)]
        );
    }

    #[test]
    fn next_index_and_manual_reorder_behave_cleanly() {
        assert_eq!(
            next_index_for_order(PlaybackOrder::Default, 2, 3, &[], 0, 1),
            None
        );
        assert_eq!(
            next_index_for_order(PlaybackOrder::RepeatPlaylist, 2, 3, &[], 0, 1),
            Some(0)
        );
        assert_eq!(
            next_index_for_order(PlaybackOrder::RepeatTrack, 1, 3, &[], 0, 1),
            Some(1)
        );
        assert_eq!(
            next_index_for_order(PlaybackOrder::ShuffleTracks, 2, 3, &[2, 0, 1], 0, 1),
            Some(0)
        );
        let rand_next = next_index_for_order(PlaybackOrder::Random, 1, 5, &[], 0, 42).unwrap();
        assert_ne!(rand_next, 1);
        assert!(rand_next < 5);

        let mut ids = vec![TrackId(10), TrackId(20), TrackId(30)];
        assert!(reorder_manual_track(&mut ids, 0, 2));
        assert_eq!(ids, vec![TrackId(20), TrackId(30), TrackId(10)]);
        assert!(!reorder_manual_track(&mut ids, 1, 1));

        let mut block = BTreeSet::from([1, 2]);
        block = reorder_selected_indices(&mut ids, &block, -1).unwrap();
        assert_eq!(ids, vec![TrackId(30), TrackId(10), TrackId(20)]);
        assert_eq!(block, BTreeSet::from([0, 1]));
    }

    #[test]
    fn build_album_cards_aggregates_duration_and_counts() {
        let mut t1 = make_track(1, "Burial", "Untrue");
        t1.audio.duration_ms = 120_000;
        t1.play_count = 3;
        t1.tags.set_single("DATE", "2007");
        let mut t2 = make_track(2, "burial", "untrue");
        t2.audio.duration_ms = 180_000;
        t2.play_count = 2;
        let cards = build_album_cards(&[t1, t2]);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].track_ids, vec![TrackId(1), TrackId(2)]);
        assert_eq!(cards[0].total_ms, 300_000);
        assert_eq!(cards[0].play_count_sum, 5);
        assert_eq!(cards[0].year, "2007");
    }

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

    #[test]
    fn library_tree_supports_folder_genre_year_and_artist_album() {
        let mut t1 = make_track(1, "Deepbass", "INTRA03");
        t1.path = PathBuf::from(r"C:\Music\Techno\Deepbass\01.flac");
        t1.tags.set_single("GENRE", "Techno");
        t1.tags.set_single("DATE", "2026-05-01");

        let mut t2 = make_track(2, "Burial", "Untrue");
        t2.path = PathBuf::from(r"C:\Music\Dubstep\Burial\01.flac");
        t2.tags.set_single("GENRE", "Dubstep");
        t2.tags.set_single("DATE", "2007");

        let tracks = vec![t1, t2];
        let roots = vec![PathBuf::from(r"C:\Music")];

        let dir_tree = build_library_tree(&tracks, LibraryViewMode::FolderStructure, &roots);
        assert_eq!(dir_tree.len(), 1);
        assert_eq!(dir_tree[0].label, "Music");
        assert_eq!(dir_tree[0].track_ids, vec![TrackId(2), TrackId(1)]);
        assert_eq!(dir_tree[0].children.len(), 2);
        assert_eq!(dir_tree[0].children[0].label, "Dubstep");
        assert_eq!(dir_tree[0].children[1].label, "Techno");

        let genre_tree = build_library_tree(&tracks, LibraryViewMode::Genre, &roots);
        assert_eq!(genre_tree[0].label, "Dubstep");
        assert_eq!(genre_tree[1].label, "Techno");

        let year_tree = build_library_tree(&tracks, LibraryViewMode::Year, &roots);
        assert_eq!(year_tree[0].label, "2026");
        assert_eq!(year_tree[1].label, "2007");
    }

    #[test]
    fn multi_artist_and_genre_expand_in_library_tree_matching_and_draft() {
        let mut t = make_track(10, "", "Split EP");
        t.tags.set_multi("ARTIST", "Artist1; Artist2");
        t.tags.set_multi("GENRE", "Techno; Ambient");

        let artists = resolve_library_artists(&t);
        assert_eq!(artists, vec!["Artist1", "Artist2"]);
        assert_eq!(rb_titlefmt::resolve_field("artist", &t).text, "Artist1, Artist2");

        let tree = build_library_tree(&[t.clone()], LibraryViewMode::ArtistAlbum, &[]);
        assert_eq!(tree.len(), 2);
        assert_eq!(tree[0].label, "Artist1");
        assert_eq!(tree[1].label, "Artist2");
        assert!(track_matches_album_filter(&t, "Artist2", Some("Split EP")));
        assert!(track_matches_album_filter(&t, "Artist1, Artist2", Some("Split EP")));

        let genre_tree = build_library_tree(&[t.clone()], LibraryViewMode::Genre, &[]);
        assert_eq!(genre_tree.len(), 2);
        assert_eq!(genre_tree[0].label, "Ambient");
        assert_eq!(genre_tree[1].label, "Techno");

        let mut draft = TagEditDraft::from_tracks(&[t.clone()]);
        let artist_entry = draft.fields.iter_mut().find(|f| f.key == "ARTIST").unwrap();
        assert_eq!(artist_entry.value, "Artist1; Artist2");
        artist_entry.value = "Artist1; Artist2; Artist3".into();
        artist_entry.changed = true;
        let mut tags = t.tags.clone();
        draft.apply_to_tag_map(&mut tags);
        assert_eq!(tags.get_all("ARTIST"), ["Artist1", "Artist2", "Artist3"]);
    }
}

