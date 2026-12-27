use crate::now_unix_secs;
use lofty::TextEncoding;
use lofty::config::WriteOptions;
use lofty::file::AudioFile;
use lofty::id3::v2::{ExtendedTextFrame, Frame, Id3v2Tag};
use lofty::mp4::{Atom, AtomData, AtomIdent, Ilst};
use lofty::ogg::tag::VorbisComments;
use lofty::prelude::{Accessor, ItemKey, TaggedFileExt};
use lofty::tag::{ItemValue, Tag, TagItem, TagType};
use rb_core::{AudioProperties, ReplayGainInfo, TagMap, Track, TrackId};
use std::collections::BTreeSet;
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
        extract_tags_from_lofty_tag(tag, &mut tags, &mut rg);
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

/// Reads the complete `TagMap` (including format-specific custom fields) from an audio file without loading artwork or audio properties.
pub fn read_file_tag_map(
    path: &Path,
) -> Result<TagMap, Box<dyn std::error::Error + Send + Sync>> {
    let tagged_file = lofty::probe::Probe::open(path)?
        .options(
            lofty::config::ParseOptions::new()
                .read_cover_art(false)
                .read_properties(false),
        )
        .read()?;
    let mut tags = TagMap::new();
    let mut rg = ReplayGainInfo::default();
    if let Some(tag) = tagged_file.primary_tag().or_else(|| tagged_file.first_tag()) {
        extract_tags_from_lofty_tag(tag, &mut tags, &mut rg);
    }
    Ok(tags)
}

fn item_value_as_str(val: &ItemValue) -> Option<&str> {
    match val {
        ItemValue::Text(s) | ItemValue::Locator(s) => Some(s.as_str()),
        ItemValue::Binary(_) => None,
    }
}

fn record_rg_and_tag(tags: &mut TagMap, rg: &mut ReplayGainInfo, field: &str, val: &str) {
    match field {
        "REPLAYGAIN_TRACK_GAIN" => rg.track_gain_db = parse_rg_db(val),
        "REPLAYGAIN_TRACK_PEAK" => rg.track_peak = val.trim().parse::<f32>().ok(),
        "REPLAYGAIN_ALBUM_GAIN" => rg.album_gain_db = parse_rg_db(val),
        "REPLAYGAIN_ALBUM_PEAK" => rg.album_peak = val.trim().parse::<f32>().ok(),
        _ => {}
    }
    tags.add_multi(field, val);
}

