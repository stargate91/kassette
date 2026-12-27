use super::{BgJobMsg, DbWriter, TaggingJobMsg};
use super::runtime::{send_bg, spawn_worker};
use crossbeam_channel::Sender;
use rb_core::{Track, TrackId};
use rb_library::{LibraryDb, LibraryError, TrackEntityLink};
use rb_services::acoustid::{self, AcoustIdConfig};
use rb_services::discogs::{self, DiscogsConfig, DiscogsReleaseDetail};
use rb_services::identification::{
    AcoustIdStore, DiscogsIdentificationStore, MbIdentificationStore,
    apply_discogs_release_with_store, apply_musicbrainz_release_with_store,
    identify_tracks_acoustid_with_store,
};
use rb_services::musicbrainz::{self, MbReleaseCandidate};
use std::path::PathBuf;
use tracing::error;

struct FifoIdentStore {
    read_db: Option<LibraryDb>,
    writer: DbWriter,
}

impl DiscogsIdentificationStore for FifoIdentStore {
    fn upsert_single_track(&mut self, track: &Track) -> Result<TrackId, LibraryError> {
        let cloned = track.clone();
        self.writer.exec_sync(move |db| db.upsert_single_track(&cloned))
    }
}

impl MbIdentificationStore for FifoIdentStore {
    fn upsert_single_track(&mut self, track: &Track) -> Result<TrackId, LibraryError> {
        let cloned = track.clone();
        self.writer.exec_sync(move |db| db.upsert_single_track(&cloned))
    }

    fn upsert_track_entity_links_batch(
        &mut self,
        links: &[TrackEntityLink],
    ) -> Result<(), LibraryError> {
        let owned = links.to_vec();
        self.writer
            .exec_sync(move |db| db.upsert_track_entity_links_batch(&owned))
    }
}

impl AcoustIdStore for FifoIdentStore {
    fn load_track_fingerprint(&self, track_id: TrackId) -> Result<Option<String>, LibraryError> {
        match self.read_db {
            Some(ref db) => db.load_track_fingerprint(track_id),
            None => Ok(None),
        }
    }

    fn save_track_fingerprint(
        &self,
        track_id: TrackId,
        fingerprint: Option<&str>,
    ) -> Result<(), LibraryError> {
        let fp = fingerprint.map(str::to_string);
        self.writer
            .exec_sync(move |db| db.save_track_fingerprint(track_id, fp.as_deref()))
    }

    fn upsert_single_track(&mut self, track: &Track) -> Result<TrackId, LibraryError> {
        let cloned = track.clone();
        self.writer.exec_sync(move |db| db.upsert_single_track(&cloned))
    }

    fn upsert_track_entity_link(&self, link: &TrackEntityLink) -> Result<(), LibraryError> {
        let owned = link.clone();
        self.writer
            .exec_sync(move |db| db.upsert_track_entity_link(&owned))
    }
}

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
    _db_path: PathBuf,
    db_writer: DbWriter,
    mut tracks: Vec<Track>,
    release: MbReleaseCandidate,
    cover_bytes: Option<Vec<u8>>,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-mb-apply", tx, BgJobMsg::TrackedJobError, move |tx| {
        let mut store = FifoIdentStore {
            read_db: None,
            writer: db_writer,
        };
        let outcome = apply_musicbrainz_release_with_store(
            Some(&mut store),
            &mut tracks,
            &release,
            cover_bytes.as_deref(),
        );
        send_bg(
            tx,
            TaggingJobMsg::MbApply {
                updated_tracks: outcome.updated_tracks,
                linked_count: outcome.linked_count,
                errors: outcome.errors,
            },
        );
    });
}

pub(crate) fn spawn_acoustid_identify(
    db_path: PathBuf,
    db_writer: DbWriter,
    cfg: AcoustIdConfig,
    tracks: Vec<Track>,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-acoustid", tx, BgJobMsg::TrackedJobError, move |tx| {
        let read_db = match LibraryDb::open(&db_path) {
            Ok(db) => Some(db),
            Err(e) => {
                error!("AcoustID failed opening read DB: {e}");
                None
            }
        };
        let mut store = FifoIdentStore {
            read_db,
            writer: db_writer,
        };
        let outcome = identify_tracks_acoustid_with_store(
            &mut store,
            &cfg,
            tracks,
            acoustid::run_fpcalc,
            acoustid::lookup_acoustid,
        );
        send_bg(
            tx,
            TaggingJobMsg::AcoustId {
                updated_tracks: outcome.updated_tracks,
                fingerprinted: outcome.fingerprinted,
                tagged: outcome.tagged,
                skipped: outcome.skipped,
                errors: outcome.errors,
            },
        );
    });
}

pub(crate) fn spawn_discogs_search(
    cfg: DiscogsConfig,
    artist: String,
    query: String,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker(
        "rb-discogs-search",
        tx,
        |err| TaggingJobMsg::DiscogsSearch(Err(err)).into(),
        move |tx| {
            let res = discogs::search_releases(&cfg, &artist, &query);
            send_bg(tx, TaggingJobMsg::DiscogsSearch(res));
        },
    );
}

pub(crate) fn spawn_discogs_detail(
    cfg: DiscogsConfig,
    release_id: u64,
    fetch_cover: bool,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker(
        "rb-discogs-detail",
        tx,
        |err| TaggingJobMsg::DiscogsDetail(Err(err)).into(),
        move |tx| {
            let res = discogs::fetch_release_details_and_cover(&cfg, release_id, fetch_cover);
            send_bg(tx, TaggingJobMsg::DiscogsDetail(res));
        },
    );
}

pub(crate) fn spawn_discogs_apply(
    _db_path: PathBuf,
    db_writer: DbWriter,
    mut tracks: Vec<Track>,
    release: DiscogsReleaseDetail,
    cover_bytes: Option<Vec<u8>>,
    normalize_vinyl_pos: bool,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-discogs-apply", tx, BgJobMsg::TrackedJobError, move |tx| {
        let mut store = FifoIdentStore {
            read_db: None,
            writer: db_writer,
        };
        let outcome = apply_discogs_release_with_store(
            Some(&mut store),
            &mut tracks,
            &release,
            cover_bytes.as_deref(),
            normalize_vinyl_pos,
        );
        send_bg(
            tx,
            TaggingJobMsg::DiscogsApply {
                updated_tracks: outcome.updated_tracks,
                errors: outcome.errors,
            },
        );
    });
}
