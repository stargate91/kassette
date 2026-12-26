use crate::now_unix_secs;
use lofty::config::WriteOptions;
use lofty::file::AudioFile;
use lofty::prelude::{Accessor, ItemKey, TaggedFileExt};
use lofty::tag::{ItemValue, Tag, TagItem};
use rb_core::{AudioProperties, ReplayGainInfo, TagMap, Track, TrackId};
use std::path::Path;
use std::time::UNIX_EPOCH;

const AUDIO_EXTENSIONS: &[&str] = &[
    "flac", "mp3", "ogg", "oga", "m4a", "mp4", "m4v", "mov", "aac", "alac", "wav", "aiff", "aif",
    "caf", "mkv", "mka", "webm", "wv", "ape", "mpc", "mp+", "mpp", "opus",
];

const VIDEO_EXTENSIONS: &[&str] = &["mp4", "mkv", "webm", "mov", "m4v"];

pub fn is_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| AUDIO_EXTENSIONS.iter().any(|&a| ext.eq_ignore_ascii_case(a)))
}

pub fn is_video_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| VIDEO_EXTENSIONS.iter().any(|&v| ext.eq_ignore_ascii_case(v)))
}

/// Reads metadata and audio stream properties from a file using `lofty`.
pub fn read_track_metadata(path: &Path) -> Result<Track, Box<dyn std::error::Error + Send + Sync>> {
    let meta = std::fs::metadata(path)?;
    let file_size = meta.len();
    let modified_unix_secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    // Skip reading embedded cover art during library/folder scanning so multi-MB artwork
    // payloads aren't allocated and immediately discarded for every track.
    let tagged_file = match lofty::probe::Probe::open(path)?
        .options(lofty::config::ParseOptions::new().read_cover_art(false))
        .read()
    {
        Ok(tf) => tf,
        Err(err) if is_video_file(path) && file_size > 0 => {
            tracing::warn!(
                "Lofty failed to parse video container '{}' ({err}); using video fallback metadata",
                path.display()
            );
            return Ok(build_video_fallback_track(path, file_size, modified_unix_secs));
        }
        Err(err) => return Err(Box::new(err)),
    };
    let props = tagged_file.properties();
    let sample_rate = match props.sample_rate() {
        Some(sr) if sr > 0 => sr,
        other => {
            tracing::warn!(
                "Missing/zero audio sample rate ({other:?}) in metadata for {}",
                path.display()
            );
            0
        }
    };
    let channels = match props.channels() {
        Some(ch) if ch > 0 => ch as u16,
        other => {
            tracing::warn!(
                "Missing/zero audio channels ({other:?}) in metadata for {}",
                path.display()
            );
            0
        }
    };
    let codec = format!("{:?}", tagged_file.file_type()).to_uppercase();

    let mut tags = TagMap::new();
    let mut rg = ReplayGainInfo::default();

    if let Some(tag) = tagged_file.primary_tag().or_else(|| tagged_file.first_tag()) {
        for item in tag.items() {
            if let Some(val) = item.value().text() {
                let key_cow = item_key_to_field_name(item.key());
                match item.key() {
                    ItemKey::ReplayGainTrackGain => rg.track_gain_db = parse_rg_db(val),
                    ItemKey::ReplayGainTrackPeak => rg.track_peak = val.trim().parse::<f32>().ok(),
                    ItemKey::ReplayGainAlbumGain => rg.album_gain_db = parse_rg_db(val),
                    ItemKey::ReplayGainAlbumPeak => rg.album_peak = val.trim().parse::<f32>().ok(),
                    _ => {}
                }
                tags.add_multi(key_cow.as_ref(), val);
            }
        }

        if tags.get_all("TITLE").is_empty()
            && let Some(v) = tag.title()
        {
            tags.add("TITLE", v.as_ref());
        }
        if tags.get_all("ARTIST").is_empty()
            && let Some(v) = tag.artist()
        {
            tags.add_multi("ARTIST", v.as_ref());
        }
        if tags.get_all("ALBUM").is_empty()
            && let Some(v) = tag.album()
        {
            tags.add("ALBUM", v.as_ref());
        }
        if tags.get_all("GENRE").is_empty()
            && let Some(v) = tag.genre()
        {
            tags.add_multi("GENRE", v.as_ref());
        }
        if tags.get_all("DATE").is_empty()
            && let Some(y) = tag.date()
        {
            tags.add("DATE", y.year.to_string());
        }
        if tags.get_all("TRACKNUMBER").is_empty()
            && let Some(t) = tag.track()
        {
            tags.add("TRACKNUMBER", t.to_string());
        }
        if tags.get_all("DISCNUMBER").is_empty()
            && let Some(d) = tag.disk()
        {
            tags.add("DISCNUMBER", d.to_string());
        }
        if tags.get_all("ALBUM ARTIST").is_empty()
            && let Some(aa) = tag.get_string(ItemKey::AlbumArtist)
        {
            tags.add_multi("ALBUM ARTIST", aa);
        }
    }

    Ok(Track {
        id: TrackId(0),
        path: path.to_path_buf(),
        subsong_index: None,
        start_ms: None,
        end_ms: None,
        file_size,
        modified_unix_secs,
        added_unix_secs: now_unix_secs(),
        last_played_unix_secs: None,
        audio: AudioProperties {
            sample_rate,
            channels,
            bit_depth: props.bit_depth(),
            bitrate_kbps: props.audio_bitrate(),
            duration_ms: props.duration().as_millis() as u64,
            codec,
        },
        replay_gain: rg,
        tags,
        rating: None,
        play_count: 0,
        in_library: false,
    })
}

