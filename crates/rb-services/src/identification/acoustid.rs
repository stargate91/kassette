use crate::acoustid::{self, AcoustIdConfig, AcoustIdMatch, FpcalcError};
use crate::scrobble::now_unix_secs;
use rb_core::{Track, TrackId};
use rb_library::{LibraryDb, LibraryError, TrackEntityLink};
use std::collections::HashSet;
use std::path::Path;
use tracing::error;

/// Persistence contract for AcoustID fingerprinting and entity-link resolution.
pub trait AcoustIdStore {
    fn load_linked_track_ids(&self) -> Result<HashSet<TrackId>, LibraryError>;
    fn load_track_fingerprint(&self, track_id: TrackId) -> Result<Option<String>, LibraryError>;
    fn save_track_fingerprint(
        &self,
        track_id: TrackId,
        fingerprint: Option<&str>,
    ) -> Result<(), LibraryError>;
    fn upsert_track_entity_link(&self, link: &TrackEntityLink) -> Result<(), LibraryError>;
}

impl AcoustIdStore for LibraryDb {
    fn load_linked_track_ids(&self) -> Result<HashSet<TrackId>, LibraryError> {
        LibraryDb::load_linked_track_ids(self)
    }

    fn load_track_fingerprint(&self, track_id: TrackId) -> Result<Option<String>, LibraryError> {
        LibraryDb::load_track_fingerprint(self, track_id)
    }

    fn save_track_fingerprint(
        &self,
        track_id: TrackId,
        fingerprint: Option<&str>,
    ) -> Result<(), LibraryError> {
        LibraryDb::save_track_fingerprint(self, track_id, fingerprint)
    }

