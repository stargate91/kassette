mod parse;
mod runner;

pub use parse::{
    extract_youtube_video_id, is_youtube_url, parse_ytdlp_metadata_json, parse_ytdlp_stream_urls,
};
pub use runner::{
    detect_ytdlp_js_runtime, fetch_thumbnail_bytes, fetch_ytdlp_metadata, resolve_ytdlp_binary,
    resolve_ytdlp_streams, save_ytdlp_clip_to_folder, save_ytdlp_clip_to_folder_cancellable,
    save_ytdlp_clip_to_folder_with_progress,
};

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum YtdlpMediaMode {
    #[default]
    VideoAndAudio,
    AudioOnly,
}

impl YtdlpMediaMode {
    pub const ALL: [Self; 2] = [Self::VideoAndAudio, Self::AudioOnly];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum YtdlpAudioFormat {
    #[default]
    Mp3,
    Opus,
    M4a,
    Flac,
    Wav,
}

impl YtdlpAudioFormat {
    pub const ALL: [Self; 5] = [Self::Mp3, Self::Opus, Self::M4a, Self::Flac, Self::Wav];

    pub fn ext(self) -> &'static str {
        match self {
            Self::Mp3 => "mp3",
            Self::Opus => "opus",
            Self::M4a => "m4a",
            Self::Flac => "flac",
            Self::Wav => "wav",
        }
    }

    pub fn ytdlp_audio_format(self) -> &'static str {
        self.ext()
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Mp3 => "MP3 (.mp3)",
            Self::Opus => "Opus (.opus)",
            Self::M4a => "M4A / AAC (.m4a)",
            Self::Flac => "FLAC (.flac)",
            Self::Wav => "WAV (.wav)",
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
    pub media_mode: YtdlpMediaMode,
    pub audio_format: YtdlpAudioFormat,
    pub preferred_quality: YtdlpVideoQuality,
    pub cookies_from_browser: String,
    pub download_dir: String,
}

impl YtdlpConfig {
    pub fn effective_media_mode(&self, mpv_available: bool) -> YtdlpMediaMode {
        if mpv_available {
            self.media_mode
        } else {
            YtdlpMediaMode::AudioOnly
        }
    }

    pub fn effective_download_dir(&self) -> Option<PathBuf> {
        let trimmed = self.download_dir.trim();
        (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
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
    fn effective_media_mode_disables_video_when_mpv_missing_and_formats_expose_extensions() {
        let mut cfg = YtdlpConfig::default();
        assert_eq!(cfg.effective_media_mode(true), YtdlpMediaMode::VideoAndAudio);
        assert_eq!(cfg.effective_media_mode(false), YtdlpMediaMode::AudioOnly);

        cfg.media_mode = YtdlpMediaMode::AudioOnly;
        assert_eq!(cfg.effective_media_mode(true), YtdlpMediaMode::AudioOnly);
        assert_eq!(YtdlpAudioFormat::default(), YtdlpAudioFormat::Mp3);
        assert_eq!(YtdlpAudioFormat::Mp3.ext(), "mp3");
        assert_eq!(YtdlpAudioFormat::Opus.ext(), "opus");
        assert_eq!(YtdlpAudioFormat::M4a.ext(), "m4a");
        assert_eq!(YtdlpAudioFormat::Flac.ext(), "flac");
        assert_eq!(YtdlpAudioFormat::Wav.ext(), "wav");

        assert!(cfg.effective_download_dir().is_none());
        cfg.download_dir = "D:\\Downloads".to_string();
        assert_eq!(
            cfg.effective_download_dir().as_deref(),
            Some(std::path::Path::new("D:\\Downloads"))
        );
    }
}