fn build_video_fallback_track(path: &Path, file_size: u64, modified_unix_secs: i64) -> Track {
    let mut tags = TagMap::new();
    let title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Video Clip")
        .to_string();
    tags.set_single("TITLE", title);
    let codec = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("VIDEO")
        .to_ascii_uppercase();
    Track {
        id: TrackId(0),
        path: path.to_path_buf(),
        subsong_index: None,
        start_ms: None,
        end_ms: None,
        file_size,
        modified_unix_secs,
        added_unix_secs: now_unix_secs(),
        last_played_unix_secs: None,
        audio: AudioProperties {
            sample_rate: 0,
            channels: 2,
            bit_depth: None,
            bitrate_kbps: None,
            duration_ms: 0,
            codec,
        },
        replay_gain: ReplayGainInfo::default(),
        tags,
        rating: None,
        play_count: 0,
        in_library: false,
    }
}

fn parse_rg_db(s: &str) -> Option<f32> {
    s.split_whitespace().next()?.trim().parse::<f32>().ok()
}

/// Maps a `lofty::ItemKey` to Kassette's canonical uppercase `TagMap` field name.
fn item_key_to_field_name(key: ItemKey) -> std::borrow::Cow<'static, str> {
    let fixed = match key {
        ItemKey::TrackTitle => "TITLE",
        ItemKey::TrackArtist => "ARTIST",
        ItemKey::AlbumTitle => "ALBUM",
        ItemKey::AlbumArtist => "ALBUM ARTIST",
        ItemKey::Genre => "GENRE",
        ItemKey::RecordingDate | ItemKey::Year => "DATE",
        ItemKey::TrackNumber => "TRACKNUMBER",
        ItemKey::DiscNumber => "DISCNUMBER",
        ItemKey::ReplayGainTrackGain => "REPLAYGAIN_TRACK_GAIN",
        ItemKey::ReplayGainTrackPeak => "REPLAYGAIN_TRACK_PEAK",
        ItemKey::ReplayGainAlbumGain => "REPLAYGAIN_ALBUM_GAIN",
        ItemKey::ReplayGainAlbumPeak => "REPLAYGAIN_ALBUM_PEAK",
        ItemKey::Composer => "COMPOSER",
        ItemKey::Comment => "COMMENT",
        ItemKey::Label => "PUBLISHER",
        ItemKey::Conductor => "CONDUCTOR",
        ItemKey::Lyrics | ItemKey::UnsyncLyrics => "LYRICS",
        ItemKey::MusicBrainzRecordingId => "MUSICBRAINZ_TRACKID",
        ItemKey::MusicBrainzTrackId => "MUSICBRAINZ_RELEASETRACKID",
        ItemKey::MusicBrainzReleaseId => "MUSICBRAINZ_ALBUMID",
        ItemKey::MusicBrainzReleaseGroupId => "MUSICBRAINZ_RELEASEGROUPID",
        ItemKey::MusicBrainzArtistId => "MUSICBRAINZ_ARTISTID",
        ItemKey::MusicBrainzReleaseArtistId => "MUSICBRAINZ_ALBUMARTISTID",
        ItemKey::MusicBrainzWorkId => "MUSICBRAINZ_WORKID",
        ItemKey::MusicBrainzReleaseType => "MUSICBRAINZ_ALBUMTYPE",
        ItemKey::Isrc => "ISRC",
        ItemKey::Bpm => "BPM",
        ItemKey::AcoustId => "ACOUSTID_ID",
        ItemKey::AcoustIdFingerprint => "ACOUSTID_FINGERPRINT",
        other => {
            let raw_upper = other
                .map_key(lofty::tag::TagType::VorbisComments)
                .map(|s| s.to_ascii_uppercase())
                .unwrap_or_else(|| format!("{other:?}").to_ascii_uppercase());
            return std::borrow::Cow::Owned(canonical_identifier_key(&raw_upper).into_owned());
        }
    };
    std::borrow::Cow::Borrowed(fixed)
}