fn extract_tags_from_lofty_tag(tag: &Tag, tags: &mut TagMap, rg: &mut ReplayGainInfo) {
    for item in tag.items() {
        if let Some(val) = item_value_as_str(item.value()) {
            let key_cow = item_key_to_field_name(item.key());
            record_rg_and_tag(tags, rg, key_cow.as_ref(), val);
        }
    }

    if tag.has_format_specific_items() {
        extract_companion_items(tag, tags, rg);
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

fn extract_companion_items(tag: &Tag, tags: &mut TagMap, rg: &mut ReplayGainInfo) {
    match tag.tag_type() {
        TagType::VorbisComments => {
            let vc = VorbisComments::from(tag.clone());
            for (raw_key, val) in vc.items() {
                if ItemKey::from_key(TagType::VorbisComments, raw_key).is_none() {
                    let upper = raw_key.to_ascii_uppercase();
                    let field = canonical_identifier_key(&upper);
                    if !field.is_empty() {
                        record_rg_and_tag(tags, rg, field.as_ref(), val);
                    }
                }
            }
        }
        TagType::Id3v2 => {
            let id3 = Id3v2Tag::from(tag.clone());
            for frame in &id3 {
                match frame {
                    Frame::UserText(f) => {
                        let desc = f.description.trim();
                        if !desc.is_empty()
                            && ItemKey::from_key(TagType::Id3v2, desc).is_none()
                        {
                            let upper = desc.to_ascii_uppercase();
                            let field = canonical_identifier_key(&upper);
                            for part in f.content.split('\0') {
                                record_rg_and_tag(tags, rg, field.as_ref(), part);
                            }
                        }
                    }
                    Frame::UserUrl(f) => {
                        let desc = f.description.trim();
                        if desc.is_empty() || ItemKey::from_key(TagType::Id3v2, desc).is_none() {
                            let field = if desc.is_empty() {
                                std::borrow::Cow::Borrowed("URL")
                            } else {
                                std::borrow::Cow::Owned(
                                    canonical_identifier_key(&desc.to_ascii_uppercase()).into_owned(),
                                )
                            };
                            tags.add_multi(field.as_ref(), &f.content);
                        }
                    }
                    Frame::Text(f) => {
                        let id = f.id().as_str();
                        if ItemKey::from_key(TagType::Id3v2, id).is_none() {
                            for part in f.value.split('\0') {
                                tags.add_multi(id, part);
                            }
                        }
                    }
                    Frame::Url(f) => {
                        let id = f.id().as_str();
                        if ItemKey::from_key(TagType::Id3v2, id).is_none() {
                            tags.add_multi(id, f.url());
                        }
                    }
                    Frame::Timestamp(f) => {
                        let id = f.id().as_str();
                        if ItemKey::from_key(TagType::Id3v2, id).is_none() {
                            tags.add_multi(id, &f.timestamp.to_string());
                        }
                    }
                    Frame::KeyValue(f) => {
                        for (role, person) in f.key_value_pairs.iter() {
                            let r = role.trim();
                            let p = person.trim();
                            if !r.is_empty()
                                && !p.is_empty()
                                && ItemKey::from_key(TagType::Id3v2, r).is_none()
                            {
                                tags.add_multi(&r.to_ascii_uppercase(), p);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        TagType::Mp4Ilst => {
            let ilst = Ilst::from(tag.clone());
            for atom in &ilst {
                let field_opt: Option<String> = match atom.ident() {
                    AtomIdent::Freeform { mean, name } => {
                        let full = format!("----:{mean}:{name}");
                        if ItemKey::from_key(TagType::Mp4Ilst, &full).is_none() {
                            let raw = if mean.eq_ignore_ascii_case("com.apple.iTunes") {
                                name.to_ascii_uppercase()
                            } else {
                                format!("{mean}:{name}").to_ascii_uppercase()
                            };
                            Some(canonical_identifier_key(&raw).into_owned())
                        } else {
                            None
                        }
                    }
                    AtomIdent::Fourcc(cc) => std::str::from_utf8(cc)
                        .ok()
                        .filter(|s| ItemKey::from_key(TagType::Mp4Ilst, s).is_none())
                        .map(|s| s.to_ascii_uppercase()),
                };
                if let Some(field) = field_opt
                    && !field.is_empty()
                {
                    for data in atom.data() {
                        match data {
                            AtomData::UTF8(s) | AtomData::UTF16(s) => {
                                record_rg_and_tag(tags, rg, &field, s);
                            }
                            AtomData::SignedInteger(n) => {
                                tags.add_multi(&field, &n.to_string());
                            }
                            AtomData::UnsignedInteger(n) => {
                                tags.add_multi(&field, &n.to_string());
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        TagType::Ape => {
            let ape = lofty::ape::ApeTag::from(tag.clone());
            for item in &ape {
                let k = item.key();
                if ItemKey::from_key(TagType::Ape, k).is_none()
                    && let Some(val) = item_value_as_str(item.value())
                {
                    let upper = k.to_ascii_uppercase();
                    let field = canonical_identifier_key(&upper);
                    if !field.is_empty() {
                        record_rg_and_tag(tags, rg, field.as_ref(), val);
                    }
                }
            }
        }
        TagType::RiffInfo => {
            let riff = lofty::iff::wav::RiffInfoList::from(tag.clone());
            for (k, v) in &riff {
                if ItemKey::from_key(TagType::RiffInfo, k).is_none() {
                    let upper = k.to_ascii_uppercase();
                    let field = canonical_identifier_key(&upper);
                    if !field.is_empty() {
                        tags.add_multi(field.as_ref(), v);
                    }
                }
            }
        }
        _ => {}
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
    set_or_remove(tag, ItemKey::AcoustId, "ACOUSTID_ID");
    set_or_remove(tag, ItemKey::AcoustIdFingerprint, "ACOUSTID_FINGERPRINT");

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
        "ACOUSTID_ID",
        "ACOUSTID_FINGERPRINT",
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
    let mut custom_keys: BTreeSet<String> = BTreeSet::new();
    for (k, vals) in tags.iter() {
        if HANDLED_KEYS.contains(&k) {
            continue;
        }
        if let Some(ik) = ItemKey::from_key(tag_type, k)
            .or_else(|| ItemKey::from_key(TagType::VorbisComments, k))
        {
            tag.remove_key(ik);
            for v in vals {
                tag.push(TagItem::new(ik, ItemValue::Text(v.clone())));
            }
        } else {
            custom_keys.insert(k.to_string());
        }
    }

    let prev_tag = tagged_file
        .remove(tag_type)
        .into_iter()
        .next()
        .ok_or("missing primary tag after update")?;
    let updated_tag = apply_custom_tags_to_concrete(prev_tag, tag_type, tags, &custom_keys);
    tagged_file.insert_tag(updated_tag);

    tagged_file.save_to_path(path, WriteOptions::default())?;
    Ok(())
}

fn apply_custom_tags_to_concrete(
    tag: Tag,
    tag_type: TagType,
    tags: &TagMap,
    custom_keys: &BTreeSet<String>,
) -> Tag {
    match tag_type {
        TagType::VorbisComments => {
            let mut vc = VorbisComments::from(tag);
            let stale: Vec<String> = vc
                .items()
                .filter_map(|(raw_k, _)| {
                    if ItemKey::from_key(TagType::VorbisComments, raw_k).is_some() {
                        return None;
                    }
                    let upper = raw_k.to_ascii_uppercase();
                    let canonical = canonical_identifier_key(&upper);
                    (custom_keys.contains(canonical.as_ref())
                        || tags.get_all(canonical.as_ref()).is_empty())
                    .then(|| raw_k.to_string())
                })
                .collect();
            for raw_k in stale {
                vc.remove(&raw_k).for_each(drop);
            }
            for k in custom_keys {
                for v in tags.get_all(k) {
                    vc.push(k.clone(), v.clone());
                }
            }
            Tag::from(vc)
        }
        TagType::Id3v2 => {
            let mut id3 = Id3v2Tag::from(tag);
            id3.retain(|frame| match frame {
                Frame::UserText(f)
                    if !f.description.is_empty()
                        && ItemKey::from_key(TagType::Id3v2, f.description.trim()).is_none() =>
                {
                    let upper = f.description.trim().to_ascii_uppercase();
                    let canonical = canonical_identifier_key(&upper);
                    // Remove if deleted from TagMap OR about to be replaced from `custom_keys`
                    !custom_keys.contains(canonical.as_ref())
                        && !tags.get_all(canonical.as_ref()).is_empty()
                }
                _ => true,
            });
            for k in custom_keys {
                let vals = tags.get_all(k);
                if !vals.is_empty() {
                    id3.insert(Frame::UserText(ExtendedTextFrame::new(
                        TextEncoding::UTF8,
                        k.clone(),
                        vals.join("\0"),
                    )));
                }
            }
            Tag::from(id3)
        }
        TagType::Mp4Ilst => {
            let mut ilst = Ilst::from(tag);
            ilst.retain(|atom| match atom.ident() {
                AtomIdent::Freeform { mean, name } => {
                    let full = format!("----:{mean}:{name}");
                    if ItemKey::from_key(TagType::Mp4Ilst, &full).is_some() {
                        return true;
                    }
                    let raw = if mean.eq_ignore_ascii_case("com.apple.iTunes") {
                        name.to_ascii_uppercase()
                    } else {
                        format!("{mean}:{name}").to_ascii_uppercase()
                    };
                    let canonical = canonical_identifier_key(&raw);
                    !custom_keys.contains(canonical.as_ref())
                        && !tags.get_all(canonical.as_ref()).is_empty()
                }
                _ => true,
            });
            for k in custom_keys {
                let vals = tags.get_all(k);
                if let Some((first, rest)) = vals.split_first() {
                    let mut atom = Atom::new(
                        AtomIdent::Freeform {
                            mean: std::borrow::Cow::Borrowed("com.apple.iTunes"),
                            name: std::borrow::Cow::Owned(k.clone()),
                        },
                        AtomData::UTF8(first.clone()),
                    );
                    for v in rest {
                        atom.push_data(AtomData::UTF8(v.clone()));
                    }
                    ilst.insert(atom);
                }
            }
            Tag::from(ilst)
        }
        TagType::Ape => {
            let mut ape = lofty::ape::ApeTag::from(tag);
            let stale: Vec<String> = (&ape)
                .into_iter()
                .filter_map(|item| {
                    let raw_k = item.key();
                    if ItemKey::from_key(TagType::Ape, raw_k).is_some() {
                        return None;
                    }
                    let upper = raw_k.to_ascii_uppercase();
                    let canonical = canonical_identifier_key(&upper);
                    (custom_keys.contains(canonical.as_ref())
                        || tags.get_all(canonical.as_ref()).is_empty())
                    .then(|| raw_k.to_string())
                })
                .collect();
            for raw_k in stale {
                ape.remove(&raw_k);
            }
            for k in custom_keys {
                let vals = tags.get_all(k);
                if !vals.is_empty()
                    && let Ok(item) =
                        lofty::ape::ApeItem::new(k.clone(), ItemValue::Text(vals.join("\0")))
                {
                    ape.insert(item);
                }
            }
            Tag::from(ape)
        }
        _ => tag,
    }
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
        );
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
}

