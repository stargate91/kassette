use crate::http::build_http_agent;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};
use tracing::{info, warn};

/// Clips up to 15 minutes are cached locally for instant replay/seek and waveform support;
/// longer mixes/concerts or livestreams stream via `m3u8` HLS to avoid multi-hundred-MB waits.
pub const YTDLP_CACHE_MAX_DURATION_MS: u64 = 15 * 60 * 1000;
const DEFAULT_YTDLP_CACHE_LIMIT_MB: u64 = 2048;
static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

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

#[derive(Deserialize)]
struct YtdlpJsonPayload {
    #[serde(default)]
    entries: Vec<YtdlpJsonEntry>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    webpage_url: Option<String>,
    #[serde(default)]
    original_url: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    channel: Option<String>,
    #[serde(default)]
    uploader: Option<String>,
    #[serde(default)]
    artist: Option<String>,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    thumbnail: Option<String>,
}

#[derive(Deserialize)]
struct YtdlpJsonEntry {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    webpage_url: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    channel: Option<String>,
    #[serde(default)]
    uploader: Option<String>,
    #[serde(default)]
    artist: Option<String>,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    thumbnail: Option<String>,
    #[serde(default)]
    thumbnails: Vec<YtdlpThumb>,
}

#[derive(Deserialize)]
struct YtdlpThumb {
    #[serde(default)]
    url: String,
}

/// Returns `true` if `raw` points to a YouTube / YouTube Music watch, short, or playlist URL.
pub fn is_youtube_url(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    let Some(rest) = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
    else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    matches!(
        host,
        "youtube.com"
            | "www.youtube.com"
            | "m.youtube.com"
            | "music.youtube.com"
            | "youtu.be"
    )
}

/// Resolves the `yt-dlp` binary path from configuration, managed tools dir, exe folder, or `PATH`.
pub fn resolve_ytdlp_binary(configured: &str) -> PathBuf {
    rb_core::tools::resolve_tool_binary("yt-dlp", Some(configured))
}

fn canonical_watch_url(id: Option<&str>, candidates: &[Option<&str>], fallback: &str) -> String {
    for c in candidates.iter().flatten() {
        let t = c.trim();
        if t.starts_with("http://") || t.starts_with("https://") {
            return t.to_string();
        }
    }
    if let Some(vid) = id.map(str::trim).filter(|s| !s.is_empty()) {
        return format!("https://www.youtube.com/watch?v={vid}");
    }
    fallback.to_string()
}

fn entry_from_parts(
    url: String,
    title: Option<String>,
    artist: Option<String>,
    channel: Option<String>,
    uploader: Option<String>,
    duration: Option<f64>,
    thumbnail_url: Option<String>,
) -> YtdlpTrackEntry {
    let clean_title = title
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s != "[Private video]" && s != "[Deleted video]")
        .unwrap_or_else(|| url.clone());
    let clean_artist = artist
        .or(channel)
        .or(uploader)
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let duration_ms = duration
        .filter(|d| d.is_finite() && *d > 0.0)
        .map(|d| (d * 1000.0).round() as u64)
        .unwrap_or(0);
    YtdlpTrackEntry {
        url,
        title: clean_title,
        artist: clean_artist,
        duration_ms,
        thumbnail_url: thumbnail_url.filter(|u| u.starts_with("http")),
    }
}

pub fn parse_ytdlp_metadata_json(
    json_body: &str,
    source_url: &str,
) -> Result<Vec<YtdlpTrackEntry>, String> {
    let payload: YtdlpJsonPayload =
        serde_json::from_str(json_body).map_err(|e| format!("Invalid yt-dlp JSON: {e}"))?;

    if !payload.entries.is_empty() {
        let mut out = Vec::with_capacity(payload.entries.len());
        for entry in payload.entries {
            let entry_title = entry.title.as_deref().unwrap_or("").trim();
            if entry_title == "[Private video]" || entry_title == "[Deleted video]" {
                continue;
            }
            let url = canonical_watch_url(
                entry.id.as_deref(),
                &[entry.webpage_url.as_deref(), entry.url.as_deref()],
                source_url,
            );
            let thumb = entry
                .thumbnail
                .or_else(|| entry.thumbnails.last().map(|t| t.url.clone()));
            out.push(entry_from_parts(
                url,
                entry.title,
                entry.artist,
                entry.channel,
                entry.uploader,
                entry.duration,
                thumb,
            ));
        }
        if out.is_empty() {
            return Err("No playable YouTube entries found in playlist".to_string());
        }
        return Ok(out);
    }

    let url = canonical_watch_url(
        payload.id.as_deref(),
        &[
            payload.webpage_url.as_deref(),
            payload.original_url.as_deref(),
            payload.url.as_deref(),
        ],
        source_url,
    );
    Ok(vec![entry_from_parts(
        url,
        payload.title,
        payload.artist,
        payload.channel,
        payload.uploader,
        payload.duration,
        payload.thumbnail,
    )])
}