/// Maps free-form or format-specific MusicBrainz/ISRC/AcoustID tag names to canonical Vorbis-style keys.
pub(crate) fn canonical_identifier_key(raw_upper: &str) -> std::borrow::Cow<'_, str> {
    let trimmed = raw_upper.trim();
    let canonical = match trimmed {
        "MUSICBRAINZ TRACK ID"
        | "MUSICBRAINZ_RECORDINGID"
        | "MUSICBRAINZ RECORDING ID"
        | "----:COM.APPLE.ITUNES:MUSICBRAINZ TRACK ID" => "MUSICBRAINZ_TRACKID",
        "MUSICBRAINZ RELEASE TRACK ID"
        | "----:COM.APPLE.ITUNES:MUSICBRAINZ RELEASE TRACK ID" => "MUSICBRAINZ_RELEASETRACKID",
        "MUSICBRAINZ ALBUM ID"
        | "MUSICBRAINZ_RELEASEID"
        | "MUSICBRAINZ RELEASE ID"
        | "----:COM.APPLE.ITUNES:MUSICBRAINZ ALBUM ID" => "MUSICBRAINZ_ALBUMID",
        "MUSICBRAINZ RELEASE GROUP ID"
        | "----:COM.APPLE.ITUNES:MUSICBRAINZ RELEASE GROUP ID" => "MUSICBRAINZ_RELEASEGROUPID",
        "MUSICBRAINZ ARTIST ID" | "----:COM.APPLE.ITUNES:MUSICBRAINZ ARTIST ID" => {
            "MUSICBRAINZ_ARTISTID"
        }
        "MUSICBRAINZ ALBUM ARTIST ID"
        | "MUSICBRAINZ_RELEASEARTISTID"
        | "MUSICBRAINZ RELEASE ARTIST ID"
        | "----:COM.APPLE.ITUNES:MUSICBRAINZ ALBUM ARTIST ID" => "MUSICBRAINZ_ALBUMARTISTID",
        "MUSICBRAINZ WORK ID" | "----:COM.APPLE.ITUNES:MUSICBRAINZ WORK ID" => {
            "MUSICBRAINZ_WORKID"
        }
        "MUSICBRAINZ ALBUM TYPE"
        | "MUSICBRAINZ_RELEASETYPE"
        | "----:COM.APPLE.ITUNES:MUSICBRAINZ ALBUM TYPE" => "MUSICBRAINZ_ALBUMTYPE",
        "TSRC" | "----:COM.APPLE.ITUNES:ISRC" => "ISRC",
        "ACOUSTID ID" | "----:COM.APPLE.ITUNES:ACOUSTID ID" => "ACOUSTID_ID",
        "ACOUSTID FINGERPRINT"
        | "CHROMAPRINT"
        | "----:COM.APPLE.ITUNES:ACOUSTID FINGERPRINT" => "ACOUSTID_FINGERPRINT",
        _ => return std::borrow::Cow::Borrowed(trimmed),
    };
    std::borrow::Cow::Borrowed(canonical)
}

