use crate::discogs::DiscogsReleaseDetail;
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

/// Maps Discogs release metadata fields onto a local track matched at `track_idx`.
pub fn apply_discogs_release_to_track(
    track: &mut Track,
    release: &DiscogsReleaseDetail,
    track_idx: usize,
    normalize_vinyl_pos: bool,
) {
    if !release.artist.is_empty() {
        track.tags.set_single("ALBUM ARTIST", release.artist.clone());
        if track.tags.get_first("ARTIST").is_none() {
            track.tags.set_single("ARTIST", release.artist.clone());
        }
    }
    if !release.title.is_empty() {
        track.tags.set_single("ALBUM", release.title.clone());
    }
    if !release.year.is_empty() {
        track.tags.set_single("DATE", release.year.clone());
    }
    if !release.label.is_empty() {
        track.tags.set_single("PUBLISHER", release.label.clone());
    }
    if !release.catno.is_empty() {
        track.tags.set_single("CATALOGNUMBER", release.catno.clone());
    }
    if !release.format.is_empty() {
        track.tags.set_single("MEDIATYPE", release.format.clone());
    }

    let mut genre_list = release.genres.clone();
    for s in &release.styles {
        if !genre_list.iter().any(|g| g.eq_ignore_ascii_case(s)) {
            genre_list.push(s.clone());
        }
    }
    if !genre_list.is_empty() {
        track.tags.set_single("GENRE", "");
        for g in &genre_list {
            track.tags.add("GENRE", g.clone());
        }
    }
    if !release.styles.is_empty() {
        track.tags.set_single("STYLE", "");
        for s in &release.styles {
            track.tags.add("STYLE", s.clone());
        }
    }
    track
        .tags
        .set_single("DISCOGS_RELEASE_ID", release.id.to_string());

    if let Some(dtrack) = release.tracks.get(track_idx) {
        if !dtrack.title.is_empty() {
            track.tags.set_single("TITLE", dtrack.title.clone());
        }
        let num_val = if normalize_vinyl_pos || dtrack.position.is_empty() {
            (track_idx + 1).to_string()
        } else {
            dtrack.position.clone()
        };
        track.tags.set_single("TRACKNUMBER", num_val);
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discogs::DiscogsTrackInfo;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap};
    use std::path::PathBuf;

    #[test]
    fn apply_discogs_release_to_track_writes_vinyl_and_catalog_tags() {
        let detail = DiscogsReleaseDetail {
            id: 987654,
            title: "Shellshock EP".into(),
            artist: "Noisia".into(),
            year: "2010-03-15".into(),
            country: "UK".into(),
            label: "Vision Recordings".into(),
            catno: "VSN009".into(),
            format: "Vinyl, 12\", 45 RPM".into(),
            genres: vec!["Electronic".into()],
            styles: vec!["Drum n Bass".into(), "Neurofunk".into()],
            tracks: vec![
                DiscogsTrackInfo {
                    position: "A".into(),
                    title: "Shellshock".into(),
                    duration_ms: Some(232_000),
                },
                DiscogsTrackInfo {
                    position: "B".into(),
                    title: "Block Control VIP".into(),
                    duration_ms: Some(280_000),
                },
            ],
            cover_url: None,
        };
        let mut track = Track {
            id: TrackId(1),
            path: PathBuf::from("/music/01.flac"),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 0,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties::default(),
            replay_gain: ReplayGainInfo::default(),
            tags: TagMap::new(),
            rating: None,
            play_count: 0,
            in_library: true,
        };
        apply_discogs_release_to_track(&mut track, &detail, 1, true);
        assert_eq!(track.tags.get_first("TITLE"), Some("Block Control VIP"));
        assert_eq!(track.tags.get_first("TRACKNUMBER"), Some("2"));
        assert_eq!(track.tags.get_first("CATALOGNUMBER"), Some("VSN009"));
        assert_eq!(track.tags.get_first("PUBLISHER"), Some("Vision Recordings"));
        assert_eq!(track.tags.get_first("DISCOGS_RELEASE_ID"), Some("987654"));
    }
}

