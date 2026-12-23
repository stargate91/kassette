use rb_core::{TagMap, Track, TrackId};
use rb_titlefmt::QueryExpr;
use serde::{Deserialize, Serialize};
use std::borrow::Borrow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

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
    pub(crate) track_id: Option<TrackId>,
    pub(crate) filter_artist_album: Option<(String, Option<String>)>,
    pub(crate) track_ids: Arc<Vec<TrackId>>,
    pub(crate) children: Vec<LibraryTreeNode>,
}

pub(crate) fn push_unique_ci(out: &mut Vec<String>, val: &str) {
    let trimmed = val.trim();
    if !trimmed.is_empty() && !out.iter().any(|x| x.eq_ignore_ascii_case(trimmed)) {
        out.push(trimmed.to_string());
    }
}

pub(crate) fn resolve_library_artists(track: &Track) -> Vec<String> {
    let mut out = Vec::new();
    for key in ["ALBUM ARTIST", "ALBUMARTIST"] {
        for v in track.tags.get_all(key) {
            for part in TagMap::split_multi_value_iter(v) {
                push_unique_ci(&mut out, part);
            }
        }
        if !out.is_empty() {
            return out;
        }
    }
    for v in track.tags.get_all("ARTIST") {
        for part in TagMap::split_multi_value_iter(v) {
            push_unique_ci(&mut out, part);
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
        for part in TagMap::split_multi_value_iter(v) {
            push_unique_ci(&mut out, part);
        }
    }
    if out.is_empty() {
        out.push("[Unknown Genre]".to_string());
    }
    out
}

fn track_filename_label(track: &Track) -> String {
    if track.is_stream() {
        let title = rb_titlefmt::resolve_field("title", track).text;
        return if title.is_empty() {
            track.path.to_string_lossy().into_owned()
        } else {
            title
        };
    }
    let base = track
        .path
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| track.path.to_string_lossy().into_owned());
    if let Some(sub) = track.subsong_index {
        let title = rb_titlefmt::resolve_field("title", track).text;
        if title.is_empty() {
            format!("{base} [#{sub}]")
        } else {
            format!("{base} [{sub:02}. {title}]")
        }
    } else {
        base
    }
}

fn format_library_track_label(track: &Track, mode: LibraryViewMode) -> String {
    if mode == LibraryViewMode::FolderStructure {
        return track_filename_label(track);
    }
    let title = rb_titlefmt::resolve_field("title", track).text;
    let display_title = if title.is_empty() {
        track_filename_label(track)
    } else {
        title
    };
    let trk = track
        .tags
        .get_first("TRACKNUMBER")
        .and_then(|s| s.split('/').next())
        .and_then(|s| s.trim().parse::<u32>().ok());
    let disc = track
        .tags
        .get_first("DISCNUMBER")
        .and_then(|s| s.split('/').next())
        .and_then(|s| s.trim().parse::<u32>().ok());
    match (mode, disc, trk) {
        (LibraryViewMode::Artist, _, _) => {
            let alb = rb_titlefmt::resolve_field("album", track).text;
            if alb.is_empty() {
                display_title
            } else if let Some(tno) = trk {
                format!("{alb} - {tno:02}. {display_title}")
            } else {
                format!("{alb} - {display_title}")
            }
        }
        (_, Some(d), Some(tno)) if d > 1 => format!("{d}.{tno:02} {display_title}"),
        (_, _, Some(tno)) => format!("{tno:02}. {display_title}"),
        _ => display_title,
    }
}

pub(crate) fn format_library_track_tooltip(track: &Track) -> String {
    let dur = rb_core::format_duration_ms(track.effective_duration_ms());
    let codec = if track.audio.codec.trim().is_empty() {
        String::new()
    } else if track.audio.sample_rate > 0 {
        format!(" · {} {} Hz", track.audio.codec, track.audio.sample_rate)
    } else {
        format!(" · {}", track.audio.codec)
    };
    format!("{}\n{dur}{codec}", track.path.display())
}

