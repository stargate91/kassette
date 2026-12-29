use super::flac_inplace::try_write_flac_tags_in_place;
use super::keys::{canonical_identifier_key, item_key_to_field_name};
use lofty::TextEncoding;
use lofty::config::{ParseOptions, WriteOptions};
use lofty::file::AudioFile;
use lofty::id3::v2::{ExtendedTextFrame, Frame, Id3v2Tag, PopularimeterFrame};
use lofty::mp4::{Atom, AtomData, AtomIdent, Ilst};
use lofty::ogg::tag::VorbisComments;
use lofty::prelude::{Accessor, ItemKey, TaggedFileExt};
use lofty::tag::{ItemValue, Tag, TagItem, TagType};
use rb_core::{TagMap, Track};
use std::collections::BTreeSet;
use std::path::Path;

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
    "RATING",
];

fn validate_numeric_tag(
    tags: &TagMap,
    field: &str,
    path: &Path,
) -> Result<Option<u32>, Box<dyn std::error::Error + Send + Sync>> {
    match tags
        .get_first(field)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => {
            let num = raw
                .split('/')
                .next()
                .and_then(|s| s.trim().parse::<u32>().ok())
                .ok_or_else(|| {
                    format!(
                        "Non-numeric {field} {raw:?} cannot be written cleanly to {}",
                        path.display()
                    )
                })?;
            Ok(Some(num))
        }
        None => Ok(None),
    }
}

pub(super) fn populate_lofty_tag(
    tag: &mut Tag,
    tags: &TagMap,
    parsed_track_num: Option<u32>,
    parsed_disc_num: Option<u32>,
) -> BTreeSet<String> {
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
            tag.push(TagItem::new(key, ItemValue::Text(v.to_string())));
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
    if let Some(t) = parsed_track_num {
        tag.set_track(t);
    } else {
        tag.remove_track();
    }
    if let Some(d) = parsed_disc_num {
        tag.set_disk(d);
    } else {
        tag.remove_disk();
    }

    set_multi_or_remove(tag, ItemKey::AlbumArtist, "ALBUM ARTIST");
    set_or_remove(tag, ItemKey::RecordingDate, "DATE");
    if tags.get_first("DATE").is_none() {
        tag.remove_key(ItemKey::Year);
    }
    set_multi_or_remove(tag, ItemKey::Composer, "COMPOSER");
    set_or_remove(tag, ItemKey::Comment, "COMMENT");
    set_or_remove(tag, ItemKey::Label, "PUBLISHER");
    set_multi_or_remove(tag, ItemKey::Conductor, "CONDUCTOR");
    set_or_remove(tag, ItemKey::Lyrics, "LYRICS");
    if tags.get_first("LYRICS").is_none() {
        tag.remove_key(ItemKey::UnsyncLyrics);
    }
    set_or_remove(tag, ItemKey::ReplayGainTrackGain, "REPLAYGAIN_TRACK_GAIN");
    set_or_remove(tag, ItemKey::ReplayGainTrackPeak, "REPLAYGAIN_TRACK_PEAK");
    set_or_remove(tag, ItemKey::ReplayGainAlbumGain, "REPLAYGAIN_ALBUM_GAIN");
    set_or_remove(tag, ItemKey::ReplayGainAlbumPeak, "REPLAYGAIN_ALBUM_PEAK");
    set_or_remove(tag, ItemKey::Bpm, "BPM");
    set_or_remove(tag, ItemKey::AcoustId, "ACOUSTID_ID");
    set_or_remove(tag, ItemKey::AcoustIdFingerprint, "ACOUSTID_FINGERPRINT");

    let tag_type = tag.tag_type();
    tag.remove_key(ItemKey::Popularimeter);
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
                tag.push(TagItem::new(ik, ItemValue::Text(v.to_string())));
            }
        } else {
            custom_keys.insert(k.to_string());
        }
    }
    custom_keys
}