/// Extracts a safe canonical YouTube video ID (`watch?v=`, `youtu.be/`, `shorts/`, `embed/`).
pub fn extract_youtube_video_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if !is_youtube_url(trimmed) {
        return None;
    }
    let after_scheme = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed);
    let (host, path_and_query) = after_scheme.split_once('/').unwrap_or((after_scheme, ""));
    let host_lower = host.to_ascii_lowercase();
    let candidate = if host_lower == "youtu.be" {
        path_and_query.split(['/', '?', '#']).next().unwrap_or("")
    } else if let Some(pos) = path_and_query.find("v=") {
        path_and_query[pos + 2..].split(['&', '#']).next().unwrap_or("")
    } else {
        let rest = path_and_query
            .strip_prefix("shorts/")
            .or_else(|| path_and_query.strip_prefix("embed/"))
            .or_else(|| path_and_query.strip_prefix("live/"))?;
        rest.split(['/', '?', '#']).next().unwrap_or("")
    };
    let clean = candidate.trim();
    if (6..=32).contains(&clean.len())
        && clean
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        Some(clean.to_string())
    } else {
        None
    }
}

/// Checks `cache_dir` for an already downloaded clip for `url` and refreshes its mtime for LRU.
pub fn find_cached_video_file(cache_dir: &Path, url: &str) -> Option<PathBuf> {
    let video_id = extract_youtube_video_id(url)?;
    const EXTS: &[&str] = &["mkv", "mp4", "webm", "m4a", "opus"];
    for ext in EXTS {
        let p = cache_dir.join(format!("{video_id}.{ext}"));
        if p.is_file() && p.metadata().map(|m| m.len() > 0).unwrap_or(false) {
            if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&p) {
                let _ = f.set_modified(SystemTime::now());
            }
            return Some(p);
        }
    }
    None
}

/// Computes `(cached_file_count, total_bytes)` inside `cache_dir` (ignoring temp folders).
pub fn cache_dir_stats(cache_dir: &Path) -> (usize, u64) {
    let Ok(entries) = std::fs::read_dir(cache_dir) else {
        return (0, 0);
    };
    let mut count = 0usize;
    let mut total_bytes = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with(".tmp_"))
        {
            continue;
        }
        if let Ok(meta) = entry.metadata()
            && meta.is_file()
        {
            count += 1;
            total_bytes = total_bytes.saturating_add(meta.len());
        }
    }
    (count, total_bytes)
}

/// Deletes all cached media files and temporary subdirectories in `cache_dir`.
pub fn clear_ytdlp_cache(cache_dir: &Path) -> Result<(usize, u64), String> {
    if !cache_dir.exists() {
        return Ok((0, 0));
    }
    let entries = std::fs::read_dir(cache_dir)
        .map_err(|e| format!("Failed reading cache dir '{}': {e}", cache_dir.display()))?;
    let mut deleted = 0usize;
    let mut freed = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with(".tmp_"))
        {
            let _ = std::fs::remove_dir_all(&path);
            continue;
        }
        if let Ok(meta) = entry.metadata()
            && meta.is_file()
        {
            let len = meta.len();
            match std::fs::remove_file(&path) {
                Ok(()) => {
                    deleted += 1;
                    freed = freed.saturating_add(len);
                }
                Err(e) => {
                    warn!("Failed removing cached clip '{}': {e}", path.display());
                }
            }
        }
    }
    Ok((deleted, freed))
}

