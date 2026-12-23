use crate::http::build_http_agent;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};
use tracing::{debug, warn};

/// Clips up to 15 minutes are cached locally for instant replay/seek and waveform support;
/// longer mixes/concerts or livestreams stream via `m3u8` HLS to avoid multi-hundred-MB waits.
pub const YTDLP_CACHE_MAX_DURATION_MS: u64 = 15 * 60 * 1000;
const YTDLP_CACHE_LIMIT_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const YTDLP_DL_FORMAT: &str =
    "(bv*[width=1280]/bv*[height=720]/bv*[width<=1920][height<=1080])[vcodec!*=av01]+ba/b[height<=1080]/b";
const YTDLP_STREAM_FORMAT: &str =
    "(bv*[width=1280]/bv*[height=720]/bv*[width<=1920][height<=1080])[vcodec!*=av01][protocol*=m3u8]+ba[protocol*=m3u8]/b[height<=1080][protocol*=m3u8]";
static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct YtdlpConfig {
    pub ytdlp_path: String,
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

fn evict_cache_if_needed(cache_dir: &Path, keep_path: &Path) {
    let Ok(entries) = std::fs::read_dir(cache_dir) else {
        return;
    };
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
            {
                let _ = std::fs::remove_dir_all(&path);
            }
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

    if total_bytes <= YTDLP_CACHE_LIMIT_BYTES {
        return;
    }
    let target_bytes = (YTDLP_CACHE_LIMIT_BYTES * 85) / 100;
    files.sort_by_key(|(_, _, modified)| *modified);
    for (path, len, _) in files {
        if total_bytes <= target_bytes {
            break;
        }
        if path == keep_path {
            continue;
        }
        if std::fs::remove_file(&path).is_ok() {
            total_bytes = total_bytes.saturating_sub(len);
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

fn run_ytdlp_command(cfg: &YtdlpConfig, args: &[&str]) -> Result<String, String> {
    let bin = resolve_ytdlp_binary(&cfg.ytdlp_path);
    let mut cmd = Command::new(&bin);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Failed to launch '{}' (install yt-dlp or set path in Preferences -> Media Library): {e}", bin.display()))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let detail = stderr.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("unknown error");
        return Err(format!("yt-dlp failed: {detail}"));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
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

fn try_download_to_cache(
    cfg: &YtdlpConfig,
    url: &str,
    cache_dir: &Path,
    video_id: &str,
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(cache_dir)
        .map_err(|e| format!("Failed to create YouTube cache directory: {e}"))?;

    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_dir = cache_dir.join(format!(".tmp_{video_id}_{}_{seq}", std::process::id()));
    std::fs::create_dir_all(&tmp_dir)
        .map_err(|e| format!("Failed to create YouTube temp directory: {e}"))?;
    struct TmpCleanup(PathBuf);
    impl Drop for TmpCleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = TmpCleanup(tmp_dir.clone());

    let out_tmpl = tmp_dir.join("clip.%(ext)s").to_string_lossy().into_owned();
    let ffmpeg_loc = rb_core::tools::find_existing_tool_binary("ffmpeg", None)
        .map(|p| p.to_string_lossy().into_owned());

    let mut args: Vec<&str> = vec![
        "-f",
        YTDLP_DL_FORMAT,
        "--no-playlist",
        "--no-warnings",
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

    run_ytdlp_command(cfg, &args)?;

    let produced = std::fs::read_dir(&tmp_dir)
        .ok()
        .and_then(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .find(|p| {
                    p.is_file()
                        && p.file_stem().and_then(|s| s.to_str()) == Some("clip")
                        && !matches!(
                            p.extension().and_then(|e| e.to_str()),
                            Some("part" | "ytdl" | "tmp")
                        )
                })
        })
        .ok_or_else(|| "yt-dlp produced no output media file".to_string())?;

    let ext = produced
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("mkv");
    let final_path = cache_dir.join(format!("{video_id}.{ext}"));
    if std::fs::rename(&produced, &final_path).is_err() {
        std::fs::copy(&produced, &final_path)
            .map_err(|e| format!("Failed to store cached YouTube clip: {e}"))?;
    }
    evict_cache_if_needed(cache_dir, &final_path);
    Ok(final_path)
}

/// Resolves playback via local cache (for clips <= 15 min) or `m3u8` HLS streaming (longer clips / fallback).
pub fn resolve_ytdlp_streams(
    cfg: &YtdlpConfig,
    url: &str,
    duration_ms: u64,
    cache_dir: Option<&Path>,
) -> Result<YtdlpResolvedStreams, String> {
    if let Some(dir) = cache_dir {
        if let Some(cached) = find_cached_video_file(dir, url) {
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
            match try_download_to_cache(cfg, url, dir, &video_id) {
                Ok(path) => {
                    debug!("Cached YouTube clip to {}", path.display());
                    let s = path.to_string_lossy().into_owned();
                    return Ok(YtdlpResolvedStreams {
                        audio_url: s.clone(),
                        video_url: Some(s),
                        is_cached_local: true,
                    });
                }
                Err(e) => {
                    warn!("YouTube cache download failed, falling back to m3u8 stream: {e}");
                }
            }
        }
    }

    let stdout = match run_ytdlp_command(
        cfg,
        &["-f", YTDLP_STREAM_FORMAT, "-g", "--no-playlist", "--no-warnings", url],
    ) {
        Ok(s) => s,
        Err(_) => run_ytdlp_command(
            cfg,
            &[
                "-f",
                "ba[protocol*=m3u8]/bestaudio/best",
                "-g",
                "--no-playlist",
                "--no-warnings",
                url,
            ],
        )?,
    };
    parse_ytdlp_stream_urls(&stdout)
}

/// Downloads a small cover thumbnail from a resolved YouTube `thumbnail_url` (capped at 4 MB).
pub fn fetch_thumbnail_bytes(url: &str) -> Option<Vec<u8>> {
    let agent = build_http_agent(Duration::from_secs(8), "Kassette/0.1 (Desktop Audio Player)");
    let mut resp = agent.get(url).call().ok()?;
    let mut bytes = Vec::with_capacity(64 * 1024);
    resp.body_mut()
        .as_reader()
        .take(4 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .ok()?;
    if rb_library::cover_art::detect_image_mime(&bytes).is_some() {
        Some(bytes)
    } else {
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
}
