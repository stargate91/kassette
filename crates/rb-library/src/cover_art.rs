use lofty::config::WriteOptions;
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::tag::Tag;
use std::path::Path;

/// Logical embedded artwork slots matching foobar2000 Properties -> Artwork.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PictureSlot {
    FrontCover,
    BackCover,
    Artist,
    Disc,
    Icon,
}

impl PictureSlot {
    pub const ALL: [Self; 5] = [
        Self::FrontCover,
        Self::BackCover,
        Self::Artist,
        Self::Disc,
        Self::Icon,
    ];

    pub fn matching_types(self) -> &'static [PictureType] {
        match self {
            Self::FrontCover => &[PictureType::CoverFront],
            Self::BackCover => &[PictureType::CoverBack],
            Self::Artist => &[
                PictureType::Artist,
                PictureType::Band,
                PictureType::LeadArtist,
                PictureType::DuringPerformance,
            ],
            Self::Disc => &[PictureType::Media],
            Self::Icon => &[PictureType::Icon, PictureType::OtherIcon],
        }
    }

    pub fn write_type(self) -> PictureType {
        match self {
            Self::FrontCover => PictureType::CoverFront,
            Self::BackCover => PictureType::CoverBack,
            Self::Artist => PictureType::Artist,
            Self::Disc => PictureType::Media,
            Self::Icon => PictureType::OtherIcon,
        }
    }

    pub fn default_export_filename(self) -> &'static str {
        match self {
            Self::FrontCover => "cover.jpg",
            Self::BackCover => "back.jpg",
            Self::Artist => "artist.jpg",
            Self::Disc => "disc.png",
            Self::Icon => "icon.png",
        }
    }
}

pub struct ExtractedSlotPicture {
    pub slot: PictureSlot,
    pub bytes: Vec<u8>,
    pub mime_label: String,
    pub is_embedded: bool,
}

fn format_mime_label(mime: Option<&MimeType>, bytes: &[u8]) -> String {
    if let Some(m) = mime {
        return match m {
            MimeType::Jpeg => "JPEG".into(),
            MimeType::Png => "PNG".into(),
            MimeType::Gif => "GIF".into(),
            MimeType::Bmp => "BMP".into(),
            MimeType::Tiff => "TIFF".into(),
            MimeType::Unknown(s) => s
                .strip_prefix("image/")
                .unwrap_or(s)
                .to_ascii_uppercase(),
            _ => "IMAGE".into(),
        };
    }
    match detect_image_mime(bytes) {
        Some(MimeType::Jpeg) => "JPEG".into(),
        Some(MimeType::Png) => "PNG".into(),
        Some(MimeType::Gif) => "GIF".into(),
        Some(MimeType::Unknown(s)) => s.strip_prefix("image/").unwrap_or(&s).to_ascii_uppercase(),
        _ => "IMAGE".into(),
    }
}