type TrackSortKey = (String, u32, u32, String, u32);

fn track_sort_key(track: &Track, mode: LibraryViewMode) -> TrackSortKey {
    let fname = track_filename_label(track).to_ascii_lowercase();
    let sub = track.subsong_index.unwrap_or(0);
    if mode == LibraryViewMode::FolderStructure {
        return (String::new(), 0, 0, fname, sub);
    }
    let alb = if mode == LibraryViewMode::Artist {
        rb_titlefmt::resolve_field("album", track)
            .text
            .to_ascii_lowercase()
    } else {
        String::new()
    };
    let disc = track
        .tags
        .get_first("DISCNUMBER")
        .and_then(|s| s.split('/').next())
        .and_then(|s| s.trim().parse::<u32>().ok())
        .unwrap_or(0);
    let trk = track
        .tags
        .get_first("TRACKNUMBER")
        .and_then(|s| s.split('/').next())
        .and_then(|s| s.trim().parse::<u32>().ok())
        .unwrap_or(0);
    (alb, disc, trk, fname, sub)
}

fn make_track_leaf_nodes(
    parent_key: &str,
    ids: &[TrackId],
    track_map: &HashMap<TrackId, &Track>,
    mode: LibraryViewMode,
) -> (Vec<TrackId>, Vec<LibraryTreeNode>) {
    let mut keyed: Vec<(TrackId, Option<TrackSortKey>)> = ids
        .iter()
        .map(|&id| (id, track_map.get(&id).map(|t| track_sort_key(t, mode))))
        .collect();
    keyed.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.0.cmp(&b.0.0)));
    let sorted: Vec<TrackId> = keyed.into_iter().map(|(id, _)| id).collect();
    let leaves = sorted
        .iter()
        .filter_map(|&tid| {
            let t = track_map.get(&tid)?;
            Some(LibraryTreeNode {
                label: format_library_track_label(t, mode),
                key: format!("{parent_key}\0t:{}", tid.0),
                track_id: Some(tid),
                filter_artist_album: None,
                track_ids: Arc::new(vec![tid]),
                children: Vec::new(),
            })
        })
        .collect();
    (sorted, leaves)
}

pub(crate) fn filter_library_tree(
    nodes: &[LibraryTreeNode],
    raw_query: &str,
    tracks: &[impl Borrow<Track>],
    track_index: &HashMap<TrackId, usize>,
) -> Vec<LibraryTreeNode> {
    let q_trim = raw_query.trim();
    if q_trim.is_empty() {
        return nodes.to_vec();
    }
    let expr = match QueryExpr::parse(q_trim) {
        Ok(q) => q,
        Err(e) => {
            tracing::debug!("Invalid library filter query '{q_trim}': {e}");
            None
        }
    };
    let needle = q_trim.to_lowercase();
    let mut query_buf = String::with_capacity(64);
    filter_nodes_recursive(
        nodes,
        expr.as_ref(),
        &needle,
        tracks,
        track_index,
        &mut query_buf,
    )
}

fn contains_icase(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if needle_lower.is_ascii() && haystack.is_ascii() {
        let nb = needle_lower.as_bytes();
        if nb.len() > haystack.len() {
            return false;
        }
        return haystack
            .as_bytes()
            .windows(nb.len())
            .any(|w| w.eq_ignore_ascii_case(nb));
    }
    haystack.to_lowercase().contains(needle_lower)
}

fn track_matches_library_filter(
    track: &Track,
    expr: Option<&QueryExpr>,
    needle: &str,
    query_buf: &mut String,
) -> bool {
    if let Some(q) = expr {
        return q.matches_with_scratch(track, query_buf);
    }
    if contains_icase(&track_filename_label(track), needle)
        || contains_icase(&track.path.to_string_lossy(), needle)
    {
        return true;
    }
    for key in ["TITLE", "ARTIST", "ALBUM ARTIST", "ALBUM", "GENRE", "DATE"] {
        if track
            .tags
            .get_all(key)
            .iter()
            .any(|v| contains_icase(v, needle))
        {
            return true;
        }
    }
    false
}