/// Enforces `limit` in `cache_dir` using LRU (`mtime`) eviction while optionally keeping `keep_path`.
pub fn evict_cache_if_needed(
    cache_dir: &Path,
    keep_path: Option<&Path>,
    limit: YtdlpCacheLimit,
) {
    let entries = match std::fs::read_dir(cache_dir) {
        Ok(rd) => rd,
        Err(e) => {
            if cache_dir.exists() {
                warn!("Failed to read YouTube cache dir '{}': {e}", cache_dir.display());
            }
            return;
        }
    };
    let max_bytes = limit.limit_bytes();
    let mut files: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    let mut total_bytes: u64 = 0;

    for entry in entries.flatten() {
        let path = entry.path();
        if let Some(name) = path.file_name().and_then(|n| n.to_str())
            && name.starts_with(".tmp_")
        {
            if let Ok(meta) = entry.metadata()
                && let Ok(modified) = meta.modified()
                && SystemTime::now()
                    .duration_since(modified)
                    .unwrap_or_default()
                    > Duration::from_secs(600)
                && let Err(e) = std::fs::remove_dir_all(&path)
            {
                warn!("Failed to clean stale YouTube temp dir '{}': {e}", path.display());
            }
            continue;
        }
        if max_bytes.is_none() {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let len = meta.len();
        total_bytes = total_bytes.saturating_add(len);
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        files.push((path, len, modified));
    }

    let Some(limit_bytes) = max_bytes else {
        return;
    };
    if total_bytes <= limit_bytes {
        return;
    }
    let target_bytes = if limit_bytes == 0 {
        0
    } else {
        (limit_bytes * 90) / 100
    };
    files.sort_by_key(|(_, _, modified)| *modified);
    for (path, len, _) in files {
        if total_bytes <= target_bytes {
            break;
        }
        if keep_path.is_some_and(|kp| path == kp) {
            continue;
        }
        match std::fs::remove_file(&path) {
            Ok(()) => total_bytes = total_bytes.saturating_sub(len),
            Err(e) => warn!("Failed to evict cached clip '{}': {e}", path.display()),
        }
    }
}

/// Parses `yt-dlp -g` output into `(video_url, audio_url)` (or single combined URL).
pub fn parse_ytdlp_stream_urls(stdout: &str) -> Result<YtdlpResolvedStreams, String> {
    let urls: Vec<String> = stdout
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("https://") || l.starts_with("http://"))
        .map(ToString::to_string)
        .collect();
    match urls.as_slice() {
        [single] => Ok(YtdlpResolvedStreams {
            audio_url: single.clone(),
            video_url: Some(single.clone()),
            is_cached_local: false,
        }),
        [video, audio, ..] => Ok(YtdlpResolvedStreams {
            audio_url: audio.clone(),
            video_url: Some(video.clone()),
            is_cached_local: false,
        }),
        [] => Err("yt-dlp returned no playable stream URLs".to_string()),
    }
}

/// Detects an installed JS runtime (`deno`, `node`, `bun`, `quickjs`) for `yt-dlp` YouTube EJS solving.
pub fn detect_ytdlp_js_runtime() -> Option<&'static str> {
    if rb_core::tools::find_existing_tool_binary("deno", None).is_some() {
        Some("deno")
    } else if rb_core::tools::find_existing_tool_binary("node", None).is_some() {
        Some("node")
    } else if rb_core::tools::find_existing_tool_binary("bun", None).is_some() {
        Some("bun")
    } else if rb_core::tools::find_existing_tool_binary("qjs", None).is_some() {
        Some("quickjs")
    } else {
        None
    }
}

fn build_ytdlp_command(cfg: &YtdlpConfig, args: &[&str]) -> Command {
    let bin = resolve_ytdlp_binary(&cfg.ytdlp_path);
    let mut cmd = Command::new(&bin);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    if let Some(rt) = detect_ytdlp_js_runtime() {
        cmd.args(["--js-runtimes", rt, "--remote-components", "ejs:github"]);
    }
    let browser = cfg.cookies_from_browser.trim();
    if !browser.is_empty() {
        cmd.args(["--cookies-from-browser", browser]);
    }
    cmd.args(args).stdin(Stdio::null());
    cmd
}

fn format_dl_mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

fn parse_ytdlp_progress_line(line: &str) -> Option<(Option<f32>, String)> {
    let trimmed = line.trim();
    if let Some(rest) = trimmed.strip_prefix("KASSETTE_DL|") {
        let mut parts = rest.split('|');
        let dl = parts.next().and_then(|s| s.trim().parse::<u64>().ok());
        let tot = parts
            .next()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .filter(|&v| v > 0);
        let est = parts
            .next()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .filter(|&v| v > 0);
        let pct_str = parts.next().unwrap_or("").trim();

        let denom = tot.or(est);
        let frac = match (dl, denom) {
            (Some(d), Some(t)) if t > 0 => Some((d as f64 / t as f64).clamp(0.0, 1.0) as f32),
            _ => pct_str
                .trim_end_matches('%')
                .trim()
                .parse::<f32>()
                .ok()
                .map(|p| (p / 100.0).clamp(0.0, 1.0)),
        };
        let detail = match (dl, denom) {
            (Some(d), Some(t)) => format!("{} / {}", format_dl_mb(d), format_dl_mb(t)),
            (Some(d), None) => format_dl_mb(d),
            _ if !pct_str.is_empty() && pct_str != "NA" => pct_str.to_string(),
            _ => String::new(),
        };
        return Some((frac, detail));
    }
    if trimmed.contains("[Merger]") || trimmed.contains("Merging formats") {
        return Some((Some(0.99), "Muxing audio+video...".to_string()));
    }
    None
}