/// Writes common metadata tags and ReplayGain tags back to the audio file on disk.
pub fn write_track_tags(
    path: &Path,
    tags: &TagMap,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut tagged_file = lofty::read_from_path(path)?;
    let primary_type = tagged_file.primary_tag_type();
    if tagged_file.primary_tag().is_none() {
        tagged_file.insert_tag(Tag::new(primary_type));
    }
    let tag = tagged_file
        .primary_tag_mut()
        .ok_or("failed to create primary tag")?;

    let set_or_remove = |tag: &mut Tag, key: ItemKey, field: &str| {
        if let Some(v) = tags.get_first(field) {
            tag.insert_text(key, v.to_string());
        } else {
            tag.remove_key(key);
        }
    };
    let set_multi_or_remove = |tag: &mut Tag, key: ItemKey, field: &str| {
        tag.remove_key(key);
        for v in tags.get_all(field) {
            tag.push(TagItem::new(key, ItemValue::Text(v.clone())));
        }
    };

    if let Some(v) = tags.get_first("TITLE") {
        tag.set_title(v.to_string());
    } else {
        tag.remove_title();
    }
    set_multi_or_remove(tag, ItemKey::TrackArtist, "ARTIST");
    if let Some(v) = tags.get_first("ALBUM") {
        tag.set_album(v.to_string());
    } else {
        tag.remove_album();
    }
    set_multi_or_remove(tag, ItemKey::Genre, "GENRE");
    if let Some(t) = tags
        .get_first("TRACKNUMBER")
        .and_then(|s| s.split('/').next())
        .and_then(|s| s.trim().parse::<u32>().ok())
    {
        tag.set_track(t);
    } else {
        tag.remove_track();
    }
    if let Some(d) = tags
        .get_first("DISCNUMBER")
        .and_then(|s| s.split('/').next())
        .and_then(|s| s.trim().parse::<u32>().ok())
    {
        tag.set_disk(d);
    } else {
        tag.remove_disk();
    }

    set_multi_or_remove(tag, ItemKey::AlbumArtist, "ALBUM ARTIST");
    set_or_remove(tag, ItemKey::RecordingDate, "DATE");
    set_multi_or_remove(tag, ItemKey::Composer, "COMPOSER");
    set_or_remove(tag, ItemKey::Comment, "COMMENT");
    set_or_remove(tag, ItemKey::Label, "PUBLISHER");
    set_multi_or_remove(tag, ItemKey::Conductor, "CONDUCTOR");
    set_or_remove(tag, ItemKey::Lyrics, "LYRICS");
    set_or_remove(tag, ItemKey::ReplayGainTrackGain, "REPLAYGAIN_TRACK_GAIN");
    set_or_remove(tag, ItemKey::ReplayGainTrackPeak, "REPLAYGAIN_TRACK_PEAK");
    set_or_remove(tag, ItemKey::ReplayGainAlbumGain, "REPLAYGAIN_ALBUM_GAIN");
    set_or_remove(tag, ItemKey::ReplayGainAlbumPeak, "REPLAYGAIN_ALBUM_PEAK");
    set_or_remove(tag, ItemKey::Bpm, "BPM");

    const HANDLED_KEYS: &[&str] = &[
        "TITLE",
        "ARTIST",
        "ALBUM",
        "GENRE",
        "TRACKNUMBER",
        "DISCNUMBER",
        "ALBUM ARTIST",
        "DATE",
        "COMPOSER",
        "COMMENT",
        "PUBLISHER",
        "CONDUCTOR",
        "LYRICS",
        "BPM",
        "REPLAYGAIN_TRACK_GAIN",
        "REPLAYGAIN_TRACK_PEAK",
        "REPLAYGAIN_ALBUM_GAIN",
        "REPLAYGAIN_ALBUM_PEAK",
    ];
    let tag_type = tag.tag_type();
    let existing_extra: Vec<(ItemKey, String)> = tag
        .items()
        .filter_map(|it| {
            let k = it.key();
            let name = item_key_to_field_name(k).into_owned();
            (!HANDLED_KEYS.contains(&name.as_str())).then_some((k, name))
        })
        .collect();
    for (ik, name) in existing_extra {
        if tags.get_first(&name).is_none() {
            tag.remove_key(ik);
        }
    }
    for (k, vals) in tags.iter() {
        if HANDLED_KEYS.contains(&k) {
            continue;
        }
        if let Some(ik) = ItemKey::from_key(tag_type, k)
            .or_else(|| ItemKey::from_key(lofty::tag::TagType::VorbisComments, k))
        {
            tag.remove_key(ik);
            for v in vals {
                tag.push(TagItem::new(ik, ItemValue::Text(v.clone())));
            }
        }
    }

    tagged_file.save_to_path(path, WriteOptions::default())?;
    Ok(())
}

