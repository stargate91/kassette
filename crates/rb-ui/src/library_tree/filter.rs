use super::LibraryTreeNode;
use super::build::track_filename_label;
use crate::library_catalog::contains_icase;
use rb_core::{Track, TrackId};
use rb_titlefmt::QueryExpr;
use std::borrow::Borrow;
use std::collections::HashMap;
use std::sync::Arc;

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

