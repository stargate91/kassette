use crate::image_header::detect_image_mime;
use std::path::Path;

/// Extracts a poster JPEG frame from a video file using `ffmpeg`.
pub fn extract_video_poster_frame(path: &Path) -> Option<Vec<u8>> {
    let ffmpeg_bin = match rb_core::tools::resolve_tool_binary_checked("ffmpeg", None) {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!(
                "Cannot extract video poster frame for '{}': {e}",
                path.display()
            );
            return None;
        }
    };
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

