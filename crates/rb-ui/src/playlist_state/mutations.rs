use crate::library_catalog::LibraryCatalog;
use crate::playback_order::{fisher_yates, mix_seed};
use crate::playlist_view::PlaylistSortField;
use rb_core::TrackId;
use std::collections::HashSet;

pub(super) fn sort_tracks_by_field(
    tracks: &mut Vec<TrackId>,
    field: PlaylistSortField,
    seed_salt: u64,
    random_seed: &mut u64,
    catalog: &LibraryCatalog,
) {
    match field {
        PlaylistSortField::Randomize => {
            *random_seed = mix_seed(*random_seed ^ seed_salt);
            fisher_yates(tracks, *random_seed);
        }
        PlaylistSortField::Artist | PlaylistSortField::Album | PlaylistSortField::Title => {
            let mut keyed: Vec<(TrackId, String, String, u32)> = tracks
                .iter()
                .map(|&tid| {
                    let (k1, k2, trk) = catalog
                        .get(tid)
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
            keyed.sort_by(|a, b| {
                a.1.cmp(&b.1)
                    .then_with(|| a.2.cmp(&b.2))
                    .then_with(|| a.3.cmp(&b.3))
            });
            *tracks = keyed.into_iter().map(|(id, _, _, _)| id).collect();
        }
    }
}

pub(super) fn deduplicate_track_ids(
    tracks: &[TrackId],
    catalog: &LibraryCatalog,
) -> Option<(Vec<TrackId>, usize)> {
    if tracks.len() < 2 {
        return None;
    }
    let mut seen_paths: HashSet<(std::path::PathBuf, Option<u32>)> =
        HashSet::with_capacity(tracks.len());
    let mut seen_ids: HashSet<TrackId> = HashSet::new();
    let mut deduped = Vec::with_capacity(tracks.len());
    for &tid in tracks {
        let unique = if let Some(t) = catalog.get(tid) {
            seen_paths.insert((t.path.clone(), t.subsong_index))
        } else {
            seen_ids.insert(tid)
        };
        if unique {
            deduped.push(tid);
        }
    }
    let removed = tracks.len().saturating_sub(deduped.len());
    (removed > 0).then_some((deduped, removed))
}

pub(super) fn retain_live_track_ids(
    tracks: &[TrackId],
    catalog: &LibraryCatalog,
) -> Option<(Vec<TrackId>, usize)> {
    if tracks.is_empty() {
        return None;
    }
    let filtered: Vec<TrackId> = tracks
        .iter()
        .copied()
        .filter(|&tid| {
            catalog
                .get(tid)
                .is_some_and(|t| t.is_stream() || t.path.exists())
        })
        .collect();
    let removed = tracks.len().saturating_sub(filtered.len());
    (removed > 0).then_some((filtered, removed))
}

