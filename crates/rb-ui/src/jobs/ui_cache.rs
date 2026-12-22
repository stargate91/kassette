use super::BgJobMsg;
use super::runtime::{send_bg, spawn_worker};
use crate::album_cards::build_album_cards;
use crate::cassette_icon::build_cassette_icon_rgba;
use crate::facets_state::compute_facets_for_patterns;
use crate::insights::{InsightRange, compute_listening_insights};
use crate::library_tree::{LibraryViewMode, build_library_tree};
use crossbeam_channel::Sender;
use rb_core::Track;
use std::path::PathBuf;
use std::sync::Arc;

pub(crate) fn spawn_build_accent_icons(accent: [u8; 3], tx: Sender<BgJobMsg>) {
    spawn_worker("rb-accent-icons", tx, BgJobMsg::Error, move |tx| {
        let rgba_64 = build_cassette_icon_rgba(accent, 64);
        let rgba_32 = build_cassette_icon_rgba(accent, 32);
        send_bg(
            tx,
            BgJobMsg::AccentIconsReady {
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
        send_bg(tx, BgJobMsg::AlbumTreeReady { gen_id, nodes });
    });
}

pub(crate) fn spawn_rebuild_album_cards(
    gen_id: u64,
    tracks: Arc<Vec<Arc<Track>>>,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-album-cards", tx, BgJobMsg::Error, move |tx| {
        let cards = Arc::new(build_album_cards(&tracks));
        send_bg(tx, BgJobMsg::AlbumCardsReady { gen_id, cards });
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
        let now_unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let since = range.since_unix(now_unix);
        let (hist, linked_ids) = match rb_library::LibraryDb::open(&db_path) {
            Ok(db) => (
                db.summarize_play_history(since, 35).ok(),
                db.load_linked_track_ids().ok(),
            ),
            Err(_) => (None, None),
        };
        let insights = Arc::new(compute_listening_insights(
            &tracks,
            hist.as_ref(),
            linked_ids.as_ref(),
            range,
        ));
        send_bg(tx, BgJobMsg::InsightsReady { gen_id, insights });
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
            BgJobMsg::FacetsReady {
                gen_id,
                cols,
                matching_ids,
            },
        );
    });
}

