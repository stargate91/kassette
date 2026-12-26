use crate::acoustid::{self, AcoustIdConfig, AcoustIdMatch, FpcalcError};
use crate::discogs::{DiscogsReleaseDetail, apply_discogs_release_to_track};
use crate::musicbrainz::{MbReleaseCandidate, apply_release_to_track};
use crate::scrobble::now_unix_secs;
use rb_core::{Track, TrackId};
use rb_library::cover_art::embed_album_art;
use rb_library::metadata::write_track_tags;
use rb_library::{LibraryDb, LibraryError, TrackEntityLink};
use std::collections::HashSet;
use std::path::Path;
use tracing::error;

/// Abstraction over read/write persistence used by MusicBrainz and AcoustID workflows,
/// allowing callers to route writes through a single FIFO DB writer while reading on snapshots.
pub trait IdentificationStore {
    fn upsert_single_track(&mut self, track: &Track) -> Result<TrackId, LibraryError>;
    fn upsert_track_entity_links_batch(
        &mut self,
        links: &[TrackEntityLink],
    ) -> Result<(), LibraryError>;
    fn load_linked_track_ids(&self) -> Result<HashSet<TrackId>, LibraryError>;
    fn load_track_fingerprint(&self, track_id: TrackId) -> Result<Option<String>, LibraryError>;
    fn save_track_fingerprint(
        &self,
        track_id: TrackId,
        fingerprint: Option<&str>,
    ) -> Result<(), LibraryError>;
    fn upsert_track_entity_link(&self, link: &TrackEntityLink) -> Result<(), LibraryError>;
}

impl IdentificationStore for LibraryDb {
    fn upsert_single_track(&mut self, track: &Track) -> Result<TrackId, LibraryError> {
        LibraryDb::upsert_single_track(self, track)
    }

