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
use std::collections::HashSet;
use std::path::PathBuf;
use tracing::error;

struct FifoIdentStore {
    read_db: LibraryDb,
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
    fn load_linked_track_ids(&self) -> Result<HashSet<TrackId>, LibraryError> {
        self.read_db.load_linked_track_ids()
    }

    fn load_track_fingerprint(&self, track_id: TrackId) -> Result<Option<String>, LibraryError> {
        self.read_db.load_track_fingerprint(track_id)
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
    db_path: PathBuf,
    db_writer: DbWriter,
    mut tracks: Vec<Track>,
    release: MbReleaseCandidate,
    cover_bytes: Option<Vec<u8>>,
    link_only: bool,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-mb-apply", tx, BgJobMsg::TrackedJobError, move |tx| {
        let mut open_err = None;
        let mut store_opt = match LibraryDb::open(&db_path) {
            Ok(read_db) => Some(FifoIdentStore {
                read_db,
                writer: db_writer,
            }),
            Err(e) => {
                error!("MusicBrainz apply failed to open library DB: {e}");
                open_err = Some(format!("DB open error: {e}"));
                None
            }
        };
        let mut outcome = apply_musicbrainz_release_with_store(
            store_opt.as_mut(),
            &mut tracks,
            &release,
            cover_bytes.as_deref(),
            link_only,
        );
        if let Some(err) = open_err {
            outcome.errors.insert(0, err);
        }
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
    db_writer: DbWriter,
    cfg: AcoustIdConfig,
    tracks: Vec<Track>,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-acoustid", tx, BgJobMsg::TrackedJobError, move |tx| {
        let read_db = match LibraryDb::open(&db_path) {
            Ok(db) => db,
            Err(e) => {
                send_bg(
                    tx,
                    TaggingJobMsg::AcoustId {
                        fingerprinted: 0,
                        linked: 0,
                        skipped: tracks.len(),
                        errors: vec![format!("DB open error: {e}")],
                    },
                );
                return;
            }
        };
        let store = FifoIdentStore {
            read_db,
            writer: db_writer,
        };
        let outcome = identify_tracks_acoustid_with_store(
            &store,
            &cfg,
            tracks,
            acoustid::run_fpcalc,
            acoustid::lookup_acoustid,
        );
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
    db_path: PathBuf,
    db_writer: DbWriter,
    mut tracks: Vec<Track>,
    release: DiscogsReleaseDetail,
    cover_bytes: Option<Vec<u8>>,
    normalize_vinyl_pos: bool,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-discogs-apply", tx, BgJobMsg::TrackedJobError, move |tx| {
        let mut open_err = None;
        let mut store_opt = match LibraryDb::open(&db_path) {
            Ok(read_db) => Some(FifoIdentStore {
                read_db,
                writer: db_writer,
            }),
            Err(e) => {
                error!("Discogs apply failed to open library DB: {e}");
                open_err = Some(format!("DB open error: {e}"));
                None
            }
        };
        let mut outcome = apply_discogs_release_with_store(
            store_opt.as_mut(),
            &mut tracks,
            &release,
            cover_bytes.as_deref(),
            normalize_vinyl_pos,
        );
        if let Some(err) = open_err {
            outcome.errors.insert(0, err);
        }
        send_bg(
            tx,
            TaggingJobMsg::DiscogsApply {
                updated_tracks: outcome.updated_tracks,
                errors: outcome.errors,
            },
        );
    });
}
