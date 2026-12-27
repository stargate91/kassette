use lofty::prelude::ItemKey;
use lofty::tag::ItemValue;

pub(super) fn item_value_as_str(val: &ItemValue) -> Option<&str> {
    match val {
        ItemValue::Text(s) | ItemValue::Locator(s) => Some(s.as_str()),
        ItemValue::Binary(_) => None,
    }
}

/// Maps a `lofty::ItemKey` to Kassette's canonical uppercase `TagMap` field name.
pub(super) fn item_key_to_field_name(key: ItemKey) -> std::borrow::Cow<'static, str> {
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