fn run_ytdlp_command(cfg: &YtdlpConfig, args: &[&str]) -> Result<String, String> {
    let bin = resolve_ytdlp_binary(&cfg.ytdlp_path);
    let out = build_ytdlp_command(cfg, args)
        .output()
        .map_err(|e| format!("Failed to launch '{}' (install yt-dlp or set path in Preferences -> Media Library): {e}", bin.display()))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let trimmed = stderr.trim();
        if !trimmed.is_empty() {
            warn!("yt-dlp ({}) failed:\n{}", bin.display(), trimmed);
        }
        let detail = stderr.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("unknown error");
        return Err(format!("yt-dlp failed: {detail}"));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn run_ytdlp_download_with_progress(
    cfg: &YtdlpConfig,
    args: &[&str],
    on_progress: &mut dyn FnMut(Option<f32>, &str),
) -> Result<(), String> {
    let bin = resolve_ytdlp_binary(&cfg.ytdlp_path);
    let mut cmd = build_ytdlp_command(cfg, args);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to launch '{}' (install yt-dlp or set path in Preferences -> Media Library): {e}", bin.display()))?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stderr_handle = std::thread::spawn(move || {
        let mut buf = String::new();
        if let Some(mut se) = stderr {
            let _ = se.read_to_string(&mut buf);
        }
        buf
    });

    if let Some(so) = stdout {
        let reader = BufReader::new(so);
        for line in reader.lines().map_while(Result::ok) {
            if let Some((frac, detail)) = parse_ytdlp_progress_line(&line) {
                on_progress(frac, &detail);
            }
        }
    }

    let status = child
        .wait()
        .map_err(|e| format!("Failed waiting for yt-dlp: {e}"))?;
    let stderr_str = stderr_handle.join().unwrap_or_default();
    if !status.success() {
        let trimmed = stderr_str.trim();
        if !trimmed.is_empty() {
            warn!("yt-dlp ({}) failed:\n{}", bin.display(), trimmed);
        }
        let detail = stderr_str
            .lines()
            .rfind(|l| !l.trim().is_empty())
            .unwrap_or("unknown error");
        return Err(format!("yt-dlp failed: {detail}"));
    }
    Ok(())
}

pub fn fetch_ytdlp_metadata(
    cfg: &YtdlpConfig,
    url: &str,
) -> Result<Vec<YtdlpTrackEntry>, String> {
    let stdout = run_ytdlp_command(
        cfg,
        &["--dump-single-json", "--flat-playlist", "--no-warnings", url],
    )?;
    parse_ytdlp_metadata_json(&stdout, url)
}

fn sanitize_clip_stem(artist: &str, title: &str) -> String {
    let clean = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                    '_'
                } else {
                    c
                }
            })
            .collect::<String>()
            .trim()
            .trim_end_matches(['.', ' '])
            .to_string()
    };
    let a = clean(artist);
    let t = clean(title);
    let combined = match (a.is_empty(), t.is_empty()) {
        (false, false) if !t.to_ascii_lowercase().starts_with(&a.to_ascii_lowercase()) => {
            format!("{a} - {t}")
        }
        (_, false) => t,
        (false, true) => a,
        (true, true) => "clip".to_string(),
    };
    combined.chars().take(120).collect()
}

fn unique_dest_path(dest_dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let first = dest_dir.join(format!("{stem}.{ext}"));
    if !first.exists() {
        return first;
    }
    for idx in 2..=9999_u32 {
        let cand = dest_dir.join(format!("{stem} ({idx}).{ext}"));
        if !cand.exists() {
            return cand;
        }
    }
    dest_dir.join(format!("{stem}_{}.{ext}", std::process::id()))
}

