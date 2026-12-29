use super::LibraryTreeNode;
use super::filter::filter_library_tree_with_candidates;
use rb_core::{Track, TrackId};
use std::borrow::Borrow;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

pub(crate) const AUTO_EXPAND_MAX_ROWS: usize = 80;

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
    pub(crate) filter_expanded_keys: BTreeSet<String>,
    pub(crate) flat_tree_ptr: usize,
    pub(crate) flat_tree_len: usize,
    pub(crate) flat_filtering: bool,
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
            if !self.query.is_empty() {
                self.query.clear();
                self.filter_expanded_keys.clear();
                self.flat_dirty = true;
            }
            return Arc::clone(tree);
        }
        let tree_ptr = Arc::as_ptr(tree) as usize;
        let tree_len = tree.len();
        if self.tree_ptr != tree_ptr || self.tree_len != tree_len || self.query != q_trim {
            let (filtered, candidates) =
                filter_library_tree_with_candidates(tree, q_trim, tracks, track_index);
            self.filter_expanded_keys =
                compute_budgeted_auto_expand(&filtered, &candidates, AUTO_EXPAND_MAX_ROWS);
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
        filtering: bool,
    ) {
        let nodes_ptr = Arc::as_ptr(nodes_arc) as usize;
        let nodes_len = nodes_arc.len();
        if !self.flat_dirty
            && self.flat_tree_ptr == nodes_ptr
            && self.flat_tree_len == nodes_len
            && self.flat_filtering == filtering
        {
            return;
        }
        self.flat_rows.clear();
        let mut prefix = Vec::with_capacity(6);
        let active_expanded = if filtering {
            &self.filter_expanded_keys
        } else {
            &self.expanded_keys
        };
        flatten_nodes_into(
            nodes_arc,
            0,
            &mut prefix,
            all_ids,
            active_expanded,
            &mut self.flat_rows,
        );
        self.flat_tree_ptr = nodes_ptr;
        self.flat_tree_len = nodes_len;
        self.flat_filtering = filtering;
        self.flat_dirty = false;
    }

    pub(crate) fn is_expanded(&self, key: &str, filtering: bool) -> bool {
        if filtering {
            self.filter_expanded_keys.contains(key)
        } else {
            self.expanded_keys.contains(key)
        }
    }

    pub(crate) fn toggle_expanded(&mut self, key: String, filtering: bool) {
        let target = if filtering {
            &mut self.filter_expanded_keys
        } else {
            &mut self.expanded_keys
        };
        if !target.remove(&key) {
            target.insert(key);
        }
        self.flat_dirty = true;
    }

    pub(crate) fn set_expanded(&mut self, key: String, expand: bool, filtering: bool) -> bool {
        let target = if filtering {
            &mut self.filter_expanded_keys
        } else {
            &mut self.expanded_keys
        };
        let changed = if expand {
            target.insert(key)
        } else {
            target.remove(&key)
        };
        if changed {
            self.flat_dirty = true;
        }
        changed
    }
}

/// Expands ancestor-path candidates level by level while the total visible row count
/// stays within `max_rows`, so narrow searches reveal matches without exploding huge result sets.
pub(super) fn compute_budgeted_auto_expand(
    nodes: &[LibraryTreeNode],
    candidates: &BTreeSet<String>,
    max_rows: usize,
) -> BTreeSet<String> {
    let mut expanded = BTreeSet::new();
    let mut visible_rows = nodes.len();
    if visible_rows > max_rows || candidates.is_empty() {
        return expanded;
    }

    let mut level: Vec<&LibraryTreeNode> = nodes
        .iter()
        .filter(|n| !n.children.is_empty() && candidates.contains(&n.key))
        .collect();

    while !level.is_empty() {
        let level_added: usize = level.iter().map(|n| n.children.len()).sum();
        if visible_rows + level_added > max_rows {
            break;
        }
        visible_rows += level_added;
        let mut next_level = Vec::new();
        for node in level {
            expanded.insert(node.key.clone());
            for child in &node.children {
                if !child.children.is_empty() && candidates.contains(&child.key) {
                    next_level.push(child);
                }
            }
        }
        level = next_level;
    }

    expanded
}

fn flatten_nodes_into(
    nodes: &[LibraryTreeNode],
    depth: usize,
    prefix: &mut Vec<usize>,
    sibling_ids: &Arc<Vec<TrackId>>,
    expanded: &BTreeSet<String>,
    out: &mut Vec<FlatLibraryRow>,
) {
    for (idx, node) in nodes.iter().enumerate() {
        prefix.push(idx);
        out.push(FlatLibraryRow {
            depth,
            indices: NodePath::from_slice(prefix),
            sibling_ids: Arc::clone(sibling_ids),
        });
        if !node.children.is_empty() && expanded.contains(&node.key) {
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

