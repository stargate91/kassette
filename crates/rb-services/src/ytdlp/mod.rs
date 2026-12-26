mod cache;
mod parse;
mod runner;

pub use cache::{cache_dir_stats, clear_ytdlp_cache, evict_cache_if_needed, find_cached_video_file};
pub use parse::{
    extract_youtube_video_id, is_youtube_url, parse_ytdlp_metadata_json, parse_ytdlp_stream_urls,
};
pub use runner::{
    cache_ytdlp_clip, cache_ytdlp_clip_with_progress, detect_ytdlp_js_runtime,
    fetch_thumbnail_bytes, fetch_ytdlp_metadata, resolve_ytdlp_binary, resolve_ytdlp_live_streams,
    resolve_ytdlp_streams, save_ytdlp_clip_to_folder, save_ytdlp_clip_to_folder_with_progress,
};

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Clips up to 15 minutes are cached locally for instant replay/seek and waveform support;
/// longer mixes/concerts or livestreams stream via `m3u8` HLS to avoid multi-hundred-MB waits.
pub const YTDLP_CACHE_MAX_DURATION_MS: u64 = 15 * 60 * 1000;
const DEFAULT_YTDLP_CACHE_LIMIT_MB: u64 = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", content = "mb", rename_all = "snake_case")]
pub enum YtdlpCacheLimit {
    Off,
    MaxMb(u64),
    Unlimited,
}

impl Default for YtdlpCacheLimit {
    fn default() -> Self {
        Self::MaxMb(DEFAULT_YTDLP_CACHE_LIMIT_MB)
    }
}

impl YtdlpCacheLimit {
    pub const PRESETS: [Self; 8] = [
        Self::Off,
        Self::MaxMb(512),
        Self::MaxMb(1024),
        Self::MaxMb(2048),
        Self::MaxMb(5120),
        Self::MaxMb(10240),
        Self::MaxMb(25600),
        Self::Unlimited,
    ];

    pub fn is_enabled(self) -> bool {
        !matches!(self, Self::Off | Self::MaxMb(0))
    }

    pub fn limit_bytes(self) -> Option<u64> {
        match self {
            Self::Off | Self::MaxMb(0) => Some(0),
            Self::MaxMb(mb) => Some(mb.saturating_mul(1024 * 1024)),
            Self::Unlimited => None,
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::Off | Self::MaxMb(0) => "0 MB (No Cache - Stream Only)".to_string(),
            Self::MaxMb(mb) if mb >= 1024 && mb % 1024 == 0 => format!("{} GB", mb / 1024),
            Self::MaxMb(mb) if mb >= 1024 => format!("{:.1} GB", mb as f64 / 1024.0),
            Self::MaxMb(mb) => format!("{mb} MB"),
            Self::Unlimited => "Unlimited (Keep Forever)".to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum YtdlpVideoQuality {
    Q1440p,
    Q1080p,
    #[default]
    Q720p,
    Q480p,
}

impl YtdlpVideoQuality {
    pub const ALL: [Self; 4] = [Self::Q1440p, Self::Q1080p, Self::Q720p, Self::Q480p];

    pub fn label(self) -> &'static str {
        match self {
            Self::Q1440p => "1440p (2K)",
            Self::Q1080p => "1080p (Full HD)",
            Self::Q720p => "720p (HD)",
            Self::Q480p => "480p (SD)",
        }
    }

    pub fn max_bounds(self) -> (u32, u32) {
        match self {
            Self::Q1440p => (2560, 1440),
            Self::Q1080p => (1920, 1080),
            Self::Q720p => (1280, 720),
            Self::Q480p => (854, 480),
        }
    }

    /// Selects the preferred resolution tier or falls back to the highest available below it
    /// (and finally any best format if none match).
    pub fn download_format_selector(self) -> String {
        let (w, h) = self.max_bounds();
        format!(
            "bv*[width<={w}][height<={h}][vcodec!*=av01]+ba/b[height<={h}]/bv*[vcodec!*=av01]+ba/b"
        )
    }

    /// HLS `m3u8` format selector targeting the preferred resolution with clean fallback.
    pub fn stream_format_selector(self) -> String {
        let (w, h) = self.max_bounds();
        format!(
            "bv*[width<={w}][height<={h}][vcodec!*=av01][protocol*=m3u8]+ba[protocol*=m3u8]/b[height<={h}][protocol*=m3u8]"
        )
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct YtdlpConfig {
    pub ytdlp_path: String,
    pub preferred_quality: YtdlpVideoQuality,
    pub keep_clips_forever: bool,
    pub cookies_from_browser: String,
    pub download_dir: String,
    pub cache_dir: String,
    pub cache_limit: YtdlpCacheLimit,
}

impl YtdlpConfig {
    pub fn effective_cache_limit(&self) -> YtdlpCacheLimit {
        if self.keep_clips_forever && self.cache_limit == YtdlpCacheLimit::default() {
            YtdlpCacheLimit::Unlimited
        } else {
            self.cache_limit
        }
    }

    pub fn set_cache_limit(&mut self, limit: YtdlpCacheLimit) {
        self.cache_limit = match limit {
            YtdlpCacheLimit::MaxMb(0) => YtdlpCacheLimit::Off,
            other => other,
        };
        self.keep_clips_forever = matches!(self.cache_limit, YtdlpCacheLimit::Unlimited);
    }

    pub fn effective_download_dir(&self) -> Option<PathBuf> {
        let trimmed = self.download_dir.trim();
        (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
    }

    pub fn effective_cache_dir(&self, default_cache_dir: &Path) -> PathBuf {
        let trimmed = self.cache_dir.trim();
        if trimmed.is_empty() {
            default_cache_dir.to_path_buf()
        } else {
            PathBuf::from(trimmed)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YtdlpTrackEntry {
    pub url: String,
    pub title: String,
    pub artist: String,
    pub duration_ms: u64,
    pub thumbnail_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YtdlpResolvedStreams {
    pub audio_url: String,
    pub video_url: Option<String>,
    pub is_cached_local: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_quality_selectors_target_preferred_bounds_with_fallbacks() {
        let q2k = YtdlpVideoQuality::Q1440p.download_format_selector();
        assert!(q2k.contains("width<=2560"));
        assert!(q2k.contains("height<=1440"));
        let q480 = YtdlpVideoQuality::Q480p.stream_format_selector();
        assert!(q480.contains("width<=854"));
        assert!(q480.contains("protocol*=m3u8"));
    }

    #[test]
    fn cache_limit_off_and_custom_dirs_behave_consistently() {
        let mut cfg = YtdlpConfig::default();
        assert!(cfg.effective_cache_limit().is_enabled());
        cfg.set_cache_limit(YtdlpCacheLimit::Off);
        assert!(!cfg.effective_cache_limit().is_enabled());
        assert_eq!(cfg.effective_cache_limit().limit_bytes(), Some(0));

        cfg.set_cache_limit(YtdlpCacheLimit::Unlimited);
        assert!(cfg.keep_clips_forever);
        assert_eq!(cfg.effective_cache_limit().limit_bytes(), None);

        let fallback = Path::new("/default/yt_cache");
        assert_eq!(cfg.effective_cache_dir(fallback), fallback);
        cfg.cache_dir = "D:\\Cache\\YT".to_string();
        assert_eq!(cfg.effective_cache_dir(fallback), Path::new("D:\\Cache\\YT"));
        assert!(cfg.effective_download_dir().is_none());
        cfg.download_dir = "D:\\Downloads".to_string();
        assert_eq!(
            cfg.effective_download_dir().as_deref(),
            Some(Path::new("D:\\Downloads"))
        );
    }
}