/// Writes common metadata tags and ReplayGain tags back to the audio file on disk.
pub fn write_track_tags(
    path: &Path,
    tags: &TagMap,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // Validate integer capabilities before mutating any existing tag items.
    let parsed_track_num = validate_numeric_tag(tags, "TRACKNUMBER", path)?;
    let parsed_disc_num = validate_numeric_tag(tags, "DISCNUMBER", path)?;

    if try_write_flac_tags_in_place(path, tags, parsed_track_num, parsed_disc_num)? {
        return Ok(());
    }

    let parse_opts = ParseOptions::new().read_properties(false);
    let mut tagged_file = lofty::probe::Probe::open(path)
        .map_err(|e| {
            tracing::warn!("Failed to open tags for edit from {}: {e}", path.display());
            format!("failed to read {}: {e}", path.display())
        })?
        .options(parse_opts)
        .read()
        .map_err(|e| {
            tracing::warn!("Failed to read tags for edit from {}: {e}", path.display());
            format!("failed to read {}: {e}", path.display())
        })?;
    let primary_type = tagged_file.primary_tag_type();

    if tagged_file.primary_tag().is_none() {
        tagged_file.insert_tag(Tag::new(primary_type));
    }
    let tag = tagged_file
        .primary_tag_mut()
        .ok_or_else(|| format!("failed to create primary tag in {}", path.display()))?;
    let tag_type = tag.tag_type();
    let custom_keys = populate_lofty_tag(tag, tags, parsed_track_num, parsed_disc_num);

    let prev_tag = tagged_file
        .remove(tag_type)
        .into_iter()
        .next()
        .ok_or_else(|| format!("missing primary tag after update in {}", path.display()))?;
    let updated_tag = apply_custom_tags_to_concrete(prev_tag, tag_type, tags, &custom_keys)
        .map_err(|e| format!("cannot write tags to {}: {e}", path.display()))?;
    tagged_file.insert_tag(updated_tag);

    tagged_file
        .save_to_path(path, WriteOptions::new().parse_options(parse_opts))
        .map_err(|e| {
            tracing::warn!("Failed to save tags to {}: {e}", path.display());
            format!("failed to save {}: {e}", path.display())
        })?;
    Ok(())
}

