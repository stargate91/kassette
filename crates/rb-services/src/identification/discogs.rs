use crate::discogs::{DiscogsReleaseDetail, apply_discogs_release_to_track};
use rb_core::{Track, TrackId};
use rb_library::cover_art::embed_album_art;
use rb_library::metadata::write_track_tags;
use rb_library::{LibraryDb, LibraryError};

/// Persistence contract for applying Discogs release metadata to tracks.
pub trait DiscogsIdentificationStore {
    fn upsert_single_track(&mut self, track: &Track) -> Result<TrackId, LibraryError>;
}

impl DiscogsIdentificationStore for LibraryDb {
    fn upsert_single_track(&mut self, track: &Track) -> Result<TrackId, LibraryError> {
        LibraryDb::upsert_single_track(self, track)
    }
}

#[derive(Debug, Clone, Default)]
pub struct DiscogsApplyOutcome {
    pub updated_tracks: Vec<Track>,
    pub errors: Vec<String>,
}

/// Applies a fetched Discogs release (tags + optional front cover) to local tracks.
pub fn apply_discogs_release(
    db_opt: Option<&mut LibraryDb>,
    tracks: &mut [Track],
    release: &DiscogsReleaseDetail,
    cover_bytes: Option<&[u8]>,
    normalize_vinyl_pos: bool,
) -> DiscogsApplyOutcome {
    apply_discogs_release_with_store(db_opt, tracks, release, cover_bytes, normalize_vinyl_pos)
}

pub fn apply_discogs_release_with_store<S: DiscogsIdentificationStore>(
    mut db_opt: Option<&mut S>,
    tracks: &mut [Track],
    release: &DiscogsReleaseDetail,
    cover_bytes: Option<&[u8]>,
    normalize_vinyl_pos: bool,
) -> DiscogsApplyOutcome {
    let mut updated_tracks = Vec::new();
    let mut errors = Vec::new();

    for (idx, t) in tracks.iter_mut().enumerate() {
        if t.subsong_index.is_some() || t.is_stream() {
            continue;
        }
        apply_discogs_release_to_track(t, release, idx, normalize_vinyl_pos);
        if let Err(e) = write_track_tags(&t.path, &t.tags) {
            errors.push(format!("{}: {e}", t.path.display()));
            continue;
        }
        if let Some(cov) = cover_bytes
            && let Err(e) = embed_album_art(&t.path, cov)
        {
            errors.push(format!("cover {}: {e}", t.path.display()));
        }
        if let Some(db) = db_opt.as_deref_mut() {
            match db.upsert_single_track(t) {
                Ok(db_id) => t.id = db_id,
                Err(e) => errors.push(format!("DB {}: {e}", t.path.display())),
            }
        }
        updated_tracks.push(t.clone());
    }

    DiscogsApplyOutcome {
        updated_tracks,
        errors,
    }
}

