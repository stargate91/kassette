use super::LibraryTreeNode;
use super::filter::filter_library_tree;
use rb_core::{Track, TrackId};
use std::borrow::Borrow;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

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

