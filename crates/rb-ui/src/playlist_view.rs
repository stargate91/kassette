use crate::playback_order::PlaylistSnapshot;
use rb_core::{Track, TrackId};
use std::collections::BTreeSet;

pub(crate) const GROUP_HEADER_HEIGHT: f32 = 54.0;
const MAX_UNDO_HISTORY: usize = 50;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlaylistSortField {
    Randomize,
    Reverse,
    Album,
    Artist,
    FilePath,
    Title,
    TrackNumber,
}

impl PlaylistSortField {
    pub(crate) const MENU_ITEMS: [(Self, &'static str); 7] = [
        (Self::Randomize, "playlist.sort_randomize"),
        (Self::Reverse, "playlist.sort_reverse"),
        (Self::Album, "playlist.sort_by_album"),
        (Self::Artist, "playlist.sort_by_artist"),
        (Self::FilePath, "playlist.sort_by_file_path"),
        (Self::Title, "playlist.sort_by_title"),
        (Self::TrackNumber, "playlist.sort_by_track_number"),
    ];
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

pub(crate) fn build_display_rows<'a>(
    visible_track_ids: &[TrackId],
    collapsed_groups: &BTreeSet<String>,
    lookup: impl Fn(TrackId) -> Option<&'a Track>,
) -> Vec<PlaylistDisplayRow> {
    let mut rows = Vec::new();
    let mut idx = 0;
    let len = visible_track_ids.len();
    let mut n_art_buf = String::with_capacity(64);
    let mut n_alb_buf = String::with_capacity(64);
    while idx < len {
        let Some(first) = lookup(visible_track_ids[idx]) else {
            idx += 1;
            continue;
        };
        let artist = rb_titlefmt::resolve_field("album artist", first).text;
        n_alb_buf.clear();
        rb_titlefmt::resolve_field_into("album", first, &mut n_alb_buf);
        let album = if n_alb_buf.is_empty() {
            "[Single Tracks]".to_string()
        } else {
            n_alb_buf.clone()
        };
        let date = first.tags.get_first("DATE").unwrap_or("").to_string();
        let codec = first.audio.codec.clone();
        let sample_track_id = first.id;
        let mut end = idx + 1;
        let mut total_ms = first.effective_duration_ms();
        while end < len {
            let Some(nxt) = lookup(visible_track_ids[end]) else {
                break;
            };
            n_art_buf.clear();
            rb_titlefmt::resolve_field_into("album artist", nxt, &mut n_art_buf);
            n_alb_buf.clear();
            rb_titlefmt::resolve_field_into("album", nxt, &mut n_alb_buf);
            let n_alb = if n_alb_buf.is_empty() {
                "[Single Tracks]"
            } else {
                n_alb_buf.as_str()
            };
            if !n_art_buf.eq_ignore_ascii_case(&artist) || !n_alb.eq_ignore_ascii_case(&album) {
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
        let collapsed = collapsed_groups.contains(&group_key);
        rows.push(PlaylistDisplayRow::GroupHeader {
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
                rows.push(PlaylistDisplayRow::TrackRow(r));
            }
        }
        idx = end;
    }
    rows
}

pub(crate) fn reorder_tab_with_active<T>(
    items: &mut Vec<T>,
    active_idx: &mut usize,
    from: usize,
    to: usize,
) -> bool {
    if from == to || from >= items.len() || to >= items.len() {
        return false;
    }
    let moved = items.remove(from);
    items.insert(to, moved);
    if *active_idx == from {
        *active_idx = to;
    } else if from < *active_idx && *active_idx <= to {
        *active_idx -= 1;
    } else if to <= *active_idx && *active_idx < from {
        *active_idx += 1;
    }
    true
}

pub(crate) fn push_undo_snapshot_to(
    undo_stack: &mut Vec<PlaylistSnapshot>,
    redo_stack: &mut Vec<PlaylistSnapshot>,
    playlist_idx: usize,
    tracks: Vec<TrackId>,
) {
    undo_stack.push(PlaylistSnapshot {
        playlist_idx,
        tracks,
    });
    if undo_stack.len() > MAX_UNDO_HISTORY {
        undo_stack.remove(0);
    }
    redo_stack.clear();
}

pub(crate) fn apply_range_selection(
    selected_rows: &mut crate::cell_cache::TrackedSelection,
    primary_row: &mut Option<usize>,
    selection_anchor: &mut Option<usize>,
    target: usize,
    clear_existing: bool,
) {
    let anchor = selection_anchor.or(*primary_row).unwrap_or(target);
    *selection_anchor = Some(anchor);
    let (lo, hi) = if anchor <= target {
        (anchor, target)
    } else {
        (target, anchor)
    };
    if clear_existing {
        selected_rows.replace((lo..=hi).collect());
    } else {
        for r in lo..=hi {
            selected_rows.insert(r);
        }
    }
    *primary_row = Some(target);
}

#[cfg(test)]
mod tests {
    use super::*;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap};
    use std::path::PathBuf;

    fn make_track(id: i64, artist: &str, album: &str) -> Track {
        let mut tags = TagMap::new();
        tags.set_single("ARTIST", artist);
        tags.set_single("ALBUM", album);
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
    fn build_display_rows_groups_albums_and_honors_collapsed() {
        let t1 = make_track(1, "Autechre", "Amber");
        let t2 = make_track(2, "Autechre", "Amber");
        let t3 = make_track(3, "Burial", "Untrue");
        let map: std::collections::HashMap<TrackId, Track> =
            [(t1.id, t1), (t2.id, t2), (t3.id, t3)].into_iter().collect();

        let mut collapsed = BTreeSet::new();
        collapsed.insert("autechre\0amber".to_string());

        let rows = build_display_rows(
            &[TrackId(1), TrackId(2), TrackId(3)],
            &collapsed,
            |id| map.get(&id),
        );
        assert_eq!(rows.len(), 3);
        assert!(matches!(
            &rows[0],
            PlaylistDisplayRow::GroupHeader { collapsed: true, track_rows, .. } if *track_rows == (0..2)
        ));
        assert!(matches!(
            &rows[1],
            PlaylistDisplayRow::GroupHeader { collapsed: false, track_rows, .. } if *track_rows == (2..3)
        ));
        assert!(matches!(&rows[2], PlaylistDisplayRow::TrackRow(2)));
    }

    #[test]
    fn reorder_tab_with_active_tracks_active_index_across_moves() {
        let mut items = vec!["A", "B", "C", "D"];
        let mut active = 1;
        assert!(reorder_tab_with_active(&mut items, &mut active, 0, 2));
        assert_eq!(items, vec!["B", "C", "A", "D"]);
        assert_eq!(active, 0);

        assert!(reorder_tab_with_active(&mut items, &mut active, 0, 3));
        assert_eq!(items, vec!["C", "A", "D", "B"]);
        assert_eq!(active, 3);
    }

    #[test]
    fn push_undo_snapshot_bounds_history_and_clears_redo() {
        let mut undo = Vec::new();
        let mut redo = vec![PlaylistSnapshot {
            playlist_idx: 0,
            tracks: vec![TrackId(99)],
        }];
        for i in 0..55_i64 {
            push_undo_snapshot_to(&mut undo, &mut redo, 0, vec![TrackId(i)]);
        }
        assert_eq!(undo.len(), MAX_UNDO_HISTORY);
        assert_eq!(undo[0].tracks, vec![TrackId(5)]);
        assert!(redo.is_empty());
    }

    #[test]
    fn shift_arrow_range_selection_extends_and_deselects_around_anchor() {
        let mut selected = crate::cell_cache::TrackedSelection::default();
        let mut primary = Some(5);
        let mut anchor = Some(5);
        selected.insert(5);

        // Shift+Down twice: 5 -> 6 -> 7
        apply_range_selection(&mut selected, &mut primary, &mut anchor, 6, true);
        assert_eq!(selected.iter().copied().collect::<Vec<_>>(), vec![5, 6]);
        apply_range_selection(&mut selected, &mut primary, &mut anchor, 7, true);
        assert_eq!(selected.iter().copied().collect::<Vec<_>>(), vec![5, 6, 7]);
        assert_eq!(primary, Some(7));
        assert_eq!(anchor, Some(5));

        // Shift+Up back toward anchor: 7 -> 6 deselects row 7
        apply_range_selection(&mut selected, &mut primary, &mut anchor, 6, true);
        assert_eq!(selected.iter().copied().collect::<Vec<_>>(), vec![5, 6]);

        // Shift+Up back onto anchor, then past anchor: 6 -> 5 -> 4
        apply_range_selection(&mut selected, &mut primary, &mut anchor, 5, true);
        assert_eq!(selected.iter().copied().collect::<Vec<_>>(), vec![5]);
        apply_range_selection(&mut selected, &mut primary, &mut anchor, 4, true);
        assert_eq!(selected.iter().copied().collect::<Vec<_>>(), vec![4, 5]);
        assert_eq!(primary, Some(4));
        assert_eq!(anchor, Some(5));
    }
}

