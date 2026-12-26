use super::{ArtworkJobMsg, BgJobMsg, UiCacheJobMsg};
use super::runtime::{send_bg, spawn_worker};
use crate::album_cards::{build_album_cards, build_track_artist_cards};
use crate::cassette_icon::build_cassette_icon_rgba;
use crate::facets_state::compute_facets_for_patterns;
use crate::library_tree::{LibraryViewMode, build_library_tree};
use crossbeam_channel::Sender;
use rb_core::Track;
use rb_services::insights::{InsightRange, compute_listening_insights_from_db};
use std::path::PathBuf;
use std::sync::Arc;

pub(crate) fn spawn_build_accent_icons(accent: [u8; 3], tx: Sender<BgJobMsg>) {
    spawn_worker("rb-accent-icons", tx, BgJobMsg::Error, move |tx| {
        let rgba_64 = build_cassette_icon_rgba(accent, 64);
        let rgba_32 = build_cassette_icon_rgba(accent, 32);
        send_bg(
            tx,
            ArtworkJobMsg::AccentIconsReady {
                accent,
                rgba_64,
                rgba_32,
            },
        );
    });
}

pub(crate) fn spawn_rebuild_album_tree(
    gen_id: u64,
    tracks: Arc<Vec<Arc<Track>>>,
    mode: LibraryViewMode,
    roots: Vec<PathBuf>,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-album-tree", tx, BgJobMsg::Error, move |tx| {
        let nodes = Arc::new(build_library_tree(&tracks, mode, &roots));
        send_bg(tx, UiCacheJobMsg::AlbumTree { gen_id, nodes });
    });
}

pub(crate) fn spawn_rebuild_album_cards(
    gen_id: u64,
    tracks: Arc<Vec<Arc<Track>>>,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-album-cards", tx, BgJobMsg::Error, move |tx| {
        let cards = Arc::new(build_album_cards(&tracks));
        let track_artists = Arc::new(build_track_artist_cards(&tracks));
        send_bg(
            tx,
            UiCacheJobMsg::AlbumCards {
                gen_id,
                cards,
                track_artists,
            },
        );
    });
}

pub(crate) fn spawn_rebuild_insights(
    gen_id: u64,
    tracks: Arc<Vec<Arc<Track>>>,
    db_path: PathBuf,
    range: InsightRange,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-insights", tx, BgJobMsg::Error, move |tx| {
        match rb_library::LibraryDb::open(&db_path) {
            Ok(db) => {
                let insights = Arc::new(compute_listening_insights_from_db(&tracks, &db, range));
                send_bg(tx, UiCacheJobMsg::Insights { gen_id, insights });
            }
            Err(e) => {
                send_bg(
                    tx,
                    UiCacheJobMsg::InsightsFailed {
                        gen_id,
                        error: format!(
                            "Failed to open library DB for Insights ({}): {e}",
                            db_path.display()
                        ),
                    },
                );
            }
        }
    });
}

pub(crate) fn spawn_rebuild_facets(
    gen_id: u64,
    tracks: Arc<Vec<Arc<Track>>>,
    patterns: Vec<String>,
    selected: Vec<Option<String>>,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-facets", tx, BgJobMsg::Error, move |tx| {
        let (cols, matching_ids) = compute_facets_for_patterns(&tracks, &patterns, &selected);
        send_bg(
            tx,
            UiCacheJobMsg::Facets {
                gen_id,
                cols,
                matching_ids,
            },
        );
    });
}

