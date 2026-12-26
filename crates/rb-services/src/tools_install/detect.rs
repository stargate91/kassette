use rb_core::tools::{
    find_existing_shared_library, find_existing_tool_binary, managed_tools_dir, platform_exe_name,
};
use std::path::{Path, PathBuf};

pub fn mpv_library_filenames() -> &'static [&'static str] {
    #[cfg(target_os = "windows")]
    {
        &["libmpv-2.dll", "mpv-2.dll"]
    }
    #[cfg(target_os = "macos")]
    {
        &["libmpv.2.dylib", "libmpv.dylib"]
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        &["libmpv.so.2", "libmpv.so"]
    }
}

#[derive(Debug, Clone)]
pub struct ExternalToolStatus {
    pub ffmpeg: Option<PathBuf>,
    pub ffprobe: Option<PathBuf>,
    pub ytdlp: Option<PathBuf>,
    pub mpv_lib: Option<PathBuf>,
    pub tools_dir: PathBuf,
}

impl ExternalToolStatus {
    pub fn has_ffmpeg_pair(&self) -> bool {
        self.ffmpeg.is_some() && self.ffprobe.is_some()
    }

    pub fn has_mpv(&self) -> bool {
        self.mpv_lib.is_some()
    }

    pub fn has_all_media_tools(&self) -> bool {
        self.has_ffmpeg_pair() && self.ytdlp.is_some() && self.has_mpv()
    }
}

pub fn detect_external_tools(
    ytdlp_configured: &str,
    fallback_tools_dir: &Path,
) -> ExternalToolStatus {
    let find_in_fallback = |name: &str| {
        let cand = fallback_tools_dir.join(platform_exe_name(name));
        cand.is_file().then_some(cand)
    };
    let ytdlp = if ytdlp_configured.trim().is_empty() {
        find_in_fallback("yt-dlp")
            .or_else(|| find_existing_tool_binary("yt-dlp", Some(ytdlp_configured)))
    } else {
        find_existing_tool_binary("yt-dlp", Some(ytdlp_configured))
    };
    let mpv_lib = mpv_library_filenames()
        .iter()
        .map(|n| fallback_tools_dir.join(n))
        .find(|p| p.is_file())
        .or_else(|| find_existing_shared_library(mpv_library_filenames()));
    ExternalToolStatus {
        ffmpeg: find_in_fallback("ffmpeg").or_else(|| find_existing_tool_binary("ffmpeg", None)),
        ffprobe: find_in_fallback("ffprobe")
            .or_else(|| find_existing_tool_binary("ffprobe", None)),
        ytdlp,
        mpv_lib,
        tools_dir: managed_tools_dir().unwrap_or_else(|| fallback_tools_dir.to_path_buf()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_external_tools_respects_fallback_tools_dir() {
        let status = detect_external_tools("", Path::new("/tmp/kassette_tools"));
        assert!(!status.tools_dir.as_os_str().is_empty());
    }
}

