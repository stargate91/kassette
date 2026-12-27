use crate::acoustid::{self, AcoustIdConfig, AcoustIdMatch, FpcalcError};
use crate::scrobble::now_unix_secs;
use rb_core::{Track, TrackId};
use rb_library::metadata::write_track_tags;
use rb_library::{LibraryDb, LibraryError, TrackEntityLink};
use std::path::Path;
use tracing::error;

/// Persistence contract for AcoustID fingerprinting and metadata tag updates.
pub trait AcoustIdStore {
    fn load_track_fingerprint(&self, track_id: TrackId) -> Result<Option<String>, LibraryError>;
    fn save_track_fingerprint(
        &self,
        track_id: TrackId,
        fingerprint: Option<&str>,
    ) -> Result<(), LibraryError>;
    fn upsert_single_track(&mut self, track: &Track) -> Result<TrackId, LibraryError>;
    fn upsert_track_entity_link(&self, link: &TrackEntityLink) -> Result<(), LibraryError>;
}

impl AcoustIdStore for LibraryDb {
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

    fn upsert_single_track(&mut self, track: &Track) -> Result<TrackId, LibraryError> {
        LibraryDb::upsert_single_track(self, track)
    }

    fn upsert_track_entity_link(&self, link: &TrackEntityLink) -> Result<(), LibraryError> {
        LibraryDb::upsert_track_entity_link(self, link)
    }
}

#[derive(Debug, Clone, Default)]
pub struct AcoustIdBatchOutcome {
    pub updated_tracks: Vec<Track>,
    pub fingerprinted: usize,
    pub tagged: usize,
    pub skipped: usize,
    pub errors: Vec<String>,
}

/// Writes AcoustID / MusicBrainz identifiers (and fills empty basic tags) onto `track`.
pub fn apply_acoustid_match_to_track(
    track: &mut Track,
    matched: &AcoustIdMatch,
    fingerprint: &str,
) {
    if !matched.acoustid_id.is_empty() {
        track.tags.set_single("ACOUSTID_ID", matched.acoustid_id.clone());
    }
    if !fingerprint.is_empty() {
        track.tags.set_single("ACOUSTID_FINGERPRINT", fingerprint.to_string());
    }
    if !matched.recording_id.is_empty() {
        track
            .tags
            .set_single("MUSICBRAINZ_TRACKID", matched.recording_id.clone());
    }
    if let Some(ref rel_id) = matched.release_id {
        track.tags.set_single("MUSICBRAINZ_ALBUMID", rel_id.clone());
    }
    if !matched.artist_ids.is_empty() {
        track
            .tags
            .set_multi("MUSICBRAINZ_ARTISTID", &matched.artist_ids.join(";"));
    }

    let is_blank = |tags: &rb_core::TagMap, key: &str| {
        tags.get_first(key).is_none_or(|v| v.trim().is_empty())
    };
    if is_blank(&track.tags, "TITLE")
        && let Some(ref title) = matched.title
    {
        track.tags.set_single("TITLE", title.clone());
    }
    if is_blank(&track.tags, "ARTIST")
        && let Some(ref artist) = matched.artist
    {
        track.tags.set_single("ARTIST", artist.clone());
    }
    if is_blank(&track.tags, "ALBUM")
        && let Some(ref album) = matched.album
    {
        track.tags.set_single("ALBUM", album.clone());
    }
}

/// Computes/caches Chromaprint fingerprints, resolves AcoustID matches, and saves tags into file metadata.
pub fn identify_tracks_acoustid(
    db_path: &Path,
    cfg: &AcoustIdConfig,
    tracks: Vec<Track>,
) -> AcoustIdBatchOutcome {
    let mut db = match LibraryDb::open(db_path) {
        Ok(db) => db,
        Err(e) => {
            return AcoustIdBatchOutcome {
                errors: vec![format!("DB open error: {e}")],
                skipped: tracks.len(),
                ..Default::default()
            };
        }
    };
    identify_tracks_acoustid_with(
        &mut db,
        cfg,
        tracks,
        acoustid::run_fpcalc,
        acoustid::lookup_acoustid,
    )
}

