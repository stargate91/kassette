use crate::musicbrainz::MbReleaseCandidate;
use crate::scrobble::now_unix_secs;
use rb_core::{Track, TrackId};
use rb_library::cover_art::embed_album_art;
use rb_library::metadata::write_track_tags;
use rb_library::{LibraryDb, LibraryError, TrackEntityLink};
use std::path::Path;
use tracing::error;

/// Persistence contract for MusicBrainz release application and entity linking.
pub trait MbIdentificationStore {
    fn upsert_single_track(&mut self, track: &Track) -> Result<TrackId, LibraryError>;
    fn upsert_track_entity_links_batch(
        &mut self,
        links: &[TrackEntityLink],
    ) -> Result<(), LibraryError>;
}

impl MbIdentificationStore for LibraryDb {
    fn upsert_single_track(&mut self, track: &Track) -> Result<TrackId, LibraryError> {
        LibraryDb::upsert_single_track(self, track)
    }

    fn upsert_track_entity_links_batch(
        &mut self,
        links: &[TrackEntityLink],
    ) -> Result<(), LibraryError> {
        LibraryDb::upsert_track_entity_links_batch(self, links)
    }
}

#[derive(Debug, Clone, Default)]
pub struct MbApplyOutcome {
    pub updated_tracks: Vec<Track>,
    pub linked_count: usize,
    pub errors: Vec<String>,
}

/// Maps MusicBrainz release metadata fields onto a local track matched at `track_idx`.
pub fn apply_release_to_track(
    track: &mut Track,
    release: &MbReleaseCandidate,
    track_idx: usize,
) {
    if !release.mbid.trim().is_empty() {
        track.tags.set_single("MUSICBRAINZ_ALBUMID", release.mbid.trim());
    }
    if !release.artist.trim().is_empty() {
        track.tags.set_single("ARTIST", release.artist.trim());
        track.tags.set_single("ALBUM ARTIST", release.artist.trim());
    }
    if !release.artist_mbids.is_empty() {
        track
            .tags
            .set_multi("MUSICBRAINZ_ALBUMARTISTID", &release.artist_mbids.join(";"));
        track
            .tags
            .set_multi("MUSICBRAINZ_ARTISTID", &release.artist_mbids.join(";"));
    }
    if !release.title.trim().is_empty() {
        track.tags.set_single("ALBUM", release.title.trim());
    }
    if !release.date.trim().is_empty() {
        track.tags.set_single("DATE", release.date.trim());
    }
    if !release.label.trim().is_empty() {
        track.tags.set_single("PUBLISHER", release.label.trim());
    }
    if let Some(mb_trk) = release.tracks.get(track_idx) {
        if !mb_trk.title.trim().is_empty() {
            track.tags.set_single("TITLE", mb_trk.title.trim());
        }
        if !mb_trk.number.trim().is_empty() {
            track.tags.set_single("TRACKNUMBER", mb_trk.number.trim());
        }
        track
            .tags
            .set_single("DISCNUMBER", mb_trk.disc.to_string());
        if let Some(ref rec_mbid) = mb_trk.recording_mbid {
            track.tags.set_single("MUSICBRAINZ_TRACKID", rec_mbid);
        }
        if let Some(ref isrc) = mb_trk.isrc {
            track.tags.set_single("ISRC", isrc);
        }
        if !mb_trk.artist_mbids.is_empty() {
            track
                .tags
                .set_multi("MUSICBRAINZ_ARTISTID", &mb_trk.artist_mbids.join(";"));
        }
    }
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

pub fn apply_musicbrainz_release_with_store<S: MbIdentificationStore>(
    mut db_opt: Option<&mut S>,
    tracks: &mut [Track],
    release: &MbReleaseCandidate,
    cover_bytes: Option<&[u8]>,
    link_only: bool,
) -> MbApplyOutcome {
    let mut updated_tracks = Vec::new();
    let mut links_to_save: Vec<TrackEntityLink> = Vec::new();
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
            links_to_save.push(TrackEntityLink {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::musicbrainz::MbTrackInfo;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap};
    use std::path::PathBuf;

    #[test]
    fn apply_musicbrainz_link_only_links_db_and_skips_streams() {
        let mut db = LibraryDb::open_in_memory().unwrap();
        let mut local = Track {
            id: TrackId(0),
            path: PathBuf::from("/music/01.flac"),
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
        local.id = db.upsert_single_track(&local).unwrap();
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
    fn apply_release_to_track_maps_release_and_recording_tags() {
        let detail = MbReleaseCandidate {
            mbid: "rel-123".into(),
            title: "Music Has the Right to Children".into(),
            artist: "Boards of Canada".into(),
            artist_mbids: vec!["art-boc".into()],
            date: "1998-04-20".into(),
            country: "GB".into(),
            label: "Warp Records".into(),
            track_count: 2,
            tracks: vec![
                MbTrackInfo {
                    number: "1".into(),
                    disc: 1,
                    title: "Wildlife Analysis".into(),
                    length_ms: Some(75_000),
                    recording_mbid: None,
                    isrc: None,
                    artist_mbids: Vec::new(),
                },
                MbTrackInfo {
                    number: "2".into(),
                    disc: 1,
                    title: "An Eagle in Your Mind".into(),
                    length_ms: Some(385_000),
                    recording_mbid: Some("rec-eagle".into()),
                    isrc: Some("GBBPW9800002".into()),
                    artist_mbids: Vec::new(),
                },
            ],
        };
        let mut tags = TagMap::new();
        tags.set_single("ARTIST", "Old");
        tags.set_single("ALBUM", "OldAlb");
        let mut trk = Track {
            id: TrackId(10),
            path: PathBuf::from("/music/10.flac"),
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
        apply_release_to_track(&mut trk, &detail, 1);
        assert_eq!(trk.tags.get_first("ARTIST"), Some("Boards of Canada"));
        assert_eq!(trk.tags.get_first("ALBUM ARTIST"), Some("Boards of Canada"));
        assert_eq!(trk.tags.get_first("ALBUM"), Some("Music Has the Right to Children"));
        assert_eq!(trk.tags.get_first("DATE"), Some("1998-04-20"));
        assert_eq!(trk.tags.get_first("TITLE"), Some("An Eagle in Your Mind"));
        assert_eq!(trk.tags.get_first("TRACKNUMBER"), Some("2"));
        assert_eq!(trk.tags.get_first("DISCNUMBER"), Some("1"));
        assert_eq!(trk.tags.get_first("MUSICBRAINZ_ALBUMID"), Some("rel-123"));
        assert_eq!(trk.tags.get_first("MUSICBRAINZ_TRACKID"), Some("rec-eagle"));
        assert_eq!(trk.tags.get_first("MUSICBRAINZ_ARTISTID"), Some("art-boc"));
        assert_eq!(trk.tags.get_first("ISRC"), Some("GBBPW9800002"));
    }
}