pub(super) fn apply_vorbis_custom_tags(
    vc: &mut VorbisComments,
    tags: &TagMap,
    custom_keys: &BTreeSet<String>,
) {
    let rating_raw = tags
        .get_first("RATING")
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let stale: Vec<String> = vc
        .items()
        .filter_map(|(raw_k, _)| {
            if raw_k.eq_ignore_ascii_case("RATING")
                || raw_k
                    .get(..7)
                    .is_some_and(|p| p.eq_ignore_ascii_case("RATING:"))
            {
                return Some(raw_k.to_string());
            }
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
    if let Some(rv) = rating_raw {
        vc.push("RATING".to_string(), rv.to_string());
    }
    for k in custom_keys {
        for v in tags.get_all(k) {
            vc.push(k.clone(), v.to_string());
        }
    }
}

pub(super) fn apply_custom_tags_to_concrete(
    tag: Tag,
    tag_type: TagType,
    tags: &TagMap,
    custom_keys: &BTreeSet<String>,
) -> Result<Tag, String> {
    let rating_raw = tags
        .get_first("RATING")
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let rating_stars = rating_raw.and_then(rb_core::model::parse_rating_tag);

    match tag_type {
        TagType::VorbisComments => {
            let mut vc = VorbisComments::from(tag);
            apply_vorbis_custom_tags(&mut vc, tags, custom_keys);
            Ok(Tag::from(vc))
        }
        TagType::Id3v2 => {
            let mut id3 = Id3v2Tag::from(tag);
            let mut prev_popm_meta: Option<(String, u64)> = None;
            id3.retain(|frame| match frame {
                Frame::UserText(f) => {
                    let desc = f.description.trim();
                    if desc.eq_ignore_ascii_case("RATING") {
                        return false;
                    }
                    if !desc.is_empty() && ItemKey::from_key(TagType::Id3v2, desc).is_none() {
                        let upper = desc.to_ascii_uppercase();
                        let canonical = canonical_identifier_key(&upper);
                        !custom_keys.contains(canonical.as_ref())
                            && !tags.get_all(canonical.as_ref()).is_empty()
                    } else {
                        true
                    }
                }
                Frame::Popularimeter(p) => {
                    if prev_popm_meta.is_none() {
                        prev_popm_meta = Some((p.email.as_ref().to_owned(), p.counter));
                    }
                    false
                }
                _ => true,
            });
            if let Some(rv) = rating_raw {
                id3.insert(Frame::UserText(ExtendedTextFrame::new(
                    TextEncoding::UTF8,
                    "RATING",
                    rv.to_string(),
                )));
            }
            if let Some(stars) = rating_stars {
                let (email, counter) = prev_popm_meta.unwrap_or_default();
                let popm_byte = rb_core::model::stars_to_popm_byte(stars);
                id3.insert(Frame::Popularimeter(PopularimeterFrame::new(
                    email, popm_byte, counter,
                )));
            }
            for k in custom_keys {
                let vals = tags.get_all(k);
                if !vals.is_empty() {
                    id3.insert(Frame::UserText(ExtendedTextFrame::new(
                        TextEncoding::UTF8,
                        k.clone(),
                        TagMap::join_values(vals, "\0"),
                    )));
                }
            }
            Ok(Tag::from(id3))
        }
        TagType::Mp4Ilst => {
            let mut ilst = Ilst::from(tag);
            ilst.retain(|atom| match atom.ident() {
                AtomIdent::Freeform { mean, name } => {
                    if name.eq_ignore_ascii_case("RATING") {
                        return false;
                    }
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
            if let Some(rv) = rating_raw {
                ilst.insert(Atom::new(
                    AtomIdent::Freeform {
                        mean: std::borrow::Cow::Borrowed("com.apple.iTunes"),
                        name: std::borrow::Cow::Borrowed("RATING"),
                    },
                    AtomData::UTF8(rv.to_string()),
                ));
            }
            for k in custom_keys {
                let vals = tags.get_all(k);
                if let Some((first, rest)) = vals.split_first() {
                    let mut atom = Atom::new(
                        AtomIdent::Freeform {
                            mean: std::borrow::Cow::Borrowed("com.apple.iTunes"),
                            name: std::borrow::Cow::Owned(k.clone()),
                        },
                        AtomData::UTF8(first.to_string()),
                    );
                    for v in rest {
                        atom.push_data(AtomData::UTF8(v.to_string()));
                    }
                    ilst.insert(atom);
                }
            }
            Ok(Tag::from(ilst))
        }
        TagType::Ape => {
            let mut ape = lofty::ape::ApeTag::from(tag);
            let stale: Vec<String> = (&ape)
                .into_iter()
                .filter_map(|item| {
                    let raw_k = item.key();
                    if raw_k.eq_ignore_ascii_case("RATING") {
                        return Some(raw_k.to_string());
                    }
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
            if let Some(rv) = rating_raw {
                let item = lofty::ape::ApeItem::new(
                    "RATING".to_string(),
                    ItemValue::Text(rv.to_string()),
                )
                .map_err(|e| format!("Invalid APE RATING item ({rv:?}): {e}"))?;
                ape.insert(item);
            }
            for k in custom_keys {
                let vals = tags.get_all(k);
                if !vals.is_empty() {
                    let item = lofty::ape::ApeItem::new(
                        k.clone(),
                        ItemValue::Text(TagMap::join_values(vals, "\0")),
                    )
                    .map_err(|e| format!("Invalid APE item '{k}': {e}"))?;
                    ape.insert(item);
                }
            }
            Ok(Tag::from(ape))
        }
        other => {
            if rating_raw.is_some() || !custom_keys.is_empty() {
                return Err(format!(
                    "TagType {other:?} does not support concrete RATING or custom keys ({:?})",
                    custom_keys
                ));
            }
            Ok(tag)
        }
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

