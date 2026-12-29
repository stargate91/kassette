mod flac_inplace;
mod keys;
mod read;
mod write;

pub use read::{read_file_tag_map, read_track_metadata};
pub use write::{apply_bpm_to_track, apply_replay_gain_to_track, write_track_tags};

use std::path::Path;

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

#[cfg(test)]
mod tests {
    use super::keys::canonical_identifier_key;
    use super::read::extract_tags_from_lofty_tag;
    use super::write::apply_custom_tags_to_concrete;
    use super::*;
    use lofty::TextEncoding;
    use lofty::id3::v2::{ExtendedTextFrame, Frame, Id3v2Tag, PopularimeterFrame};
    use lofty::ogg::tag::VorbisComments;
    use lofty::prelude::Accessor;
    use lofty::tag::{Tag, TagType};
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap, Track, TrackId};
    use std::collections::BTreeSet;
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

    #[test]
    fn read_and_write_preserve_arbitrary_custom_vorbis_and_id3_tags() {
        let mut vc = VorbisComments::new();
        vc.set_title(String::from("Track One"));
        vc.push(String::from("CUSTOM_STYLE"), String::from("Acid Techno"));
        vc.push(String::from("EDITION"), String::from("White Label"));
        let vc_tag = Tag::from(vc);
        let mut vc_map = TagMap::new();
        let mut rg = ReplayGainInfo::default();
        extract_tags_from_lofty_tag(&vc_tag, &mut vc_map, &mut rg);
        assert_eq!(vc_map.get_first("TITLE"), Some("Track One"));
        assert_eq!(vc_map.get_first("CUSTOM_STYLE"), Some("Acid Techno"));
        assert_eq!(vc_map.get_first("EDITION"), Some("White Label"));

        let mut custom_keys = BTreeSet::new();
        custom_keys.insert("ADDED_CUSTOM".to_string());
        vc_map.set_single("ADDED_CUSTOM", "Value 42");
        vc_map.set_multi("CUSTOM_STYLE", "");
        let rewritten_vc = apply_custom_tags_to_concrete(
            vc_tag,
            TagType::VorbisComments,
            &vc_map,
            &custom_keys,
        )
        .unwrap();
        let mut vc_map2 = TagMap::new();
        extract_tags_from_lofty_tag(&rewritten_vc, &mut vc_map2, &mut rg);
        assert_eq!(vc_map2.get_first("CUSTOM_STYLE"), None);
        assert_eq!(vc_map2.get_first("EDITION"), Some("White Label"));
        assert_eq!(vc_map2.get_first("ADDED_CUSTOM"), Some("Value 42"));

        let mut id3 = Id3v2Tag::default();
        id3.insert(Frame::UserText(ExtendedTextFrame::new(
            TextEncoding::UTF8,
            "CUSTOM_LABEL_CODE",
            "LC-9999",
        )));
        let id3_tag = Tag::from(id3);
        let mut id3_map = TagMap::new();
        extract_tags_from_lofty_tag(&id3_tag, &mut id3_map, &mut rg);
        assert_eq!(id3_map.get_first("CUSTOM_LABEL_CODE"), Some("LC-9999"));
    }

    #[test]
    fn rating_roundtrips_for_vorbis_and_id3_popm() {
        // ID3v2 POPM (196 = 4 stars) reads into RATING tag
        let mut id3 = Id3v2Tag::default();
        id3.insert(Frame::Popularimeter(PopularimeterFrame::new(
            "user@example.com",
            196,
            7,
        )));
        let id3_tag = Tag::from(id3);
        let mut id3_map = TagMap::new();
        let mut rg = ReplayGainInfo::default();
        extract_tags_from_lofty_tag(&id3_tag, &mut id3_map, &mut rg);
        assert_eq!(id3_map.get_first("RATING"), Some("4"));

        // Updating RATING to 5 updates POPM byte to 255 while keeping email & play counter
        id3_map.set_single("RATING", "5");
        let rewritten_id3 = apply_custom_tags_to_concrete(
            id3_tag,
            TagType::Id3v2,
            &id3_map,
            &BTreeSet::new(),
        )
        .unwrap();
        let parsed_id3 = Id3v2Tag::from(rewritten_id3.clone());
        let popm = parsed_id3
            .into_iter()
            .find_map(|f| match f {
                Frame::Popularimeter(p) => Some((p.email.into_owned(), p.rating, p.counter)),
                _ => None,
            })
            .expect("POPM frame preserved");
        assert_eq!(popm, ("user@example.com".to_string(), 255, 7));

        // Clearing RATING removes both TXXX:RATING and POPM
        id3_map.set_single("RATING", "");
        let cleared_id3 = apply_custom_tags_to_concrete(
            rewritten_id3,
            TagType::Id3v2,
            &id3_map,
            &BTreeSet::new(),
        )
        .unwrap();
        let mut cleared_map = TagMap::new();
        extract_tags_from_lofty_tag(&cleared_id3, &mut cleared_map, &mut rg);
        assert_eq!(cleared_map.get_first("RATING"), None);

        // VorbisComments RATING=3 -> write -> read -> clear
        let vc_tag = Tag::from(VorbisComments::new());
        let mut vc_map = TagMap::new();
        vc_map.set_single("RATING", "3");
        let rewritten_vc = apply_custom_tags_to_concrete(
            vc_tag,
            TagType::VorbisComments,
            &vc_map,
            &BTreeSet::new(),
        )
        .unwrap();
        let mut vc_read = TagMap::new();
        extract_tags_from_lofty_tag(&rewritten_vc, &mut vc_read, &mut rg);
        assert_eq!(vc_read.get_first("RATING"), Some("3"));
    }
}