fn extract_embedded_picture(
    path: &Path,
    predicate: impl Fn(&Picture) -> bool,
) -> Option<Vec<u8>> {
    match lofty::probe::Probe::open(path) {
        Ok(probe) => match probe
            .options(lofty::config::ParseOptions::new().read_properties(false))
            .read()
        {
            Ok(tagged_file) => {
                if let Some(tag) = tagged_file.primary_tag().or_else(|| tagged_file.first_tag())
                    && let Some(pic) = tag.pictures().iter().find(|p| predicate(p))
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
    None
}

const COMPANION_COVER_CANDIDATES: &[&str] = &[
    "cover.jpg",
    "cover.jpeg",
    "cover.png",
    "folder.jpg",
    "folder.jpeg",
    "folder.png",
    "front.jpg",
    "front.png",
    #[cfg(not(target_os = "windows"))]
    "Cover.jpg",
    #[cfg(not(target_os = "windows"))]
    "Folder.jpg",
];

fn extract_companion_or_poster_front(path: &Path) -> Option<Vec<u8>> {
    if let Some(dir) = path.parent() {
        for candidate in COMPANION_COVER_CANDIDATES {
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
    }

    if crate::metadata::is_video_file(path) {
        return extract_video_poster_frame(path);
    }
    None
}

/// Extracts all matching picture slots in a single tag probe (plus companion cover fallback for `FrontCover`).
pub fn extract_pictures_for_slots(path: &Path) -> Vec<ExtractedSlotPicture> {
    let mut found = Vec::new();
    match lofty::probe::Probe::open(path) {
        Ok(probe) => match probe
            .options(lofty::config::ParseOptions::new().read_properties(false))
            .read()
        {
            Ok(tagged_file) => {
                if let Some(tag) = tagged_file.primary_tag().or_else(|| tagged_file.first_tag()) {
                    let pics = tag.pictures();
                    for slot in PictureSlot::ALL {
                        let types = slot.matching_types();
                        if let Some(pic) = pics.iter().find(|p| types.contains(&p.pic_type())) {
                            let bytes = pic.data().to_vec();
                            let mime_label = format_mime_label(pic.mime_type(), &bytes);
                            found.push(ExtractedSlotPicture {
                                slot,
                                bytes,
                                mime_label,
                                is_embedded: true,
                            });
                        }
                    }
                }
            }
            Err(e) => {
                tracing::debug!("Artwork slots probe read failed for {}: {e}", path.display());
            }
        },
        Err(e) => {
            tracing::debug!("Artwork slots probe open failed for {}: {e}", path.display());
        }
    }

    if !found.iter().any(|e| e.slot == PictureSlot::FrontCover)
        && let Some(bytes) = extract_companion_or_poster_front(path)
    {
        let mime_label = format_mime_label(None, &bytes);
        found.push(ExtractedSlotPicture {
            slot: PictureSlot::FrontCover,
            bytes,
            mime_label,
            is_embedded: false,
        });
    }
    found
}

/// Extracts embedded artist/performer picture bytes via `lofty`.
pub fn extract_embedded_artist_art(path: &Path) -> Option<Vec<u8>> {
    let types = PictureSlot::Artist.matching_types();
    extract_embedded_picture(path, |pic| types.contains(&pic.pic_type()))
}

/// Extracts embedded cover art bytes via `lofty`, falling back to common cover image files
/// in the track folder and finally an extracted poster frame for video containers.
pub fn extract_album_art(path: &Path) -> Option<Vec<u8>> {
    if let Some(bytes) = extract_embedded_picture(path, |_| true) {
        return Some(bytes);
    }
    extract_companion_or_poster_front(path)
}

/// Extracts picture bytes for a specific artwork slot.
pub fn extract_picture_slot(path: &Path, slot: PictureSlot) -> Option<Vec<u8>> {
    let types = slot.matching_types();
    if let Some(bytes) = extract_embedded_picture(path, |p| types.contains(&p.pic_type())) {
        return Some(bytes);
    }
    if slot == PictureSlot::FrontCover {
        return extract_album_art(path);
    }
    None
}

/// Extracts a poster JPEG frame from a video file using `ffmpeg`.
pub fn extract_video_poster_frame(path: &Path) -> Option<Vec<u8>> {
    let ffmpeg_bin = rb_core::tools::resolve_tool_binary("ffmpeg", None);
    let mut cmd = std::process::Command::new(&ffmpeg_bin);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = match cmd
        .args(["-v", "error", "-ss", "2", "-i"])
        .arg(path)
        .args([
            "-frames:v",
            "1",
            "-vf",
            "scale='min(720,iw)':-2",
            "-f",
            "image2pipe",
            "-vcodec",
            "mjpeg",
            "pipe:1",
        ])
        .stdin(std::process::Stdio::null())
        .output()
    {
        Ok(out) => out,
        Err(e) => {
            tracing::warn!(
                "Failed to spawn ffmpeg ({}) for video poster frame '{}': {e}",
                ffmpeg_bin.display(),
                path.display()
            );
            return None;
        }
    };
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        tracing::warn!(
            "ffmpeg poster extraction failed for '{}' (exit {:?}): {}",
            path.display(),
            out.status.code(),
            stderr.trim()
        );
        return None;
    }
    if detect_image_mime(&out.stdout).is_some() {
        Some(out.stdout)
    } else {
        tracing::warn!(
            "ffmpeg poster extraction produced empty or non-image output for '{}'",
            path.display()
        );
        None
    }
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

/// Embeds image bytes into a specific artwork slot of an audio file's primary tag via `lofty`.
pub fn embed_picture_slot(
    path: &Path,
    slot: PictureSlot,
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
    for &pt in slot.matching_types() {
        tag.remove_picture_type(pt);
    }
    let pic = Picture::unchecked(image_bytes.to_vec())
        .pic_type(slot.write_type())
        .mime_type(mime)
        .build();
    tag.push_picture(pic);
    tagged_file.save_to_path(path, WriteOptions::default())?;
    Ok(())
}

/// Removes all embedded pictures matching `slot` from an audio file's tags.
pub fn remove_picture_slot(
    path: &Path,
    slot: PictureSlot,
) -> Result<bool, Box<dyn std::error::Error + Send + Sync>> {
    let mut tagged_file = lofty::read_from_path(path)?;
    let types = slot.matching_types();
    let tag_types: Vec<_> = tagged_file
        .tags()
        .iter()
        .filter(|t| t.pictures().iter().any(|p| types.contains(&p.pic_type())))
        .map(|t| t.tag_type())
        .collect();
    if tag_types.is_empty() {
        return Ok(false);
    }
    for tt in tag_types {
        if let Some(tag) = tagged_file.tag_mut(tt) {
            for &pt in types {
                tag.remove_picture_type(pt);
            }
        }
    }
    tagged_file.save_to_path(path, WriteOptions::default())?;
    Ok(true)
}

/// Removes companion front-cover image files (e.g. `cover.jpg`, `folder.jpg`) in `path`'s folder.
pub fn remove_companion_front_cover(path: &Path) -> std::io::Result<bool> {
    if crate::metadata::is_video_file(path) {
        return Ok(false);
    }
    let Some(dir) = path.parent() else {
        return Ok(false);
    };
    let mut removed = false;
    for candidate in COMPANION_COVER_CANDIDATES {
        let p = dir.join(candidate);
        if p.is_file() {
            std::fs::remove_file(&p)?;
            removed = true;
        }
    }
    Ok(removed)
}

/// Embeds front-cover artwork bytes directly into an audio file's primary tag via `lofty`.
pub fn embed_album_art(
    path: &Path,
    image_bytes: &[u8],
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    embed_picture_slot(path, PictureSlot::FrontCover, image_bytes)
}

/// Extracts artwork for a specific slot from an audio file and writes it to `dest`.
pub fn export_picture_slot(
    src_audio: &Path,
    slot: PictureSlot,
    dest: &Path,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let bytes = extract_picture_slot(src_audio, slot)
        .ok_or("no embedded or companion artwork found for this slot")?;
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(dest, bytes)?;
    Ok(())
}

/// Extracts front-cover artwork from an audio file and writes it to `dest`.
pub fn export_album_art(
    src_audio: &Path,
    dest: &Path,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    export_picture_slot(src_audio, PictureSlot::FrontCover, dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_image_mime_recognizes_png_jpeg_and_rejects_garbage() {
        assert_eq!(detect_image_mime(b"\x89PNG\r\n\x1a\nxxxx"), Some(MimeType::Png));
        assert_eq!(detect_image_mime(&[0xFF, 0xD8, 0xFF, 0xE0]), Some(MimeType::Jpeg));
        assert_eq!(detect_image_mime(b"not an image"), None);
    }

    #[test]
    fn picture_slots_cover_all_five_distinct_types() {
        assert_eq!(PictureSlot::ALL.len(), 5);
        for slot in PictureSlot::ALL {
            assert!(slot.matching_types().contains(&slot.write_type()));
        }
    }

    #[test]
    fn remove_companion_front_cover_deletes_folder_cover_file() {
        let tmp = std::env::temp_dir().join(format!(
            "rb_cover_rm_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        let audio = tmp.join("01.flac");
        let folder_jpg = tmp.join("folder.jpg");
        std::fs::write(&audio, b"").unwrap();
        std::fs::write(&folder_jpg, &[0xFF, 0xD8, 0xFF, 0xE0]).unwrap();
        assert!(folder_jpg.is_file());
        assert!(remove_companion_front_cover(&audio).unwrap());
        assert!(!folder_jpg.exists());
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