pub fn identify_tracks_acoustid_with(
    db: &mut LibraryDb,
    cfg: &AcoustIdConfig,
    tracks: Vec<Track>,
    run_fpcalc_fn: impl FnMut(&Path, &Path) -> Result<(u64, String), FpcalcError>,
    lookup_fn: impl FnMut(&str, u64, &str) -> Result<Option<AcoustIdMatch>, String>,
) -> AcoustIdBatchOutcome {
    identify_tracks_acoustid_with_store(db, cfg, tracks, run_fpcalc_fn, lookup_fn)
}

pub fn identify_tracks_acoustid_with_store<S: AcoustIdStore>(
    db: &mut S,
    cfg: &AcoustIdConfig,
    tracks: Vec<Track>,
    mut run_fpcalc_fn: impl FnMut(&Path, &Path) -> Result<(u64, String), FpcalcError>,
    mut lookup_fn: impl FnMut(&str, u64, &str) -> Result<Option<AcoustIdMatch>, String>,
) -> AcoustIdBatchOutcome {
    let fpcalc_bin = cfg.resolve_fpcalc_binary();
    let api_key_opt = cfg.resolve_api_key();

    let mut updated_tracks = Vec::new();
    let mut fingerprinted = 0usize;
    let mut tagged = 0usize;
    let mut skipped = 0usize;
    let mut errors = Vec::new();
    let mut missing_key_noted = false;

    for mut t in tracks {
        if t.subsong_index.is_some() || t.is_stream() {
            skipped += 1;
            continue;
        }

        let tag_fp = t
            .tags
            .get_first("ACOUSTID_FINGERPRINT")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|fp| ((t.effective_duration_ms() / 1000).max(1), fp.to_string()));

        let db_fp = if tag_fp.is_none() && t.id.0 > 0 {
            match db.load_track_fingerprint(t.id) {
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
            }
        } else {
            None
        };

        let (dur_secs, fp) = match tag_fp.or(db_fp) {
            Some(pair) => pair,
            None => match run_fpcalc_fn(&fpcalc_bin, &t.path) {
                Ok((dur, fp)) => {
                    if t.id.0 > 0
                        && let Err(e) = db.save_track_fingerprint(t.id, Some(&fp))
                    {
                        error!("DB save fingerprint {}: {e}", t.path.display());
                    }
                    fingerprinted += 1;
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
                    "AcoustID client key not configured in Preferences -> AcoustID Tagging.".into(),
                );
            }
            continue;
        };

        match lookup_fn(api_key, dur_secs, &fp) {
            Ok(Some(m)) => {
                apply_acoustid_match_to_track(&mut t, &m, &fp);
                if let Err(e) = write_track_tags(&t.path, &t.tags) {
                    errors.push(format!("{}: {e}", t.path.display()));
                    continue;
                }
                if t.id.0 > 0 {
                    match db.upsert_single_track(&t) {
                        Ok(db_id) => t.id = db_id,
                        Err(e) => errors.push(format!("DB {}: {e}", t.path.display())),
                    }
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
                    }
                }
                tagged += 1;
                updated_tracks.push(t);
            }
            Ok(None) => skipped += 1,
            Err(e) => errors.push(format!("{} ({e})", t.path.display())),
        }
    }

    AcoustIdBatchOutcome {
        updated_tracks,
        fingerprinted,
        tagged,
        skipped,
        errors,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap};
    use rb_library::metadata::read_track_metadata;
    use std::path::PathBuf;
    use std::process::Command;

    fn write_test_flac(path: &Path) {
        let out = Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=0.4",
                "-c:a",
                "flac",
                "-metadata",
                "TITLE=",
                "-metadata",
                "ARTIST=",
                path.to_str().unwrap(),
            ])
            .output()
            .expect("ffmpeg must be available in test environment");
        assert!(out.status.success(), "ffmpeg failed: {:?}", out);
    }

    #[test]
    fn identify_acoustid_writes_ids_and_missing_metadata_to_file() {
        let mut db = LibraryDb::open_in_memory().unwrap();
        let tmp_dir = std::env::temp_dir().join(format!(
            "rb_acoustid_test_{}_{}",
            std::process::id(),
            now_unix_secs()
        ));
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let flac_cached = tmp_dir.join("cached.flac");
        let flac_new = tmp_dir.join("new.flac");
        write_test_flac(&flac_cached);
        write_test_flac(&flac_new);

        let mut t_cached = read_track_metadata(&flac_cached).unwrap();
        t_cached.in_library = true;
        t_cached.id = db.upsert_single_track(&t_cached).unwrap();
        db.save_track_fingerprint(t_cached.id, Some("FP_CACHED"))
            .unwrap();

        let mut t_new = read_track_metadata(&flac_new).unwrap();
        t_new.in_library = true;
        t_new.id = db.upsert_single_track(&t_new).unwrap();

        let stream = Track::new_stream(PathBuf::from("https://radio.example.com"), Some("Live"));

        let cfg = AcoustIdConfig {
            api_key: "test-key".into(),
            fpcalc_path: String::new(),
        };
        let mut fpcalc_calls = 0usize;
        let out = identify_tracks_acoustid_with(
            &mut db,
            &cfg,
            vec![t_cached.clone(), t_new.clone(), stream],
            |_, p| {
                fpcalc_calls += 1;
                assert_eq!(p, flac_new.as_path());
                Ok((210, "FP_NEW".into()))
            },
            |_, _, fp| {
                Ok(Some(AcoustIdMatch {
                    acoustid_id: format!("aid-{fp}"),
                    recording_id: format!("rec-{fp}"),
                    release_id: Some("rel-x".into()),
                    artist_ids: vec!["art-x".into()],
                    title: Some("Identified Title".into()),
                    artist: Some("Identified Artist".into()),
                    album: Some("Identified Album".into()),
                    score: 0.95,
                }))
            },
        );

        assert_eq!(fpcalc_calls, 1);
        assert_eq!(out.fingerprinted, 1);
        assert_eq!(out.tagged, 2);
        assert_eq!(out.skipped, 1);
        assert!(out.errors.is_empty(), "errors: {:?}", out.errors);

        let reread = read_track_metadata(&flac_new).unwrap();
        assert_eq!(reread.tags.get_first("ACOUSTID_ID"), Some("aid-FP_NEW"));
        assert_eq!(reread.tags.get_first("ACOUSTID_FINGERPRINT"), Some("FP_NEW"));
        assert_eq!(reread.tags.get_first("MUSICBRAINZ_TRACKID"), Some("rec-FP_NEW"));
        assert_eq!(reread.tags.get_first("MUSICBRAINZ_ALBUMID"), Some("rel-x"));
        assert_eq!(reread.tags.get_first("TITLE"), Some("Identified Title"));
        assert_eq!(reread.tags.get_first("ARTIST"), Some("Identified Artist"));
        assert_eq!(reread.tags.get_first("ALBUM"), Some("Identified Album"));

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn apply_acoustid_preserves_existing_title_artist_album() {
        let mut tags = TagMap::new();
        tags.set_single("TITLE", "Custom Title");
        tags.set_single("ARTIST", "Custom Artist");
        let mut t = Track {
            id: TrackId(1),
            path: PathBuf::from("/music/track.flac"),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 100,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties::default(),
            replay_gain: ReplayGainInfo::default(),
            tags,
            rating: None,
            play_count: 0,
            in_library: true,
        };
        let m = AcoustIdMatch {
            acoustid_id: "aid-1".into(),
            recording_id: "rec-1".into(),
            release_id: None,
            artist_ids: vec![],
            title: Some("Other Title".into()),
            artist: Some("Other Artist".into()),
            album: Some("Found Album".into()),
            score: 0.9,
        };
        apply_acoustid_match_to_track(&mut t, &m, "FP_1");
        assert_eq!(t.tags.get_first("TITLE"), Some("Custom Title"));
        assert_eq!(t.tags.get_first("ARTIST"), Some("Custom Artist"));
        assert_eq!(t.tags.get_first("ALBUM"), Some("Found Album"));
        assert_eq!(t.tags.get_first("ACOUSTID_ID"), Some("aid-1"));
        assert_eq!(t.tags.get_first("ACOUSTID_FINGERPRINT"), Some("FP_1"));
    }
}