fn filter_nodes_recursive(
    nodes: &[LibraryTreeNode],
    expr: Option<&QueryExpr>,
    needle: &str,
    tracks: &[impl Borrow<Track>],
    track_index: &HashMap<TrackId, usize>,
    query_buf: &mut String,
) -> Vec<LibraryTreeNode> {
    let mut out = Vec::new();
    for node in nodes {
        if let Some(tid) = node.track_id {
            let matches_leaf = (expr.is_none() && contains_icase(&node.label, needle))
                || track_index
                    .get(&tid)
                    .and_then(|&i| tracks.get(i))
                    .map(Borrow::borrow)
                    .is_some_and(|t| track_matches_library_filter(t, expr, needle, query_buf));
            if matches_leaf {
                out.push(node.clone());
            }
            continue;
        }
        let folder_label_matches = expr.is_none() && contains_icase(&node.label, needle);
        if folder_label_matches {
            out.push(node.clone());
            continue;
        }
        let filtered_children = filter_nodes_recursive(
            &node.children,
            expr,
            needle,
            tracks,
            track_index,
            query_buf,
        );
        if !filtered_children.is_empty() {
            let mut sub_ids = Vec::new();
            for ch in &filtered_children {
                sub_ids.extend_from_slice(&ch.track_ids);
            }
            out.push(LibraryTreeNode {
                label: node.label.clone(),
                key: node.key.clone(),
                track_id: node.track_id,
                filter_artist_album: node.filter_artist_album.clone(),
                track_ids: Arc::new(sub_ids),
                children: filtered_children,
            });
        }
    }
    out
}

#[derive(Default)]
struct FolderBuildNode {
    track_ids: Vec<TrackId>,
    children: BTreeMap<String, FolderBuildNode>,
}

