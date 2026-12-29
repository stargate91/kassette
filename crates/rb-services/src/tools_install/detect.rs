use rb_core::tools::{
    ExternalToolsConfig, find_existing_shared_library, find_existing_tool_binary,
    managed_tools_dir, platform_exe_name,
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

    /// Returns `(need_ffmpeg, need_ytdlp, need_mpv)` for tools missing from both `tools_dir`
    /// and system `PATH` that Sonde can automatically download and install on this OS.
    pub fn auto_installable_missing(&self) -> (bool, bool, bool) {
        let need_ffmpeg =
            !self.has_ffmpeg_pair() && (cfg!(target_os = "windows") || cfg!(target_os = "linux"));
        let need_ytdlp = self.ytdlp.is_none();
        let need_mpv = !self.has_mpv() && cfg!(target_os = "windows");
        (need_ffmpeg, need_ytdlp, need_mpv)
    }
}

pub fn detect_external_tools(
    ytdlp_configured: &str,
    fallback_tools_dir: &Path,
) -> ExternalToolStatus {
    let cfg = ExternalToolsConfig {
        ytdlp_path: ytdlp_configured.to_string(),
        ..Default::default()
    };
    detect_external_tools_with_config(&cfg, fallback_tools_dir)
}

pub fn detect_external_tools_with_config(
    cfg: &ExternalToolsConfig,
    fallback_tools_dir: &Path,
) -> ExternalToolStatus {
    let configured_dir = {
        let t = cfg.tools_dir.trim();
        (!t.is_empty()).then(|| PathBuf::from(t))
    };
    let effective_dir = configured_dir
        .or_else(managed_tools_dir)
        .unwrap_or_else(|| fallback_tools_dir.to_path_buf());
    let find_in_dir = |name: &str| {
        let cand = effective_dir.join(platform_exe_name(name));
        cand.is_file().then_some(cand)
    };
    let resolve_bin = |name: &str, explicit: &str| {
        if explicit.trim().is_empty() {
            find_in_dir(name).or_else(|| find_existing_tool_binary(name, None))
        } else {
            find_existing_tool_binary(name, Some(explicit))
        }
    };
    let mpv_lib = if cfg.mpv_path.trim().is_empty() {
        mpv_library_filenames()
            .iter()
            .map(|n| effective_dir.join(n))
            .find(|p| p.is_file())
            .or_else(|| find_existing_shared_library(mpv_library_filenames()))
    } else {
        let p = PathBuf::from(cfg.mpv_path.trim());
        if p.is_file() {
            Some(p)
        } else {
            tracing::warn!(
                "Configured mpv library override does not exist on disk: {}",
                p.display()
            );
            None
        }
    };
    let status = ExternalToolStatus {
        ffmpeg: resolve_bin("ffmpeg", &cfg.ffmpeg_path),
        ffprobe: resolve_bin("ffprobe", &cfg.ffprobe_path),
        ytdlp: resolve_bin("yt-dlp", &cfg.ytdlp_path),
        mpv_lib,
        tools_dir: effective_dir,
    };
    tracing::debug!(
        "External tool detection (tools_dir={}): ffmpeg={:?}, ffprobe={:?}, ytdlp={:?}, mpv_lib={:?}",
        status.tools_dir.display(),
        status.ffmpeg,
        status.ffprobe,
        status.ytdlp,
        status.mpv_lib
    );
    status
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_external_tools_respects_fallback_tools_dir() {
        let status = detect_external_tools("", Path::new("/tmp/sonde_tools"));
        assert!(!status.tools_dir.as_os_str().is_empty());
    }

    #[test]
    fn auto_installable_missing_skips_tools_already_present() {
        let present = ExternalToolStatus {
            ffmpeg: Some(PathBuf::from("ffmpeg")),
            ffprobe: Some(PathBuf::from("ffprobe")),
            ytdlp: Some(PathBuf::from("yt-dlp")),
            mpv_lib: Some(PathBuf::from("libmpv-2.dll")),
            tools_dir: PathBuf::from("tools"),
        };
        assert_eq!(present.auto_installable_missing(), (false, false, false));

        let missing = ExternalToolStatus {
            ffmpeg: None,
            ffprobe: None,
            ytdlp: None,
            mpv_lib: None,
            tools_dir: PathBuf::from("tools"),
        };
        let (ff, yt, mpv) = missing.auto_installable_missing();
        assert!(yt);
        assert_eq!(ff, cfg!(target_os = "windows") || cfg!(target_os = "linux"));
        assert_eq!(mpv, cfg!(target_os = "windows"));
    }
}

