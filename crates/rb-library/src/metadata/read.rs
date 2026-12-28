use super::is_video_file;
use super::keys::{canonical_identifier_key, item_key_to_field_name, item_value_as_str};
use crate::now_unix_secs;
use lofty::file::AudioFile;
use lofty::id3::v2::{Frame, Id3v2Tag};
use lofty::mp4::{AtomData, AtomIdent, Ilst};
use lofty::ogg::tag::VorbisComments;
use lofty::prelude::{Accessor, ItemKey, TaggedFileExt};
use lofty::tag::{Tag, TagType};
use rb_core::{AudioProperties, ReplayGainInfo, TagMap, Track, TrackId};
use std::path::Path;
use std::time::UNIX_EPOCH;

/// Reads metadata and audio stream properties from a file using `lofty`.
pub fn read_track_metadata(path: &Path) -> Result<Track, Box<dyn std::error::Error + Send + Sync>> {
    let meta = std::fs::metadata(path)
        .map_err(|e| format!("failed to stat {}: {e}", path.display()))?;
    let file_size = meta.len();
    let modified_unix_secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    // Skip reading embedded cover art during library/folder scanning so multi-MB artwork
    // payloads aren't allocated and immediately discarded for every track.
    let probe = lofty::probe::Probe::open(path)
        .map_err(|e| format!("failed to open {}: {e}", path.display()))?;
    let tagged_file = match probe
        .options(lofty::config::ParseOptions::new().read_cover_art(false))
        .read()
    {
        Ok(tf) => tf,
        Err(err) if is_video_file(path) && file_size > 0 => {
            return probe_video_track_with_ffprobe(path, file_size, modified_unix_secs)
                .map_err(|probe_err| format!("failed to read {}: {err}; {probe_err}", path.display()).into());
        }
        Err(err) => return Err(format!("failed to read tags from {}: {err}", path.display()).into()),
    };
    let props = tagged_file.properties();
    let sample_rate = match props.sample_rate() {
        Some(sr) if sr > 0 => sr,
        other => {
            return Err(format!(
                "missing or zero audio sample rate ({other:?}) in {}",
                path.display()
            )
            .into());
        }
    };
    let channels = match props.channels() {
        Some(ch) if ch > 0 => ch as u16,
        other => {
            return Err(format!(
                "missing or zero audio channels ({other:?}) in {}",
                path.display()
            )
            .into());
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
        rating: tags
            .get_first("RATING")
            .and_then(rb_core::model::parse_rating_tag),
        tags,
        play_count: 0,
        in_library: false,
    })
}

fn probe_video_track_with_ffprobe(
    path: &Path,
    file_size: u64,
    modified_unix_secs: i64,
) -> Result<Track, String> {
    let ffprobe_bin = rb_core::tools::resolve_tool_binary_checked("ffprobe", None)?;
    let mut cmd = std::process::Command::new(&ffprobe_bin);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd
        .args([
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=codec_name,sample_rate,channels,duration:format=duration",
            "-of",
            "default=noprint_wrappers=1",
        ])
        .arg(path)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("failed to spawn ffprobe: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("ffprobe failed: {}", stderr.trim()));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut sample_rate = 0_u32;
    let mut channels = 0_u16;
    let mut duration_ms = 0_u64;
    let mut codec_name: Option<String> = None;
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("sample_rate=") {
            if let Ok(sr) = v.trim().parse::<u32>() {
                sample_rate = sr;
            }
        } else if let Some(v) = line.strip_prefix("channels=") {
            if let Ok(ch) = v.trim().parse::<u16>() {
                channels = ch;
            }
        } else if let Some(v) = line.strip_prefix("duration=") {
            if let Ok(secs) = v.trim().parse::<f64>()
                && secs.is_finite()
                && secs > 0.0
            {
                duration_ms = (secs * 1000.0).round() as u64;
            }
        } else if let Some(v) = line.strip_prefix("codec_name=") {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                codec_name = Some(trimmed.to_ascii_uppercase());
            }
        }
    }
    if sample_rate == 0 || channels == 0 {
        return Err(format!(
            "ffprobe reported missing/zero audio stream (rate={sample_rate}, ch={channels})"
        ));
    }
    let mut tags = TagMap::new();
    let title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Video Clip")
        .to_string();
    tags.set_single("TITLE", title);
    let codec = codec_name.unwrap_or_else(|| {
        path.extension()
            .and_then(|e| e.to_str())
            .unwrap_or("VIDEO")
            .to_ascii_uppercase()
    });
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
            bit_depth: None,
            bitrate_kbps: None,
            duration_ms,
            codec,
        },
        replay_gain: ReplayGainInfo::default(),
        tags,
        rating: None,
        play_count: 0,
        in_library: false,
    })
}