    fn upsert_track_entity_links_batch(
        &mut self,
        links: &[TrackEntityLink],
    ) -> Result<(), LibraryError> {
        LibraryDb::upsert_track_entity_links_batch(self, links)
    }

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

#[derive(Debug, Clone, Default)]
pub struct MbApplyOutcome {
    pub updated_tracks: Vec<Track>,
    pub linked_count: usize,
    pub errors: Vec<String>,
}

/// Applies a MusicBrainz release to local tracks (optionally tagging files and embedding cover art)
/// and records canonical entity links in `db`.
pub fn apply_musicbrainz_release(
    db_opt: Option<&mut LibraryDb>,
    tracks: &mut [Track],
    release: &MbReleaseCandidate,
    cover_bytes: Option<&[u8]>,
    link_only: bool,
) -> MbApplyOutcome {
    apply_musicbrainz_release_with_store(db_opt, tracks, release, cover_bytes, link_only)
}

pub fn apply_musicbrainz_release_with_store<S: IdentificationStore>(
    mut db_opt: Option<&mut S>,
    tracks: &mut [Track],
    release: &MbReleaseCandidate,
    cover_bytes: Option<&[u8]>,
    link_only: bool,
) -> MbApplyOutcome {
    let mut updated_tracks = Vec::new();
    let mut links_to_save: Vec<rb_library::TrackEntityLink> = Vec::new();
    let mut errors = Vec::new();
    let now_unix = now_unix_secs();
    let release_id = (!release.mbid.trim().is_empty()).then(|| release.mbid.trim().to_string());
    let release_artist_ids =
        (!release.artist_mbids.is_empty()).then(|| release.artist_mbids.join(";"));

    for (idx, t) in tracks.iter_mut().enumerate() {
        if t.subsong_index.is_some() || t.is_stream() {
            continue;
        }
        let mb_trk = release.tracks.get(idx);
        let rec_id = mb_trk.and_then(|mt| mt.recording_mbid.clone());
        let art_ids = mb_trk
            .filter(|mt| !mt.artist_mbids.is_empty())
            .map(|mt| mt.artist_mbids.join(";"))
            .or_else(|| release_artist_ids.clone());

        if !link_only {
            apply_release_to_track(t, release, idx);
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

        if t.id.0 > 0 && (rec_id.is_some() || release_id.is_some() || art_ids.is_some()) {
            links_to_save.push(rb_library::TrackEntityLink {
                track_id: t.id,
                canonical_recording_id: rec_id,
                canonical_artist_ids: art_ids,
                canonical_release_id: release_id.clone(),
                matched_by: if link_only {
                    rb_library::ENTITY_MATCH_MANUAL.into()
                } else {
                    rb_library::ENTITY_MATCH_TAG_MBID.into()
                },
                verified_at_unix: now_unix,
            });
        }
    }

    let linked_count = if let Some(db) = db_opt
        && !links_to_save.is_empty()
    {
        match db.upsert_track_entity_links_batch(&links_to_save) {
            Ok(()) => links_to_save.len(),
            Err(e) => {
                errors.push(format!("Entity link DB error: {e}"));
                0
            }
        }
    } else {
        0
    };

    MbApplyOutcome {
        updated_tracks,
        linked_count,
        errors,
    }
}

pub fn apply_musicbrainz_release_at_db_path(
    db_path: &Path,
    tracks: &mut [Track],
    release: &MbReleaseCandidate,
    cover_bytes: Option<&[u8]>,
    link_only: bool,
) -> MbApplyOutcome {
    let mut open_err = None;
    let mut db_opt = match LibraryDb::open(db_path) {
        Ok(db) => Some(db),
        Err(e) => {
            error!("MusicBrainz apply failed to open library DB: {e}");
            open_err = Some(format!("DB open error: {e}"));
            None
        }
    };
    let mut outcome =
        apply_musicbrainz_release(db_opt.as_mut(), tracks, release, cover_bytes, link_only);
    if let Some(err) = open_err {
        outcome.errors.insert(0, err);
    }
    outcome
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

pub fn apply_discogs_release_with_store<S: IdentificationStore>(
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

pub fn identify_tracks_acoustid_with_store<S: IdentificationStore>(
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
                let link = rb_library::TrackEntityLink {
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
    use crate::musicbrainz::MbTrackInfo;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap, TrackId};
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
    fn apply_musicbrainz_link_only_links_db_and_skips_streams() {
        let mut db = LibraryDb::open_in_memory().unwrap();
        let local = insert_track(&mut db, "/music/01.flac");
        let stream = Track::new_stream(PathBuf::from("https://radio.example.com"), Some("Live"));
        let mut tracks = vec![local.clone(), stream];

        let release = MbReleaseCandidate {
            mbid: "rel-1".into(),
            title: "Amber".into(),
            artist: "Autechre".into(),
            artist_mbids: vec!["art-1".into()],
            date: "1994".into(),
            country: "GB".into(),
            label: "Warp".into(),
            track_count: 1,
            tracks: vec![MbTrackInfo {
                number: "1".into(),
                disc: 1,
                title: "Foil".into(),
                length_ms: Some(210_000),
                recording_mbid: Some("rec-1".into()),
                isrc: None,
                artist_mbids: vec!["art-1".into()],
            }],
        };

        let out = apply_musicbrainz_release(Some(&mut db), &mut tracks, &release, None, true);
        assert!(out.errors.is_empty());
        assert!(out.updated_tracks.is_empty());
        assert_eq!(out.linked_count, 1);
        assert!(db.load_linked_track_ids().unwrap().contains(&local.id));
    }

    #[test]
    fn identify_acoustid_uses_cached_fingerprint_and_skips_already_linked() {
        let mut db = LibraryDb::open_in_memory().unwrap();
        let t_cached = insert_track(&mut db, "/music/cached.flac");
        let t_new = insert_track(&mut db, "/music/new.flac");
        let t_linked = insert_track(&mut db, "/music/linked.flac");

        db.save_track_fingerprint(t_cached.id, Some("FP_CACHED"))
            .unwrap();
        db.upsert_track_entity_link(&rb_library::TrackEntityLink {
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