fn download_ytdlp_clip_atomically(
    cfg: &YtdlpConfig,
    url: &str,
    dest_dir: &Path,
    dest_stem: &str,
    unique_dest: bool,
    tmp_tag: &str,
    on_progress: &mut dyn FnMut(Option<f32>, &str),
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dest_dir)
        .map_err(|e| format!("Failed to create destination folder: {e}"))?;

    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_dir = dest_dir.join(format!(".tmp_{tmp_tag}_{}_{seq}", std::process::id()));
    std::fs::create_dir_all(&tmp_dir)
        .map_err(|e| format!("Failed to create YouTube temp directory: {e}"))?;
    struct TmpCleanup(PathBuf);
    impl Drop for TmpCleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = TmpCleanup(tmp_dir.clone());

    let fmt = cfg.preferred_quality.download_format_selector();
    let out_tmpl = tmp_dir.join("clip.%(ext)s").to_string_lossy().into_owned();
    let ffmpeg_loc = rb_core::tools::find_existing_tool_binary("ffmpeg", None)
        .map(|p| p.to_string_lossy().into_owned());

    let mut args: Vec<&str> = vec![
        "-f",
        &fmt,
        "--no-playlist",
        "--no-warnings",
        "--no-mtime",
        "--newline",
        "--progress-template",
        "download:KASSETTE_DL|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress._percent_str)s",
        "--retries",
        "3",
        "--fragment-retries",
        "3",
        "--merge-output-format",
        "mkv",
    ];
    if let Some(ref ff) = ffmpeg_loc {
        args.push("--ffmpeg-location");
        args.push(ff);
    }
    args.push("-o");
    args.push(&out_tmpl);
    args.push(url);

    run_ytdlp_download_with_progress(cfg, &args, on_progress)?;

    let rd = std::fs::read_dir(&tmp_dir).map_err(|e| {
        format!(
            "Failed reading yt-dlp temp directory '{}': {e}",
            tmp_dir.display()
        )
    })?;
    let produced = rd
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.is_file()
                && p.file_stem().and_then(|s| s.to_str()) == Some("clip")
                && !matches!(
                    p.extension().and_then(|e| e.to_str()),
                    Some("part" | "ytdl" | "tmp")
                )
        })
        .ok_or_else(|| "yt-dlp produced no output media file".to_string())?;

    let ext = produced
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("mkv");
    let final_path = if unique_dest {
        unique_dest_path(dest_dir, dest_stem, ext)
    } else {
        dest_dir.join(format!("{dest_stem}.{ext}"))
    };
    if std::fs::rename(&produced, &final_path).is_err() {
        std::fs::copy(&produced, &final_path)
            .map_err(|e| format!("Failed to store downloaded clip: {e}"))?;
    }
    Ok(final_path)
}

/// Permanently saves a YouTube clip into `dest_dir` (`Artist - Title.mkv`), reusing an existing
/// cached file from `cache_dir` if present (and moving it out of cache).
pub fn save_ytdlp_clip_to_folder(
    cfg: &YtdlpConfig,
    cache_dir: Option<&Path>,
    url: &str,
    dest_dir: &Path,
    artist: &str,
    title: &str,
) -> Result<PathBuf, String> {
    save_ytdlp_clip_to_folder_with_progress(
        cfg,
        cache_dir,
        url,
        dest_dir,
        artist,
        title,
        &mut |_, _| {},
    )
}

/// Same as `save_ytdlp_clip_to_folder`, emitting download progress `(fraction, detail)`.
pub fn save_ytdlp_clip_to_folder_with_progress(
    cfg: &YtdlpConfig,
    cache_dir: Option<&Path>,
    url: &str,
    dest_dir: &Path,
    artist: &str,
    title: &str,
    on_progress: &mut dyn FnMut(Option<f32>, &str),
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dest_dir)
        .map_err(|e| format!("Failed to create destination folder: {e}"))?;
    let stem = sanitize_clip_stem(artist, title);
    if let Some(dir) = cache_dir
        && let Some(cached) = find_cached_video_file(dir, url)
    {
        let ext = cached
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("mkv");
        let dest = unique_dest_path(dest_dir, &stem, ext);
        if std::fs::rename(&cached, &dest).is_err() {
            std::fs::copy(&cached, &dest)
                .map_err(|e| format!("Failed copying cached clip to {}: {e}", dest.display()))?;
            let _ = std::fs::remove_file(&cached);
        }
        on_progress(Some(1.0), "Moved from cache");
        return Ok(dest);
    }
    let tmp_tag = extract_youtube_video_id(url).unwrap_or_else(|| "clip".to_string());
    download_ytdlp_clip_atomically(cfg, url, dest_dir, &stem, true, &tmp_tag, on_progress)
}

/// Downloads a single clip into `cache_dir` (respecting `cache_limit`), returning `Ok(Some(path))`
/// when stored or `Ok(None)` if caching is disabled or the clip alone exceeds the cache budget.
pub fn cache_ytdlp_clip(
    cfg: &YtdlpConfig,
    url: &str,
    cache_dir: &Path,
) -> Result<Option<PathBuf>, String> {
    cache_ytdlp_clip_with_progress(cfg, url, cache_dir, &mut |_, _| {})
}

