use super::{BgJobMsg, TaggingJobMsg};
use super::runtime::{send_bg, spawn_worker};
use crossbeam_channel::Sender;
use rb_core::Track;
use rb_services::acoustid::AcoustIdConfig;
use rb_services::identification::{apply_musicbrainz_release_at_db_path, identify_tracks_acoustid};
use rb_services::musicbrainz::{self, MbReleaseCandidate};
use std::path::PathBuf;

pub(crate) fn spawn_mb_search(artist: String, album: String, tx: Sender<BgJobMsg>) {
    spawn_worker(
        "rb-mb-search",
        tx,
        |err| TaggingJobMsg::MbSearch(Err(err)).into(),
        move |tx| {
            let res = musicbrainz::search_releases(&artist, &album);
            send_bg(tx, TaggingJobMsg::MbSearch(res));
        },
    );
}

pub(crate) fn spawn_mb_detail(mbid: String, fetch_cover: bool, tx: Sender<BgJobMsg>) {
    spawn_worker(
        "rb-mb-detail",
        tx,
        |err| TaggingJobMsg::MbDetail(Err(err)).into(),
        move |tx| {
            let res = musicbrainz::fetch_release_details_and_cover(&mbid, fetch_cover);
            send_bg(tx, TaggingJobMsg::MbDetail(res));
        },
    );
}

pub(crate) fn spawn_mb_apply(
    db_path: PathBuf,
    mut tracks: Vec<Track>,
    release: MbReleaseCandidate,
    cover_bytes: Option<Vec<u8>>,
    link_only: bool,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-mb-apply", tx, BgJobMsg::TrackedJobError, move |tx| {
        let outcome = apply_musicbrainz_release_at_db_path(
            &db_path,
            &mut tracks,
            &release,
            cover_bytes.as_deref(),
            link_only,
        );
        send_bg(
            tx,
            TaggingJobMsg::MbApply {
                updated_tracks: outcome.updated_tracks,
                linked_count: outcome.linked_count,
                link_only,
                errors: outcome.errors,
            },
        );
    });
}

pub(crate) fn spawn_acoustid_identify(
    db_path: PathBuf,
    cfg: AcoustIdConfig,
    tracks: Vec<Track>,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-acoustid", tx, BgJobMsg::TrackedJobError, move |tx| {
        let outcome = identify_tracks_acoustid(&db_path, &cfg, tracks);
        send_bg(
            tx,
            TaggingJobMsg::AcoustId {
                fingerprinted: outcome.fingerprinted,
                linked: outcome.linked,
                skipped: outcome.skipped,
                errors: outcome.errors,
            },
        );
    });
}