/// Reads the complete `TagMap` (including format-specific custom fields) from an audio file without loading artwork or audio properties.
pub fn read_file_tag_map(
    path: &Path,
) -> Result<TagMap, Box<dyn std::error::Error + Send + Sync>> {
    let tagged_file = lofty::probe::Probe::open(path)
        .map_err(|e| format!("failed to open {}: {e}", path.display()))?
        .options(
            lofty::config::ParseOptions::new()
                .read_cover_art(false)
                .read_properties(false),
        )
        .read()
        .map_err(|e| format!("failed to read tags from {}: {e}", path.display()))?;
    let mut tags = TagMap::new();
    let mut rg = ReplayGainInfo::default();
    if let Some(tag) = tagged_file.primary_tag().or_else(|| tagged_file.first_tag()) {
        extract_tags_from_lofty_tag(tag, &mut tags, &mut rg);
    }
    Ok(tags)
}

fn record_rg_and_tag(tags: &mut TagMap, rg: &mut ReplayGainInfo, field: &str, val: &str) {
    let trimmed = val.trim();
    match field {
        "REPLAYGAIN_TRACK_GAIN" => {
            rg.track_gain_db = parse_rg_db(val);
            if rg.track_gain_db.is_none() && !trimmed.is_empty() {
                tracing::debug!("Failed to parse ReplayGain tag {field}={val:?}");
            }
        }
        "REPLAYGAIN_TRACK_PEAK" => {
            rg.track_peak = trimmed.parse::<f32>().ok();
            if rg.track_peak.is_none() && !trimmed.is_empty() {
                tracing::debug!("Failed to parse ReplayGain tag {field}={val:?}");
            }
        }
        "REPLAYGAIN_ALBUM_GAIN" => {
            rg.album_gain_db = parse_rg_db(val);
            if rg.album_gain_db.is_none() && !trimmed.is_empty() {
                tracing::debug!("Failed to parse ReplayGain tag {field}={val:?}");
            }
        }
        "REPLAYGAIN_ALBUM_PEAK" => {
            rg.album_peak = trimmed.parse::<f32>().ok();
            if rg.album_peak.is_none() && !trimmed.is_empty() {
                tracing::debug!("Failed to parse ReplayGain tag {field}={val:?}");
            }
        }
        _ => {}
    }
    tags.add_multi(field, val);
}

pub(super) fn extract_tags_from_lofty_tag(tag: &Tag, tags: &mut TagMap, rg: &mut ReplayGainInfo) {
    for item in tag.items() {
        if let Some(val) = item_value_as_str(item.value()) {
            if item.key() == ItemKey::Popularimeter {
                if let Some(stars) = rb_core::model::parse_rating_tag(val) {
                    tags.set_single("RATING", stars.to_string());
                }
                continue;
            }
            let key_cow = item_key_to_field_name(item.key());
            record_rg_and_tag(tags, rg, key_cow.as_ref(), val);
        }
    }

    if tag.has_format_specific_items() {
        extract_companion_items(tag, tags, rg);
    }

    if tags.get_all("RATING").is_empty()
        && let Some(popm) = tag.ratings().next()
    {
        tags.set_single("RATING", u8::from(popm.rating).to_string());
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
                    Frame::Popularimeter(f) => {
                        if tags.get_all("RATING").is_empty()
                            && let Some(stars) = rb_core::model::popm_byte_to_stars(f.rating)
                        {
                            tags.set_single("RATING", stars.to_string());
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