    fn upsert_track_entity_link(&self, link: &TrackEntityLink) -> Result<(), LibraryError> {
        LibraryDb::upsert_track_entity_link(self, link)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AcoustIdBatchOutcome {
    pub fingerprinted: usize,
    pub linked: usize,
    pub skipped: usize,
    pub errors: Vec<String>,
}

/// Computes/caches Chromaprint fingerprints for unlinked tracks and resolves AcoustID entity links.
pub fn identify_tracks_acoustid(
    db_path: &Path,
    cfg: &AcoustIdConfig,
    tracks: Vec<Track>,
) -> AcoustIdBatchOutcome {
    let db = match LibraryDb::open(db_path) {
        Ok(db) => db,
        Err(e) => {
            return AcoustIdBatchOutcome {
                fingerprinted: 0,
                linked: 0,
                skipped: tracks.len(),
                errors: vec![format!("DB open error: {e}")],
            };
        }
    };
    identify_tracks_acoustid_with(
        &db,
        cfg,
        tracks,
        acoustid::run_fpcalc,
        acoustid::lookup_acoustid,
    )
}

pub fn identify_tracks_acoustid_with(
    db: &LibraryDb,
    cfg: &AcoustIdConfig,
    tracks: Vec<Track>,
    run_fpcalc_fn: impl FnMut(&Path, &Path) -> Result<(u64, String), FpcalcError>,
    lookup_fn: impl FnMut(&str, u64, &str) -> Result<Option<AcoustIdMatch>, String>,
) -> AcoustIdBatchOutcome {
    identify_tracks_acoustid_with_store(db, cfg, tracks, run_fpcalc_fn, lookup_fn)
}

pub fn identify_tracks_acoustid_with_store<S: AcoustIdStore>(
    db: &S,
    cfg: &AcoustIdConfig,
    tracks: Vec<Track>,
    mut run_fpcalc_fn: impl FnMut(&Path, &Path) -> Result<(u64, String), FpcalcError>,
    mut lookup_fn: impl FnMut(&str, u64, &str) -> Result<Option<AcoustIdMatch>, String>,
) -> AcoustIdBatchOutcome {
    let existing_links = match db.load_linked_track_ids() {
        Ok(links) => links,
        Err(e) => {
            error!("AcoustID failed loading linked track IDs from DB: {e}");
            return AcoustIdBatchOutcome {
                fingerprinted: 0,
                linked: 0,
                skipped: tracks.len(),
                errors: vec![format!("DB read linked tracks error: {e}")],
            };
        }
    };
    let fpcalc_bin = cfg.resolve_fpcalc_binary();
    let api_key_opt = cfg.resolve_api_key();

    let mut fingerprinted = 0usize;
    let mut linked = 0usize;
    let mut skipped = 0usize;
    let mut errors = Vec::new();
    let mut missing_key_noted = false;

    for t in tracks {
        if t.id.0 <= 0
            || t.subsong_index.is_some()
            || t.is_stream()
            || existing_links.contains(&t.id)
        {
            skipped += 1;
            continue;
        }

        let fp_res = match db.load_track_fingerprint(t.id) {
            Ok(Some(cached_fp)) => Some(((t.effective_duration_ms() / 1000).max(1), cached_fp)),
            Ok(None) => None,
            Err(e) => {
                tracing::warn!(
                    "Failed loading cached fingerprint for {} (track {}): {e}",
                    t.path.display(),
                    t.id.0
                );
                None
            }
        };
        let (dur_secs, fp) = match fp_res {
            Some(pair) => pair,
            None => match run_fpcalc_fn(&fpcalc_bin, &t.path) {
                Ok((dur, fp)) => {
                    if let Err(e) = db.save_track_fingerprint(t.id, Some(&fp)) {
                        errors.push(format!("DB save fingerprint {}: {e}", t.path.display()));
                    } else {
                        fingerprinted += 1;
                    }
                    (dur, fp)
                }
                Err(FpcalcError::MissingBinary(msg)) => {
                    errors.push(msg);
                    break;
                }
                Err(FpcalcError::Failed(msg)) => {
                    errors.push(format!("{}: {msg}", t.path.display()));
                    continue;
                }
            },
        };

        let Some(ref api_key) = api_key_opt else {
            if !missing_key_noted {
                missing_key_noted = true;
                errors.push(
                    "AcoustID client key not configured in Preferences -> Media Library; cached fingerprints locally only.".into(),
                );
            }
            continue;
        };

        match lookup_fn(api_key, dur_secs, &fp) {
            Ok(Some(m)) => {
                let link = TrackEntityLink {
                    track_id: t.id,
                    canonical_recording_id: Some(m.recording_id),
                    canonical_artist_ids: (!m.artist_ids.is_empty())
                        .then(|| m.artist_ids.join(";")),
                    canonical_release_id: m.release_id,
                    matched_by: rb_library::ENTITY_MATCH_FINGERPRINT.into(),
                    verified_at_unix: now_unix_secs(),
                };
                if let Err(e) = db.upsert_track_entity_link(&link) {
                    errors.push(format!("Entity link {}: {e}", t.path.display()));
                } else {
                    linked += 1;
                }
            }
            Ok(None) => skipped += 1,
            Err(e) => errors.push(format!("{} ({e})", t.path.display())),
        }
    }

    AcoustIdBatchOutcome {
        fingerprinted,
        linked,
        skipped,
        errors,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap};
    use std::path::PathBuf;

    fn insert_track(db: &mut LibraryDb, path: &str) -> Track {
        let mut t = Track {
            id: TrackId(0),
            path: PathBuf::from(path),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 100,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties {
                duration_ms: 210_000,
                ..Default::default()
            },
            replay_gain: ReplayGainInfo::default(),
            tags: TagMap::new(),
            rating: None,
            play_count: 0,
            in_library: true,
        };
        t.id = db.upsert_single_track(&t).unwrap();
        t
    }

    #[test]
    fn identify_acoustid_uses_cached_fingerprint_and_skips_already_linked() {
        let mut db = LibraryDb::open_in_memory().unwrap();
        let t_cached = insert_track(&mut db, "/music/cached.flac");
        let t_new = insert_track(&mut db, "/music/new.flac");
        let t_linked = insert_track(&mut db, "/music/linked.flac");

        db.save_track_fingerprint(t_cached.id, Some("FP_CACHED"))
            .unwrap();
        db.upsert_track_entity_link(&TrackEntityLink {
            track_id: t_linked.id,
            canonical_recording_id: Some("rec-existing".into()),
            canonical_artist_ids: None,
            canonical_release_id: None,
            matched_by: rb_library::ENTITY_MATCH_MANUAL.into(),
            verified_at_unix: 100,
        })
        .unwrap();

        let cfg = AcoustIdConfig {
            api_key: "test-key".into(),
            fpcalc_path: String::new(),
        };
        let mut fpcalc_calls = 0usize;
        let out = identify_tracks_acoustid_with(
            &db,
            &cfg,
            vec![t_cached.clone(), t_new.clone(), t_linked],
            |_, p| {
                fpcalc_calls += 1;
                assert_eq!(p, Path::new("/music/new.flac"));
                Ok((210, "FP_NEW".into()))
            },
            |_, _, fp| {
                Ok(Some(AcoustIdMatch {
                    recording_id: format!("rec-{fp}"),
                    release_id: Some("rel-x".into()),
                    artist_ids: vec!["art-x".into()],
                    score: 0.95,
                }))
            },
        );

        assert_eq!(fpcalc_calls, 1);
        assert_eq!(out.fingerprinted, 1);
        assert_eq!(out.linked, 2);
        assert_eq!(out.skipped, 1);
        assert!(out.errors.is_empty());
        assert_eq!(
            db.load_track_fingerprint(t_new.id).unwrap().as_deref(),
            Some("FP_NEW")
        );
    }
}

