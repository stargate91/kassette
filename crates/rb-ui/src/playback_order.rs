use rb_core::{PlaybackOrder, Track, TrackId};
use std::borrow::Borrow;
use std::collections::{BTreeMap, BTreeSet, HashMap};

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

pub(crate) fn fisher_yates<T>(items: &mut [T], mut seed: u64) {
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
    track_index: &HashMap<TrackId, usize>,
    all_tracks: &[impl Borrow<Track>],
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
                    && let Some(t) = all_tracks.get(ti).map(Borrow::borrow)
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
                let pos = if shuffle_order.get(shuffle_cursor) == Some(&current) {
                    shuffle_cursor
                } else {
                    shuffle_order
                        .iter()
                        .position(|&r| r == current)
                        .unwrap_or(shuffle_cursor)
                };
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

/// Reorders either a single dragged track or the contiguous/non-contiguous selected block
/// containing `from` to target row `to`, returning the new selected row indices if changed.
pub(crate) fn reorder_manual_selection(
    tracks: &mut Vec<TrackId>,
    selected: &BTreeSet<usize>,
    from: usize,
    to: usize,
) -> Option<BTreeSet<usize>> {
    if from == to || from >= tracks.len() || to >= tracks.len() {
        return None;
    }
    let in_sel: Vec<usize> = selected
        .iter()
        .copied()
        .filter(|&i| i < tracks.len())
        .collect();
    if in_sel.len() <= 1 || !selected.contains(&from) {
        return reorder_manual_track(tracks, from, to).then(|| BTreeSet::from([to]));
    }

    let mut moved = Vec::with_capacity(in_sel.len());
    let mut remaining = Vec::with_capacity(tracks.len().saturating_sub(in_sel.len()));
    for (idx, &tid) in tracks.iter().enumerate() {
        if selected.contains(&idx) {
            moved.push(tid);
        } else {
            remaining.push(tid);
        }
    }
    if remaining.is_empty() {
        return None;
    }

    let moved_before_to = in_sel.iter().filter(|&&i| i < to).count();
    let insert_at = if to < from {
        to.saturating_sub(moved_before_to)
    } else {
        (to.saturating_sub(moved_before_to) + usize::from(!selected.contains(&to)))
            .min(remaining.len())
    };

    let mut new_tracks = Vec::with_capacity(tracks.len());
    new_tracks.extend_from_slice(&remaining[..insert_at]);
    new_tracks.extend_from_slice(&moved);
    new_tracks.extend_from_slice(&remaining[insert_at..]);
    if new_tracks == *tracks {
        return None;
    }
    *tracks = new_tracks;
    Some((insert_at..insert_at + moved.len()).collect())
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

#[cfg(test)]
mod tests {
    use super::*;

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

        let mut multi = vec![TrackId(1), TrackId(2), TrackId(3), TrackId(4), TrackId(5)];
        let sel = BTreeSet::from([1, 2]);
        let new_sel = reorder_manual_selection(&mut multi, &sel, 1, 4).unwrap();
        assert_eq!(multi, vec![TrackId(1), TrackId(4), TrackId(5), TrackId(2), TrackId(3)]);
        assert_eq!(new_sel, BTreeSet::from([3, 4]));
        let new_sel2 = reorder_manual_selection(&mut multi, &new_sel, 4, 0).unwrap();
        assert_eq!(multi, vec![TrackId(2), TrackId(3), TrackId(1), TrackId(4), TrackId(5)]);
        assert_eq!(new_sel2, BTreeSet::from([0, 1]));

        let mut block = BTreeSet::from([1, 2]);
        block = reorder_selected_indices(&mut ids, &block, -1).unwrap();
        assert_eq!(ids, vec![TrackId(30), TrackId(10), TrackId(20)]);
        assert_eq!(block, BTreeSet::from([0, 1]));
    }
}