/// Same as `cache_ytdlp_clip`, emitting download progress `(fraction, detail)`.
pub fn cache_ytdlp_clip_with_progress(
    cfg: &YtdlpConfig,
    url: &str,
    cache_dir: &Path,
    on_progress: &mut dyn FnMut(Option<f32>, &str),
) -> Result<Option<PathBuf>, String> {
    let limit = cfg.effective_cache_limit();
    if !limit.is_enabled() {
        return Ok(None);
    }
    if let Some(existing) = find_cached_video_file(cache_dir, url) {
        return Ok(Some(existing));
    }
    let Some(video_id) = extract_youtube_video_id(url) else {
        return Ok(None);
    };

    let path = download_ytdlp_clip_atomically(
        cfg,
        url,
        cache_dir,
        &video_id,
        false,
        &video_id,
        on_progress,
    )?;
    let size = path.metadata().map(|m| m.len()).unwrap_or(0);
    if let Some(max_bytes) = limit.limit_bytes()
        && size > max_bytes
    {
        let _ = std::fs::remove_file(&path);
        info!(
            "Skipped caching '{}' ({} bytes exceeds cache limit {} bytes)",
            url, size, max_bytes
        );
        return Ok(None);
    }
    evict_cache_if_needed(cache_dir, Some(&path), limit);
    info!(
        "Cached YouTube clip to {} ({:.1} MiB, quality={:?})",
        path.display(),
        size as f64 / (1024.0 * 1024.0),
        cfg.preferred_quality
    );
    Ok(Some(path))
}

/// Resolves direct playable stream URLs (or local cached `.mkv` if already downloaded and cache is enabled)
/// without blocking playback on a full upfront file download. Ideal for `libmpv` streaming.
pub fn resolve_ytdlp_live_streams(
    cfg: &YtdlpConfig,
    url: &str,
    cache_dir: Option<&Path>,
) -> Result<YtdlpResolvedStreams, String> {
    if cfg.effective_cache_limit().is_enabled()
        && let Some(dir) = cache_dir
        && let Some(cached) = find_cached_video_file(dir, url)
    {
        info!(
            "YouTube stream resolved from local cache: {}",
            cached.display()
        );
        let s = cached.to_string_lossy().into_owned();
        return Ok(YtdlpResolvedStreams {
            audio_url: s.clone(),
            video_url: Some(s),
            is_cached_local: true,
        });
    }
    let fmt = cfg.preferred_quality.download_format_selector();
    let bin = resolve_ytdlp_binary(&cfg.ytdlp_path);
    info!(
        "Resolving direct YouTube streams for libmpv (bin={}, quality={:?}, js_rt={:?}, cookies={})",
        bin.display(),
        cfg.preferred_quality,
        detect_ytdlp_js_runtime(),
        if cfg.cookies_from_browser.trim().is_empty() {
            "none"
        } else {
            cfg.cookies_from_browser.trim()
        }
    );
    let stdout = run_ytdlp_command(
        cfg,
        &["-f", &fmt, "-g", "--no-playlist", "--no-warnings", url],
    )?;
    parse_ytdlp_stream_urls(&stdout)
}

