pub mod acoustid;
pub mod discogs;
pub mod musicbrainz;

pub use acoustid::{
    AcoustIdBatchOutcome, AcoustIdStore, apply_acoustid_match_to_track, identify_tracks_acoustid,
    identify_tracks_acoustid_with, identify_tracks_acoustid_with_store,
};
pub use discogs::{
    DiscogsApplyOutcome, DiscogsIdentificationStore, apply_discogs_release,
    apply_discogs_release_to_track, apply_discogs_release_with_store,
};
pub use musicbrainz::{
    MbApplyOutcome, MbIdentificationStore, apply_musicbrainz_release,
    apply_musicbrainz_release_at_db_path, apply_musicbrainz_release_with_store,
    apply_release_to_track,
};

