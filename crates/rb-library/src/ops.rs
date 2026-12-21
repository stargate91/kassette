use lofty::config::WriteOptions;
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::prelude::{Accessor, ItemKey};
use lofty::tag::{ItemValue, Tag, TagItem};
use rb_core::{TagMap, Track};
use rb_titlefmt::TitleFormat;
use std::path::{Path, PathBuf};

/// Extracts embedded cover art bytes via `lofty`, falling back to common cover image files in the track folder.
pub fn extract_album_art(path: &Path) -> Option<Vec<u8>> {
    match lofty::probe::Probe::open(path) {
        Ok(probe) => match probe
            .options(lofty::config::ParseOptions::new().read_properties(false))
            .read()
        {
            Ok(tagged_file) => {
                if let Some(tag) = tagged_file.primary_tag().or_else(|| tagged_file.first_tag())
                    && let Some(pic) = tag.pictures().first()
                {
                    return Some(pic.data().to_vec());
                }
            }
            Err(e) => {
                tracing::debug!("Cover probe read failed for {}: {e}", path.display());
            }
        },
        Err(e) => {
            tracing::debug!("Cover probe open failed for {}: {e}", path.display());
        }
    }

    let dir = path.parent()?;
    for candidate in [
        "cover.jpg",
        "cover.jpeg",
        "cover.png",
        "folder.jpg",
        "folder.jpeg",
        "folder.png",
        "front.jpg",
        "front.png",
        "Cover.jpg",
        "Folder.jpg",
    ] {
        let p = dir.join(candidate);
        if p.is_file() {
            match std::fs::read(&p) {
                Ok(bytes) => return Some(bytes),
                Err(e) => {
                    tracing::debug!("Failed to read companion cover {}: {e}", p.display());
                }
            }
        }
    }
    None
}

/// Detects common image MIME types from raw file header bytes.
pub fn detect_image_mime(bytes: &[u8]) -> Option<MimeType> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(MimeType::Png)
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(MimeType::Jpeg)
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(MimeType::Gif)
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(MimeType::Unknown("image/webp".to_string()))
    } else {
        None
    }
}

/// Embeds front-cover artwork bytes directly into an audio file's primary tag via `lofty`.
pub fn embed_album_art(
    path: &Path,
    image_bytes: &[u8],
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mime = detect_image_mime(image_bytes)
        .ok_or("unsupported cover image format (expected PNG, JPEG, GIF, or WebP)")?;
    let mut tagged_file = lofty::read_from_path(path)?;
    let primary_type = tagged_file.primary_tag_type();
    if tagged_file.primary_tag().is_none() {
        tagged_file.insert_tag(Tag::new(primary_type));
    }
    let tag = tagged_file
        .primary_tag_mut()
        .ok_or("failed to create primary tag")?;
    tag.remove_picture_type(PictureType::CoverFront);
    let pic = Picture::unchecked(image_bytes.to_vec())
        .pic_type(PictureType::CoverFront)
        .mime_type(mime)
        .build();
    tag.push_picture(pic);
    tagged_file.save_to_path(path, WriteOptions::default())?;
    Ok(())
}

/// Extracts cover artwork from an audio file and writes it to `dest`.
pub fn export_album_art(
    src_audio: &Path,
    dest: &Path,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let bytes = extract_album_art(src_audio)
        .ok_or("no embedded or companion cover art found for this track")?;
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(dest, bytes)?;
    Ok(())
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
            let name = k
                .map_key(lofty::tag::TagType::VorbisComments)
                .map(|s| s.to_ascii_uppercase())
                .unwrap_or_else(|| format!("{k:?}").to_ascii_uppercase());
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

/// Computes the target path for a File Operations rename/move using a compiled `TitleFormat` pattern.
pub fn preview_target_path(track: &Track, base_dir: &Path, pattern: &TitleFormat) -> PathBuf {
    let raw = pattern.evaluate(track);
    let mut out = base_dir.to_path_buf();
    for segment in raw.split(['/', '\\']) {
        let clean = sanitize_filename(segment);
        if !clean.is_empty() {
            out.push(clean);
        }
    }
    if let Some(ext) = track.path.extension().and_then(|e| e.to_str()) {
        out.set_extension(ext);
    }
    out
}

fn is_cross_device_error(err: &std::io::Error) -> bool {
    if err.kind() == std::io::ErrorKind::CrossesDevices {
        return true;
    }
    #[cfg(windows)]
    if err.raw_os_error() == Some(17) {
        return true;
    }
    #[cfg(unix)]
    if err.raw_os_error() == Some(18) {
        return true;
    }
    false
}

/// Renames or moves `track.path` to `dest_path` (creating parent directories if needed).
pub fn move_track_file(src: &Path, dest: &Path) -> std::io::Result<()> {
    if src == dest {
        return Ok(());
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match std::fs::rename(src, dest) {
        Ok(()) => Ok(()),
        Err(err) if is_cross_device_error(&err) => {
            // Fallback across filesystems: copy then remove; clean up copy if removal fails.
            std::fs::copy(src, dest)?;
            if let Err(rm_err) = std::fs::remove_file(src) {
                let _ = std::fs::remove_file(dest);
                return Err(rm_err);
            }
            Ok(())
        }
        Err(err) => Err(err),
    }
}

pub fn sanitize_filename(name: &str) -> String {
    name.trim()
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect::<String>()
        .trim_end_matches('.')
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rb_core::{AudioProperties, ReplayGainInfo, TrackId};

    #[test]
    fn preview_target_path_sanitizes_invalid_chars() {
        let mut tags = TagMap::new();
        tags.add("ARTIST", "AC/DC");
        tags.add("ALBUM", "Who Made Who?");
        tags.add("TRACKNUMBER", "1");
        tags.add("TITLE", "Who Made Who: Extended");
        let track = Track {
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
            tags,
            rating: None,
            play_count: 0,
            in_library: true,
        };
        let tf = TitleFormat::compile("%artist%/%album%/%tracknumber% - %title%").unwrap();
        let dest = preview_target_path(&track, Path::new("/out"), &tf);
        let s = dest.to_string_lossy();
        assert!(s.ends_with(".flac"));
        assert!(!s.contains('?'));
    }

    #[test]
    fn detect_image_mime_recognizes_png_jpeg_and_rejects_garbage() {
        assert_eq!(detect_image_mime(b"\x89PNG\r\n\x1a\nxxxx"), Some(MimeType::Png));
        assert_eq!(detect_image_mime(&[0xFF, 0xD8, 0xFF, 0xE0]), Some(MimeType::Jpeg));
        assert_eq!(detect_image_mime(b"not an image"), None);
    }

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
}