/// Resolves playback via local cache (for clips <= 15 min when cache enabled) or `m3u8` HLS streaming.
pub fn resolve_ytdlp_streams(
    cfg: &YtdlpConfig,
    url: &str,
    duration_ms: u64,
    cache_dir: Option<&Path>,
) -> Result<YtdlpResolvedStreams, String> {
    let limit = cfg.effective_cache_limit();
    if limit.is_enabled()
        && let Some(dir) = cache_dir
    {
        if let Some(cached) = find_cached_video_file(dir, url) {
            info!(
                "YouTube stream resolved from local cache: {} (duration={} ms)",
                cached.display(),
                duration_ms
            );
            let s = cached.to_string_lossy().into_owned();
            return Ok(YtdlpResolvedStreams {
                audio_url: s.clone(),
                video_url: Some(s),
                is_cached_local: true,
            });
        }
        if duration_ms > 0
            && duration_ms <= YTDLP_CACHE_MAX_DURATION_MS
            && let Some(video_id) = extract_youtube_video_id(url)
        {
            match download_ytdlp_clip_atomically(
                cfg,
                url,
                dir,
                &video_id,
                false,
                &video_id,
                &mut |_, _| {},
            ) {
                Ok(path) => {
                    let size = path.metadata().map(|m| m.len()).unwrap_or(0);
                    if let Some(max_bytes) = limit.limit_bytes()
                        && size > max_bytes
                    {
                        let _ = std::fs::remove_file(&path);
                    } else {
                        evict_cache_if_needed(dir, Some(&path), limit);
                        info!(
                            "Cached YouTube clip to {} (quality={:?}, duration={} ms)",
                            path.display(),
                            cfg.preferred_quality,
                            duration_ms
                        );
                        let s = path.to_string_lossy().into_owned();
                        return Ok(YtdlpResolvedStreams {
                            audio_url: s.clone(),
                            video_url: Some(s),
                            is_cached_local: true,
                        });
                    }
                }
                Err(e) => {
                    warn!("YouTube cache download failed, falling back to m3u8 stream: {e}");
                }
            }
        }
    }

    let stream_fmt = cfg.preferred_quality.stream_format_selector();
    info!(
        "Resolving live YouTube stream (uncached, duration={} ms, quality={:?}, fmt={stream_fmt})",
        duration_ms, cfg.preferred_quality
    );
    let stdout = match run_ytdlp_command(
        cfg,
        &["-f", &stream_fmt, "-g", "--no-playlist", "--no-warnings", url],
    ) {
        Ok(s) => s,
        Err(e) => {
            warn!("yt-dlp primary stream query failed ({stream_fmt}): {e}; trying audio-only selector");
            run_ytdlp_command(
                cfg,
                &[
                    "-f",
                    "ba[protocol*=m3u8]/bestaudio/best",
                    "-g",
                    "--no-playlist",
                    "--no-warnings",
                    url,
                ],
            )?
        }
    };
    parse_ytdlp_stream_urls(&stdout)
}