/// Applies computed ReplayGain track and optional album values to both `track.replay_gain` and `track.tags`.
pub fn apply_replay_gain_to_track(
    track: &mut Track,
    track_gain_db: f32,
    track_peak: f32,
    album_gain_db: Option<f32>,
    album_peak: Option<f32>,
) {
    track.replay_gain.track_gain_db = Some(track_gain_db);
    track.replay_gain.track_peak = Some(track_peak);
    track
        .tags
        .set_single("REPLAYGAIN_TRACK_GAIN", format!("{track_gain_db:+.2} dB"));
    track
        .tags
        .set_single("REPLAYGAIN_TRACK_PEAK", format!("{track_peak:.6}"));
    if let Some(ag) = album_gain_db {
        track.replay_gain.album_gain_db = Some(ag);
        track
            .tags
            .set_single("REPLAYGAIN_ALBUM_GAIN", format!("{ag:+.2} dB"));
    }
    if let Some(ap) = album_peak {
        track.replay_gain.album_peak = Some(ap);
        track
            .tags
            .set_single("REPLAYGAIN_ALBUM_PEAK", format!("{ap:.6}"));
    }
}

/// Applies detected BPM (rounded integer) to `track.tags`.
pub fn apply_bpm_to_track(track: &mut Track, bpm: u16) {
    track.tags.set_single("BPM", bpm.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn apply_replay_gain_to_track_updates_fields_and_tags() {
        let mut track = Track {
            id: TrackId(1),
            path: PathBuf::from("/tmp/01.flac"),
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
        apply_replay_gain_to_track(&mut track, -6.25, 0.912345, Some(-7.1), Some(0.987654));
        assert_eq!(track.replay_gain.track_gain_db, Some(-6.25));
        assert_eq!(track.replay_gain.album_gain_db, Some(-7.1));
        assert_eq!(track.tags.get_first("REPLAYGAIN_TRACK_GAIN"), Some("-6.25 dB"));
        assert_eq!(track.tags.get_first("REPLAYGAIN_TRACK_PEAK"), Some("0.912345"));
        assert_eq!(track.tags.get_first("REPLAYGAIN_ALBUM_GAIN"), Some("-7.10 dB"));
        assert_eq!(track.tags.get_first("REPLAYGAIN_ALBUM_PEAK"), Some("0.987654"));
    }

    #[test]
    fn canonical_identifier_key_normalizes_mbid_isrc_and_fingerprint_aliases() {
        assert_eq!(
            canonical_identifier_key("MUSICBRAINZ TRACK ID"),
            "MUSICBRAINZ_TRACKID"
        );
        assert_eq!(
            canonical_identifier_key("MUSICBRAINZ_RECORDINGID"),
            "MUSICBRAINZ_TRACKID"
        );
        assert_eq!(
            canonical_identifier_key("MUSICBRAINZ ALBUM ID"),
            "MUSICBRAINZ_ALBUMID"
        );
        assert_eq!(
            canonical_identifier_key("MUSICBRAINZ ARTIST ID"),
            "MUSICBRAINZ_ARTISTID"
        );
        assert_eq!(canonical_identifier_key("TSRC"), "ISRC");
        assert_eq!(
            canonical_identifier_key("ACOUSTID FINGERPRINT"),
            "ACOUSTID_FINGERPRINT"
        );
        assert_eq!(canonical_identifier_key("CUSTOM_TAG"), "CUSTOM_TAG");
    }
}

