use lofty::config::WriteOptions;
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::tag::Tag;
use std::path::Path;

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

/// Extracts embedded artist/performer picture bytes via `lofty`.
pub fn extract_embedded_artist_art(path: &Path) -> Option<Vec<u8>> {
    extract_embedded_picture(path, |pic| {
        matches!(
            pic.pic_type(),
            PictureType::Artist | PictureType::Band | PictureType::LeadArtist | PictureType::DuringPerformance
        )
    })
}

/// Extracts embedded cover art bytes via `lofty`, falling back to common cover image files
/// in the track folder and finally an extracted poster frame for video containers.
pub fn extract_album_art(path: &Path) -> Option<Vec<u8>> {
    if let Some(bytes) = extract_embedded_picture(path, |_| true) {
        return Some(bytes);
    }

    if let Some(dir) = path.parent() {
        const CANDIDATES: &[&str] = &[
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
        for candidate in CANDIDATES {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_image_mime_recognizes_png_jpeg_and_rejects_garbage() {
        assert_eq!(detect_image_mime(b"\x89PNG\r\n\x1a\nxxxx"), Some(MimeType::Png));
        assert_eq!(detect_image_mime(&[0xFF, 0xD8, 0xFF, 0xE0]), Some(MimeType::Jpeg));
        assert_eq!(detect_image_mime(b"not an image"), None);
    }
}