/// Downloads a small cover thumbnail from a resolved YouTube `thumbnail_url` (capped at 4 MB).
pub fn fetch_thumbnail_bytes(url: &str) -> Option<Vec<u8>> {
    let agent = build_http_agent(Duration::from_secs(8), "Kassette/0.1 (Desktop Audio Player)");
    let mut resp = match agent.get(url).call() {
        Ok(r) => r,
        Err(e) => {
            warn!("Failed downloading YouTube thumbnail '{url}': {e}");
            return None;
        }
    };
    let mut bytes = Vec::with_capacity(64 * 1024);
    if let Err(e) = resp
        .body_mut()
        .as_reader()
        .take(4 * 1024 * 1024)
        .read_to_end(&mut bytes)
    {
        warn!("Failed reading YouTube thumbnail body '{url}': {e}");
        return None;
    }
    if rb_library::cover_art::detect_image_mime(&bytes).is_some() {
        Some(bytes)
    } else {
        warn!("Downloaded YouTube thumbnail '{url}' has unrecognized image format");
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_youtube_and_ignores_other_hosts() {
        assert!(is_youtube_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ"));
        assert!(is_youtube_url("https://youtu.be/dQw4w9WgXcQ"));
        assert!(is_youtube_url("https://music.youtube.com/playlist?list=PL123"));
        assert!(!is_youtube_url("https://icecast.example.com/stream.mp3"));
        assert!(!is_youtube_url("/music/track.flac"));
    }

    #[test]
    fn parses_single_video_and_playlist_metadata() {
        let single = r#"{
            "id": "abc123",
            "title": "Doki Doki Morning",
            "channel": "BABYMETAL",
            "duration": 225.4,
            "thumbnail": "https://i.ytimg.com/vi/abc123/hqdefault.jpg"
        }"#;
        let single_out = parse_ytdlp_metadata_json(single, "https://youtu.be/abc123").unwrap();
        assert_eq!(single_out.len(), 1);
        assert_eq!(single_out[0].title, "Doki Doki Morning");
        assert_eq!(single_out[0].artist, "BABYMETAL");
        assert_eq!(single_out[0].duration_ms, 225_400);
        assert_eq!(single_out[0].url, "https://www.youtube.com/watch?v=abc123");

        let playlist = r#"{
            "entries": [
                {"id": "v1", "title": "Song One", "uploader": "Artist A", "duration": 180.0},
                {"id": "v2", "title": "[Private video]", "duration": 100.0},
                {"url": "https://www.youtube.com/watch?v=v3", "title": "Song Two", "channel": "Artist B", "duration": 210}
            ]
        }"#;
        let pl_out = parse_ytdlp_metadata_json(playlist, "https://youtube.com/playlist?list=PL").unwrap();
        assert_eq!(pl_out.len(), 2);
        assert_eq!(pl_out[0].url, "https://www.youtube.com/watch?v=v1");
        assert_eq!(pl_out[1].title, "Song Two");
        assert_eq!(pl_out[1].artist, "Artist B");
    }

    #[test]
    fn parses_ytdlp_stream_url_pairs_and_single_muxed() {
        let dash = "https://rr1.googlevideo.com/video\nhttps://rr1.googlevideo.com/audio\n";
        let resolved = parse_ytdlp_stream_urls(dash).unwrap();
        assert_eq!(resolved.video_url.as_deref(), Some("https://rr1.googlevideo.com/video"));
        assert_eq!(resolved.audio_url, "https://rr1.googlevideo.com/audio");

        let single = "https://rr2.googlevideo.com/muxed\n";
        let mux = parse_ytdlp_stream_urls(single).unwrap();
        assert_eq!(mux.audio_url, "https://rr2.googlevideo.com/muxed");
        assert_eq!(mux.video_url.as_deref(), Some("https://rr2.googlevideo.com/muxed"));
        assert!(!mux.is_cached_local);
    }

    #[test]
    fn extracts_youtube_video_ids_across_url_formats() {
        assert_eq!(
            extract_youtube_video_id("https://www.youtube.com/watch?v=CqwrwwOzVcQ&t=12"),
            Some("CqwrwwOzVcQ".to_string())
        );
        assert_eq!(
            extract_youtube_video_id("https://youtu.be/CqwrwwOzVcQ?si=abc"),
            Some("CqwrwwOzVcQ".to_string())
        );
        assert_eq!(
            extract_youtube_video_id("https://youtube.com/shorts/AbCd_12-xy?feature=share"),
            Some("AbCd_12-xy".to_string())
        );
        assert_eq!(
            extract_youtube_video_id("https://music.youtube.com/playlist?list=PL123"),
            None
        );
        assert_eq!(extract_youtube_video_id("https://example.com/v=123456"), None);
    }

    #[test]
    fn video_quality_selectors_target_preferred_bounds_with_fallbacks() {
        let q2k = YtdlpVideoQuality::Q1440p.download_format_selector();
        assert!(q2k.contains("width<=2560"));
        assert!(q2k.contains("height<=1440"));
        let q480 = YtdlpVideoQuality::Q480p.stream_format_selector();
        assert!(q480.contains("width<=854"));
        assert!(q480.contains("protocol*=m3u8"));
        assert_eq!(sanitize_clip_stem("OTYKEN", "STORM: Live?"), "OTYKEN - STORM_ Live_");
        assert_eq!(sanitize_clip_stem("OTYKEN", "OTYKEN - STORM"), "OTYKEN - STORM");
    }

    #[test]
    fn cache_limit_stats_eviction_and_clear_work() {
        let tmp = std::env::temp_dir().join(format!("kassette_yt_cache_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let p1 = tmp.join("a.mkv");
        let p2 = tmp.join("b.mkv");
        std::fs::write(&p1, vec![1u8; 600 * 1024]).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&p2, vec![2u8; 600 * 1024]).unwrap();

        assert_eq!(cache_dir_stats(&tmp), (2, 1200 * 1024));
        evict_cache_if_needed(&tmp, Some(&p2), YtdlpCacheLimit::MaxMb(1));
        assert!(!p1.exists());
        assert!(p2.exists());

        let (deleted, freed) = clear_ytdlp_cache(&tmp).unwrap();
        assert_eq!(deleted, 1);
        assert_eq!(freed, 600 * 1024);
        assert_eq!(cache_dir_stats(&tmp), (0, 0));

        let _ = std::fs::remove_dir_all(&tmp);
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
        assert_eq!(cfg.effective_download_dir().as_deref(), Some(Path::new("D:\\Downloads")));
    }

    #[test]
    fn parses_ytdlp_progress_lines_and_merger_status() {
        let (frac, detail) =
            parse_ytdlp_progress_line("KASSETTE_DL|10485760|20971520|NA| 50.0%").unwrap();
        assert!((frac.unwrap() - 0.5).abs() < 0.01);
        assert_eq!(detail, "10.0 MB / 20.0 MB");

        let (frac_pct, detail_pct) =
            parse_ytdlp_progress_line("KASSETTE_DL|NA|NA|NA| 72.5%").unwrap();
        assert!((frac_pct.unwrap() - 0.725).abs() < 0.01);
        assert_eq!(detail_pct, "72.5%");

        let (frac_mux, detail_mux) =
            parse_ytdlp_progress_line("[Merger] Merging formats into \"clip.mkv\"").unwrap();
        assert_eq!(frac_mux, Some(0.99));
        assert!(detail_mux.contains("Muxing"));
    }
}
