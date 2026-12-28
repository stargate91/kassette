use super::{YtdlpResolvedStreams, YtdlpTrackEntry};
use serde::Deserialize;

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

fn canonical_watch_url(id: Option<&str>, candidates: &[Option<&str>]) -> Option<String> {
    for c in candidates.iter().flatten() {
        let t = c.trim();
        if t.starts_with("http://") || t.starts_with("https://") {
            return Some(t.to_string());
        }
    }
    if let Some(vid) = id.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(format!("https://www.youtube.com/watch?v={vid}"));
    }
    None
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
            let Some(url) = canonical_watch_url(
                entry.id.as_deref(),
                &[entry.webpage_url.as_deref(), entry.url.as_deref()],
            ) else {
                tracing::warn!(
                    "Skipping YouTube playlist entry {:?} with no resolvable video id or URL",
                    entry.title
                );
                continue;
            };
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
    )
    .ok_or_else(|| format!("yt-dlp metadata for '{source_url}' contained no video id or URL"))?;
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
        }),
        [video, audio, ..] => Ok(YtdlpResolvedStreams {
            audio_url: audio.clone(),
            video_url: Some(video.clone()),
        }),
        [] => Err("yt-dlp returned no playable stream URLs".to_string()),
    }
}

fn format_dl_mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

pub(super) fn parse_ytdlp_progress_line(line: &str) -> Option<(Option<f32>, String)> {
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

pub(super) fn sanitize_clip_stem(artist: &str, title: &str) -> String {
    let clean = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if c.is_control()
                    || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
                {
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
        let pl_out =
            parse_ytdlp_metadata_json(playlist, "https://youtube.com/playlist?list=PL").unwrap();
        assert_eq!(pl_out.len(), 2);
        assert_eq!(pl_out[0].url, "https://www.youtube.com/watch?v=v1");
        assert_eq!(pl_out[1].title, "Song Two");
        assert_eq!(pl_out[1].artist, "Artist B");
    }

    #[test]
    fn parses_ytdlp_stream_url_pairs_and_single_muxed() {
        let dash = "https://rr1.googlevideo.com/video\nhttps://rr1.googlevideo.com/audio\n";
        let resolved = parse_ytdlp_stream_urls(dash).unwrap();
        assert_eq!(
            resolved.video_url.as_deref(),
            Some("https://rr1.googlevideo.com/video")
        );
        assert_eq!(resolved.audio_url, "https://rr1.googlevideo.com/audio");

        let single = "https://rr2.googlevideo.com/muxed\n";
        let mux = parse_ytdlp_stream_urls(single).unwrap();
        assert_eq!(mux.audio_url, "https://rr2.googlevideo.com/muxed");
        assert_eq!(
            mux.video_url.as_deref(),
            Some("https://rr2.googlevideo.com/muxed")
        );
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
    fn sanitize_clip_stem_strips_invalid_filename_chars() {
        assert_eq!(
            sanitize_clip_stem("OTYKEN", "STORM: Live?"),
            "OTYKEN - STORM_ Live_"
        );
        assert_eq!(
            sanitize_clip_stem("OTYKEN", "OTYKEN - STORM"),
            "OTYKEN - STORM"
        );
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