impl FolderBuildNode {
    fn into_tree(
        self,
        prefix: &str,
        track_map: &HashMap<TrackId, &Track>,
    ) -> Vec<LibraryTreeNode> {
        self.children
            .into_iter()
            .map(|(name, mut child)| {
                let key = if prefix.is_empty() {
                    name.clone()
                } else {
                    format!("{prefix}/{name}")
                };
                let direct_ids = std::mem::take(&mut child.track_ids);
                let mut children = child.into_tree(&key, track_map);
                let mut all_ids = Vec::new();
                for c in &children {
                    all_ids.extend_from_slice(&c.track_ids);
                }
                let (sorted_direct, direct_leaves) = make_track_leaf_nodes(
                    &key,
                    &direct_ids,
                    track_map,
                    LibraryViewMode::FolderStructure,
                );
                all_ids.extend_from_slice(&sorted_direct);
                children.extend(direct_leaves);
                LibraryTreeNode {
                    label: name,
                    key,
                    track_id: None,
                    filter_artist_album: None,
                    track_ids: Arc::new(all_ids),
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
    tracks: &[impl Borrow<Track>],
    mode: LibraryViewMode,
    roots: &[PathBuf],
) -> Vec<LibraryTreeNode> {
    let track_map: HashMap<TrackId, &Track> = tracks
        .iter()
        .map(Borrow::borrow)
        .filter(|t| t.in_library)
        .map(|t| (t.id, t))
        .collect();
    let lib_tracks = tracks.iter().map(Borrow::borrow).filter(|t| t.in_library);
    let mut alb_buf = String::with_capacity(64);
    let mut art_buf = String::with_capacity(64);
    match mode {
        LibraryViewMode::ArtistAlbum => {
            let mut tree: BTreeMap<String, BTreeMap<String, Vec<TrackId>>> = BTreeMap::new();
            for t in lib_tracks {
                alb_buf.clear();
                rb_titlefmt::resolve_field_into("album", t, &mut alb_buf);
                let alb = if alb_buf.is_empty() {
                    "[Single Tracks]".to_string()
                } else {
                    alb_buf.clone()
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
                            let alb_key = format!("aa:{art}\0{alb}");
                            let (sorted_ids, leaves) =
                                make_track_leaf_nodes(&alb_key, &ids, &track_map, mode);
                            all_ids.extend_from_slice(&sorted_ids);
                            LibraryTreeNode {
                                label: alb.clone(),
                                key: alb_key,
                                track_id: None,
                                filter_artist_album: Some((art.clone(), Some(alb))),
                                track_ids: Arc::new(sorted_ids),
                                children: leaves,
                            }
                        })
                        .collect();
                    LibraryTreeNode {
                        label: art.clone(),
                        key: format!("aa:{art}"),
                        track_id: None,
                        filter_artist_album: Some((art, None)),
                        track_ids: Arc::new(all_ids),
                        children,
                    }
                })
                .collect()
        }
        LibraryViewMode::Album => {
            let mut map: BTreeMap<String, Vec<TrackId>> = BTreeMap::new();
            for t in lib_tracks {
                alb_buf.clear();
                rb_titlefmt::resolve_field_into("album", t, &mut alb_buf);
                let alb = if alb_buf.is_empty() {
                    "[Single Tracks]".to_string()
                } else {
                    alb_buf.clone()
                };
                map.entry(alb).or_default().push(t.id);
            }
            map.into_iter()
                .map(|(alb, ids)| {
                    let key = format!("alb:{alb}");
                    let (sorted_ids, leaves) =
                        make_track_leaf_nodes(&key, &ids, &track_map, mode);
                    LibraryTreeNode {
                        key,
                        label: alb,
                        track_id: None,
                        filter_artist_album: None,
                        track_ids: Arc::new(sorted_ids),
                        children: leaves,
                    }
                })
                .collect()
        }
        LibraryViewMode::Artist => {
            let mut map: BTreeMap<String, Vec<TrackId>> = BTreeMap::new();
            for t in lib_tracks {
                for art in resolve_library_artists(t) {
                    map.entry(art).or_default().push(t.id);
                }
            }
            map.into_iter()
                .map(|(art, ids)| {
                    let key = format!("art:{art}");
                    let (sorted_ids, leaves) =
                        make_track_leaf_nodes(&key, &ids, &track_map, mode);
                    LibraryTreeNode {
                        key,
                        track_id: None,
                        filter_artist_album: Some((art.clone(), None)),
                        label: art,
                        track_ids: Arc::new(sorted_ids),
                        children: leaves,
                    }
                })
                .collect()
        }
        LibraryViewMode::Genre | LibraryViewMode::Year => {
            type GroupedAlbumMap = BTreeMap<String, BTreeMap<String, (String, String, Vec<TrackId>)>>;
            let mut tree: GroupedAlbumMap = BTreeMap::new();
            for t in lib_tracks {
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
                art_buf.clear();
                rb_titlefmt::resolve_field_into("album artist", t, &mut art_buf);
                alb_buf.clear();
                rb_titlefmt::resolve_field_into("album", t, &mut alb_buf);
                let art = art_buf.clone();
                let alb = if alb_buf.is_empty() {
                    "[Single Tracks]".to_string()
                } else {
                    alb_buf.clone()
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
                            let sub_key = format!("{}:{grp}\0{sub_lbl}", mode.label());
                            let (sorted_ids, leaves) =
                                make_track_leaf_nodes(&sub_key, &ids, &track_map, mode);
                            all_ids.extend_from_slice(&sorted_ids);
                            LibraryTreeNode {
                                key: sub_key,
                                label: sub_lbl,
                                track_id: None,
                                filter_artist_album: (!art.is_empty()).then_some((art, Some(alb))),
                                track_ids: Arc::new(sorted_ids),
                                children: leaves,
                            }
                        })
                        .collect();
                    LibraryTreeNode {
                        key: format!("{}:{grp}", mode.label()),
                        label: grp,
                        track_id: None,
                        filter_artist_album: None,
                        track_ids: Arc::new(all_ids),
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
            for t in lib_tracks {
                let segs = relative_folder_segments(t, roots);
                let mut cur = &mut root;
                for seg in segs {
                    cur = cur.children.entry(seg).or_default();
                }
                cur.track_ids.push(t.id);
            }
            root.into_tree("dir", &track_map)
        }
    }
}

#[derive(Clone)]
pub(crate) enum NodePath {
    Inline { len: u8, buf: [usize; 8] },
    Heap(Vec<usize>),
}

impl NodePath {
    fn from_slice(indices: &[usize]) -> Self {
        if indices.len() <= 8 {
            let mut buf = [0_usize; 8];
            buf[..indices.len()].copy_from_slice(indices);
            Self::Inline {
                len: indices.len() as u8,
                buf,
            }
        } else {
            Self::Heap(indices.to_vec())
        }
    }

    pub(crate) fn as_slice(&self) -> &[usize] {
        match self {
            Self::Inline { len, buf } => &buf[..*len as usize],
            Self::Heap(v) => v.as_slice(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct FlatLibraryRow {
    pub(crate) depth: usize,
    pub(crate) indices: NodePath,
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

impl LibraryTreeCache {
    pub(crate) fn resolve_nodes(
        &mut self,
        tree: &Arc<Vec<LibraryTreeNode>>,
        q_trim: &str,
        tracks: &[impl Borrow<Track>],
        track_index: &HashMap<TrackId, usize>,
    ) -> Arc<Vec<LibraryTreeNode>> {
        if q_trim.is_empty() {
            return Arc::clone(tree);
        }
        let tree_ptr = Arc::as_ptr(tree) as usize;
        let tree_len = tree.len();
        if self.tree_ptr != tree_ptr || self.tree_len != tree_len || self.query != q_trim {
            let filtered = filter_library_tree(tree, q_trim, tracks, track_index);
            self.tree_ptr = tree_ptr;
            self.tree_len = tree_len;
            self.query = q_trim.to_string();
            self.nodes = Arc::new(filtered);
            self.flat_dirty = true;
        }
        Arc::clone(&self.nodes)
    }

    pub(crate) fn ensure_flat(
        &mut self,
        nodes_arc: &Arc<Vec<LibraryTreeNode>>,
        all_ids: &Arc<Vec<TrackId>>,
        force_open: bool,
    ) {
        let nodes_ptr = Arc::as_ptr(nodes_arc) as usize;
        let nodes_len = nodes_arc.len();
        if !self.flat_dirty
            && self.flat_tree_ptr == nodes_ptr
            && self.flat_tree_len == nodes_len
            && self.flat_force_open == force_open
        {
            return;
        }
        self.flat_rows.clear();
        let mut prefix = Vec::with_capacity(6);
        flatten_nodes_into(
            nodes_arc,
            0,
            &mut prefix,
            all_ids,
            &self.expanded_keys,
            force_open,
            &mut self.flat_rows,
        );
        self.flat_tree_ptr = nodes_ptr;
        self.flat_tree_len = nodes_len;
        self.flat_force_open = force_open;
        self.flat_dirty = false;
    }

    pub(crate) fn toggle_expanded(&mut self, key: String) {
        if !self.expanded_keys.remove(&key) {
            self.expanded_keys.insert(key);
        }
        self.flat_dirty = true;
    }
}

fn flatten_nodes_into(
    nodes: &[LibraryTreeNode],
    depth: usize,
    prefix: &mut Vec<usize>,
    sibling_ids: &Arc<Vec<TrackId>>,
    expanded: &BTreeSet<String>,
    force_open: bool,
    out: &mut Vec<FlatLibraryRow>,
) {
    for (idx, node) in nodes.iter().enumerate() {
        prefix.push(idx);
        out.push(FlatLibraryRow {
            depth,
            indices: NodePath::from_slice(prefix),
            sibling_ids: Arc::clone(sibling_ids),
        });
        if !node.children.is_empty() && (force_open || expanded.contains(&node.key)) {
            let child_siblings: Vec<TrackId> =
                node.children.iter().filter_map(|c| c.track_id).collect();
            let sibs = if child_siblings.is_empty() {
                Arc::clone(&node.track_ids)
            } else {
                Arc::new(child_siblings)
            };
            flatten_nodes_into(
                &node.children,
                depth + 1,
                prefix,
                &sibs,
                expanded,
                force_open,
                out,
            );
        }
        prefix.pop();
    }
}

pub(crate) fn resolve_tree_node<'a>(
    mut slice: &'a [LibraryTreeNode],
    indices: &[usize],
) -> Option<&'a LibraryTreeNode> {
    let (&last, parents) = indices.split_last()?;
    for &idx in parents {
        slice = &slice.get(idx)?.children;
    }
    slice.get(last)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::album_cards::{build_album_cards, tracks_matching_album};
    use rb_core::{AudioProperties, ReplayGainInfo};

    pub(crate) fn make_test_track(id: i64, artist: &str, album: &str) -> Track {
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
            in_library: true,
        }
    }

    #[test]
    fn build_album_tree_and_matching_handles_single_tracks() {
        let tracks = vec![
            make_test_track(1, "Autechre", "Amber"),
            make_test_track(2, "Autechre", ""),
            make_test_track(3, "Boards of Canada", "Geogaddi"),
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
    fn library_tree_supports_folder_genre_year_and_artist_album() {
        let mut t1 = make_test_track(1, "Deepbass", "INTRA03");
        t1.path = PathBuf::from(r"C:\Music\Techno\Deepbass\01.flac");
        t1.tags.set_single("GENRE", "Techno");
        t1.tags.set_single("DATE", "2026-05-01");

        let mut t2 = make_test_track(2, "Burial", "Untrue");
        t2.path = PathBuf::from(r"C:\Music\Dubstep\Burial\01.flac");
        t2.tags.set_single("GENRE", "Dubstep");
        t2.tags.set_single("DATE", "2007");

        let tracks = vec![t1, t2];
        let roots = vec![PathBuf::from(r"C:\Music")];

        let dir_tree = build_library_tree(&tracks, LibraryViewMode::FolderStructure, &roots);
        assert_eq!(dir_tree.len(), 1);
        assert_eq!(dir_tree[0].label, "Music");
        assert_eq!(dir_tree[0].track_ids.as_slice(), &[TrackId(2), TrackId(1)]);
        assert_eq!(dir_tree[0].children.len(), 2);
        assert_eq!(dir_tree[0].children[0].label, "Dubstep");
        assert_eq!(dir_tree[0].children[1].label, "Techno");
        // Expanding the leaf album folder reveals the actual audio file leaf.
        let deepbass_folder = &dir_tree[0].children[1].children[0];
        assert_eq!(deepbass_folder.label, "Deepbass");
        assert_eq!(deepbass_folder.children.len(), 1);
        assert_eq!(deepbass_folder.children[0].track_id, Some(TrackId(1)));
        assert_eq!(deepbass_folder.children[0].label, "01.flac");

        let filtered = filter_library_tree(
            &dir_tree,
            "Untrue",
            &tracks,
            &HashMap::from([(TrackId(1), 0), (TrackId(2), 1)]),
        );
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].track_ids.as_slice(), &[TrackId(2)]);

        let genre_tree = build_library_tree(&tracks, LibraryViewMode::Genre, &roots);
        assert_eq!(genre_tree[0].label, "Dubstep");
        assert_eq!(genre_tree[1].label, "Techno");
        assert_eq!(genre_tree[0].children[0].children[0].track_id, Some(TrackId(2)));

        let year_tree = build_library_tree(&tracks, LibraryViewMode::Year, &roots);
        assert_eq!(year_tree[0].label, "2026");
        assert_eq!(year_tree[1].label, "2007");
    }

    #[test]
    fn multi_artist_and_genre_expand_in_library_tree_and_matching() {
        let mut t = make_test_track(10, "", "Split EP");
        t.tags.set_multi("ARTIST", "Artist1; Artist2");
        t.tags.set_multi("GENRE", "Techno; Ambient");

        let artists = resolve_library_artists(&t);
        assert_eq!(artists, vec!["Artist1", "Artist2"]);
        assert_eq!(rb_titlefmt::resolve_field("artist", &t).text, "Artist1, Artist2");

        let tree = build_library_tree(&[t.clone()], LibraryViewMode::ArtistAlbum, &[]);
        assert_eq!(tree.len(), 2);
        assert_eq!(tree[0].label, "Artist1");
        assert_eq!(tree[1].label, "Artist2");
        let mut buf = String::with_capacity(64);
        assert!(crate::album_cards::track_matches_album_filter_with_buf(
            &t,
            "Artist2",
            Some("Split EP"),
            &mut buf,
        ));
        assert!(crate::album_cards::track_matches_album_filter_with_buf(
            &t,
            "Artist1, Artist2",
            Some("Split EP"),
            &mut buf,
        ));

        let genre_tree = build_library_tree(&[t], LibraryViewMode::Genre, &[]);
        assert_eq!(genre_tree.len(), 2);
        assert_eq!(genre_tree[0].label, "Ambient");
        assert_eq!(genre_tree[1].label, "Techno");
    }

    #[test]
    fn non_library_tracks_are_excluded_from_all_library_builders() {
        let lib = make_test_track(1, "Autechre", "Amber");
        let mut ext = make_test_track(2, "External", "AdHoc");
        ext.in_library = false;

        let tracks = vec![lib, ext];
        let tree = build_library_tree(&tracks, LibraryViewMode::ArtistAlbum, &[]);
        assert_eq!(tree.len(), 1);
        assert_eq!(tree[0].label, "Autechre");

        let cards = build_album_cards(&tracks);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].album, "Amber");

        assert!(tracks_matching_album(&tracks, "External", Some("AdHoc")).is_empty());
    }

    #[test]
    fn tree_cache_flattens_expands_and_filters_without_ui() {
        let tracks = vec![
            make_test_track(1, "Autechre", "Amber"),
            make_test_track(2, "Autechre", "Tri Repetae"),
            make_test_track(3, "Burial", "Untrue"),
        ];
        let track_index = HashMap::from([(TrackId(1), 0), (TrackId(2), 1), (TrackId(3), 2)]);
        let tree = Arc::new(build_library_tree(&tracks, LibraryViewMode::ArtistAlbum, &[]));
        let all_ids = Arc::new(vec![TrackId(1), TrackId(2), TrackId(3)]);
        let mut cache = LibraryTreeCache::default();

        // Collapsed by default: only 2 top-level artists
        let nodes = cache.resolve_nodes(&tree, "", &tracks, &track_index);
        cache.ensure_flat(&nodes, &all_ids, false);
        assert_eq!(cache.flat_rows.len(), 2);

        // Expand first artist -> reveals its 2 album nodes
        let autechre_key = resolve_tree_node(&nodes, cache.flat_rows[0].indices.as_slice())
            .unwrap()
            .key
            .clone();
        cache.toggle_expanded(autechre_key);
        cache.ensure_flat(&nodes, &all_ids, false);
        assert_eq!(cache.flat_rows.len(), 4);

        // Filter auto-expands matching branch (Burial -> Untrue -> track 3)
        let filtered = cache.resolve_nodes(&tree, "Untrue", &tracks, &track_index);
        cache.ensure_flat(&filtered, &all_ids, true);
        assert_eq!(cache.flat_rows.len(), 3);
        let leaf = resolve_tree_node(&filtered, cache.flat_rows[2].indices.as_slice()).unwrap();
        assert_eq!(leaf.track_id, Some(TrackId(3)));
    }
}

