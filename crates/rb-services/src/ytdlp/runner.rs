use super::cache::{evict_cache_if_needed, find_cached_video_file, unique_dest_path};
use super::parse::{
    extract_youtube_video_id, parse_ytdlp_metadata_json, parse_ytdlp_progress_line,
    parse_ytdlp_stream_urls, sanitize_clip_stem,
};
use super::{
    YTDLP_CACHE_MAX_DURATION_MS, YtdlpCacheLimit, YtdlpConfig, YtdlpResolvedStreams,
    YtdlpTrackEntry,
};
use crate::http::build_http_agent;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tracing::{debug, info, warn};

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Resolves the `yt-dlp` binary path from configuration, managed tools dir, exe folder, or `PATH`.
pub fn resolve_ytdlp_binary(configured: &str) -> PathBuf {
    rb_core::tools::resolve_tool_binary("yt-dlp", Some(configured))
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

fn run_ytdlp_command(cfg: &YtdlpConfig, args: &[&str]) -> Result<String, String> {
    let bin = resolve_ytdlp_binary(&cfg.ytdlp_path);
    let out = build_ytdlp_command(cfg, args).output().map_err(|e| {
        format!(
            "Failed to launch '{}' (install yt-dlp or set path in Preferences -> Media Library): {e}",
            bin.display()
        )
    })?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let trimmed = stderr.trim();
        if !trimmed.is_empty() {
            warn!("yt-dlp ({}) failed:\n{}", bin.display(), trimmed);
        }
        let detail = stderr
            .lines()
            .rfind(|l| !l.trim().is_empty())
            .unwrap_or("unknown error");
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
    let mut child = cmd.spawn().map_err(|e| {
        format!(
            "Failed to launch '{}' (install yt-dlp or set path in Preferences -> Media Library): {e}",
            bin.display()
        )
    })?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stderr_handle = std::thread::spawn(move || {
        let mut buf = String::new();
        if let Some(mut se) = stderr
            && let Err(e) = se.read_to_string(&mut buf)
        {
            warn!("Failed reading yt-dlp stderr stream: {e}");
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
    let stderr_str = match stderr_handle.join() {
        Ok(s) => s,
        Err(_) => {
            warn!("yt-dlp stderr reader thread panicked");
            String::new()
        }
    };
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
    if let Err(rename_err) = std::fs::rename(&produced, &final_path) {
        debug!(
            "Could not atomically rename '{}' to '{}' ({rename_err}); copying instead",
            produced.display(),
            final_path.display()
        );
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
        if let Err(rename_err) = std::fs::rename(&cached, &dest) {
            debug!(
                "Could not move cached clip '{}' to '{}' ({rename_err}); copying instead",
                cached.display(),
                dest.display()
            );
            std::fs::copy(&cached, &dest)
                .map_err(|e| format!("Failed copying cached clip to {}: {e}", dest.display()))?;
            if let Err(e) = std::fs::remove_file(&cached) {
                warn!("Failed removing moved cache file '{}': {e}", cached.display());
            }
        }
        on_progress(Some(1.0), "Moved from cache");
        return Ok(dest);
    }
    let tmp_tag = extract_youtube_video_id(url).unwrap_or_else(|| "clip".to_string());
    download_ytdlp_clip_atomically(cfg, url, dest_dir, &stem, true, &tmp_tag, on_progress)
}

fn verify_cached_clip_size(
    path: &Path,
    limit: YtdlpCacheLimit,
    url: &str,
) -> Result<Option<u64>, String> {
    let size = match path.metadata() {
        Ok(m) => m.len(),
        Err(e) => {
            if let Err(rm_err) = std::fs::remove_file(path) {
                warn!(
                    "Failed removing unreadable cached clip '{}': {rm_err}",
                    path.display()
                );
            }
            return Err(format!(
                "Failed inspecting downloaded YouTube clip '{}': {e}",
                path.display()
            ));
        }
    };
    if let Some(max_bytes) = limit.limit_bytes()
        && size > max_bytes
    {
        if let Err(rm_err) = std::fs::remove_file(path) {
            warn!(
                "Failed removing oversized cached clip '{}': {rm_err}",
                path.display()
            );
        }
        info!(
            "Skipped caching '{}' ({} bytes exceeds cache limit {} bytes)",
            url, size, max_bytes
        );
        return Ok(None);
    }
    Ok(Some(size))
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
    let size = verify_cached_clip_size(&path, limit, url)?;
    let Some(size) = size else {
        return Ok(None);
    };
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
                Ok(path) => match verify_cached_clip_size(&path, limit, url) {
                    Ok(Some(_)) => {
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
                    Ok(None) => {}
                    Err(e) => {
                        warn!("YouTube cache verification failed, falling back to m3u8 stream: {e}");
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
            warn!(
                "yt-dlp primary stream query failed ({stream_fmt}): {e}; trying audio-only selector"
            );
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

