use super::parse::{
    extract_youtube_video_id, parse_ytdlp_metadata_json, parse_ytdlp_progress_line,
    parse_ytdlp_stream_urls, sanitize_clip_stem,
};
use super::{YtdlpConfig, YtdlpMediaMode, YtdlpResolvedStreams, YtdlpTrackEntry};
use crate::http::build_http_agent;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::Duration;
use tracing::{debug, info, warn};

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Resolves the `yt-dlp` binary path from configuration, managed tools dir, exe folder, or `PATH`.
pub fn resolve_ytdlp_binary(configured: &str) -> PathBuf {
    rb_core::tools::resolve_tool_binary("yt-dlp", Some(configured))
}

fn resolve_ytdlp_binary_checked(configured: &str) -> Result<PathBuf, String> {
    rb_core::tools::resolve_tool_binary_checked("yt-dlp", Some(configured))
}

/// Detects an installed JS runtime (`deno`, `node`, `bun`, `quickjs`) for `yt-dlp` YouTube EJS solving.
pub fn detect_ytdlp_js_runtime() -> Option<&'static str> {
    let found = if rb_core::tools::find_existing_tool_binary("deno", None).is_some() {
        Some("deno")
    } else if rb_core::tools::find_existing_tool_binary("node", None).is_some() {
        Some("node")
    } else if rb_core::tools::find_existing_tool_binary("bun", None).is_some() {
        Some("bun")
    } else if rb_core::tools::find_existing_tool_binary("qjs", None).is_some() {
        Some("quickjs")
    } else {
        None
    };
    if let Some(rt) = found {
        debug!("Using JS runtime '{rt}' for yt-dlp");
    } else {
        debug!("No JS runtime (deno/node/bun/qjs) found for yt-dlp");
    }
    found
}

fn build_ytdlp_command(cfg: &YtdlpConfig, args: &[&str]) -> Result<(PathBuf, Command), String> {
    let bin = resolve_ytdlp_binary_checked(&cfg.ytdlp_path)?;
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
    Ok((bin, cmd))
}

fn run_ytdlp_command(cfg: &YtdlpConfig, args: &[&str]) -> Result<String, String> {
    let (bin, mut cmd) = build_ytdlp_command(cfg, args)?;
    let out = cmd.output().map_err(|e| {
        format!(
            "Failed to launch '{}' (install yt-dlp or set path in Preferences -> External Tools): {e}",
            bin.display()
        )
    })?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let trimmed = stderr.trim();
        let target = args.last().copied().unwrap_or("");
        warn!(
            "yt-dlp ({}) failed (status={}, target={target:?}): {}",
            bin.display(),
            out.status,
            trimmed
        );
        let detail = stderr
            .lines()
            .rfind(|l| !l.trim().is_empty())
            .unwrap_or("unknown error");
        return Err(format!("yt-dlp exited with {}: {detail}", out.status));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn run_ytdlp_download_with_progress(
    cfg: &YtdlpConfig,
    args: &[&str],
    cancel: Option<&AtomicBool>,
    on_progress: &mut dyn FnMut(Option<f32>, &str),
) -> Result<(), String> {
    if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
        return Err("Download cancelled".to_string());
    }
    let (bin, mut cmd) = build_ytdlp_command(cfg, args)?;
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| {
        format!(
            "Failed to launch '{}' (install yt-dlp or set path in Preferences -> External Tools): {e}",
            bin.display()
        )
    })?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (line_tx, line_rx) = mpsc::channel::<String>();
    let stdout_handle = std::thread::spawn(move || {
        if let Some(so) = stdout {
            let reader = BufReader::new(so);
            for line_res in reader.lines() {
                match line_res {
                    Ok(line) => {
                        if line_tx.send(line).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        warn!("Failed reading yt-dlp stdout line: {e}");
                        break;
                    }
                }
            }
        }
    });
    let stderr_handle = std::thread::spawn(move || {
        let mut buf = String::new();
        if let Some(mut se) = stderr
            && let Err(e) = se.read_to_string(&mut buf)
        {
            warn!("Failed reading yt-dlp stderr stream: {e}");
        }
        buf
    });

    let mut cancelled = false;
    let status = loop {
        while let Ok(line) = line_rx.try_recv() {
            if let Some((frac, detail)) = parse_ytdlp_progress_line(&line) {
                on_progress(frac, &detail);
            }
        }
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            cancelled = true;
            let _ = child.kill();
            break child
                .wait()
                .map_err(|e| format!("Failed waiting for cancelled yt-dlp: {e}"))?;
        }
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if let Ok(line) = line_rx.recv_timeout(Duration::from_millis(40))
                    && let Some((frac, detail)) = parse_ytdlp_progress_line(&line)
                {
                    on_progress(frac, &detail);
                }
            }
            Err(e) => return Err(format!("Failed polling yt-dlp: {e}")),
        }
    };
    while let Ok(line) = line_rx.try_recv() {
        if !cancelled && let Some((frac, detail)) = parse_ytdlp_progress_line(&line) {
            on_progress(frac, &detail);
        }
    }
    if let Err(panic) = stdout_handle.join() {
        warn!("yt-dlp stdout reader thread panicked: {panic:?}");
    }

    let stderr_str = match stderr_handle.join() {
        Ok(s) => s,
        Err(panic) => {
            warn!("yt-dlp stderr reader thread panicked: {panic:?}");
            String::new()
        }
    };
    if cancelled {
        return Err("Download cancelled".to_string());
    }
    if !status.success() {
        let trimmed = stderr_str.trim();
        let target = args.last().copied().unwrap_or("");
        warn!(
            "yt-dlp ({}) download failed (status={status}, target={target:?}): {trimmed}",
            bin.display()
        );
        let detail = stderr_str
            .lines()
            .rfind(|l| !l.trim().is_empty())
            .unwrap_or("unknown error");
        return Err(format!("yt-dlp exited with {status}: {detail}"));
    }
    Ok(())
}

pub(crate) fn metadata_fetch_args(url: &str) -> Vec<&str> {
    if extract_youtube_video_id(url).is_some() {
        vec!["--dump-single-json", "--no-playlist", "--no-warnings", url]
    } else {
        vec!["--dump-single-json", "--flat-playlist", "--no-warnings", url]
    }
}

pub fn fetch_ytdlp_metadata(
    cfg: &YtdlpConfig,
    url: &str,
) -> Result<Vec<YtdlpTrackEntry>, String> {
    debug!("Fetching yt-dlp metadata for {url}");
    let args = metadata_fetch_args(url);
    let stdout = run_ytdlp_command(cfg, &args)?;
    let entries = parse_ytdlp_metadata_json(&stdout, url)?;
    debug!("Parsed {} yt-dlp metadata entry/entries for {url}", entries.len());
    Ok(entries)
}

fn unique_dest_path(dest_dir: &Path, stem: &str, ext: &str) -> Result<PathBuf, String> {
    let first = dest_dir.join(format!("{stem}.{ext}"));
    if !first.exists() {
        return Ok(first);
    }
    for idx in 2..=9999_u32 {
        let cand = dest_dir.join(format!("{stem} ({idx}).{ext}"));
        if !cand.exists() {
            return Ok(cand);
        }
    }
    Err(format!(
        "Could not allocate unique filename for '{stem}.{ext}' in '{}' after 9999 suffixes",
        dest_dir.display()
    ))
}

fn download_ytdlp_clip_atomically(
    cfg: &YtdlpConfig,
    _mpv_available: bool,
    url: &str,
    dest_dir: &Path,
    dest_stem: &str,
    tmp_tag: &str,
    cancel: Option<&AtomicBool>,
    on_progress: &mut dyn FnMut(Option<f32>, &str),
) -> Result<PathBuf, String> {
    let ffmpeg_bin = rb_core::tools::resolve_tool_binary_checked("ffmpeg", None)
        .map_err(|e| format!("FFmpeg is required for yt-dlp media download/muxing: {e}"))?;
    let ffmpeg_loc = ffmpeg_bin.to_string_lossy().into_owned();

    std::fs::create_dir_all(dest_dir)
        .map_err(|e| format!("Failed to create destination folder: {e}"))?;

    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_dir = dest_dir.join(format!(".tmp_{tmp_tag}_{}_{seq}", std::process::id()));
    std::fs::create_dir_all(&tmp_dir)
        .map_err(|e| format!("Failed to create YouTube temp directory: {e}"))?;
    struct TmpCleanup(PathBuf);
    impl Drop for TmpCleanup {
        fn drop(&mut self) {
            if let Err(e) = std::fs::remove_dir_all(&self.0)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                debug!(
                    "Failed cleaning up yt-dlp temp dir '{}': {e}",
                    self.0.display()
                );
            }
        }
    }
    let _cleanup = TmpCleanup(tmp_dir.clone());

    let effective_mode = cfg.media_mode;
    let out_tmpl = tmp_dir.join("clip.%(ext)s").to_string_lossy().into_owned();
    let video_fmt = cfg.preferred_quality.download_format_selector();
    let audio_fmt = cfg.audio_format.ytdlp_audio_format();

    let mut args: Vec<&str> = Vec::with_capacity(20);
    let expected_ext: &str;
    match effective_mode {
        YtdlpMediaMode::VideoAndAudio => {
            expected_ext = "mkv";
            args.extend([
                "-f",
                &video_fmt,
                "--merge-output-format",
                "mkv",
            ]);
        }
        YtdlpMediaMode::AudioOnly => {
            expected_ext = cfg.audio_format.ext();
            args.extend([
                "-x",
                "--audio-format",
                audio_fmt,
                "--audio-quality",
                "0",
            ]);
        }
    }
    args.extend([
        "--no-playlist",
        "--no-warnings",
        "--no-mtime",
        "--newline",
        "--progress-template",
        "download:SONDE_DL|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress._percent_str)s",
        "--retries",
        "3",
        "--fragment-retries",
        "3",
        "--ffmpeg-location",
        &ffmpeg_loc,
        "-o",
        &out_tmpl,
        url,
    ]);

    run_ytdlp_download_with_progress(cfg, &args, cancel, on_progress)?;

    let rd = std::fs::read_dir(&tmp_dir).map_err(|e| {
        format!(
            "Failed reading yt-dlp temp directory '{}': {e}",
            tmp_dir.display()
        )
    })?;
    let mut candidates: Vec<PathBuf> = Vec::new();
    for entry_res in rd {
        match entry_res {
            Ok(entry) => {
                let p = entry.path();
                if p.is_file()
                    && p.file_stem().and_then(|s| s.to_str()) == Some("clip")
                    && !matches!(
                        p.extension().and_then(|e| e.to_str()),
                        Some("part" | "ytdl" | "tmp")
                    )
                {
                    candidates.push(p);
                }
            }
            Err(e) => {
                warn!("Failed reading entry in yt-dlp temp dir '{}': {e}", tmp_dir.display());
            }
        }
    }
    let produced = candidates
        .iter()
        .find(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case(expected_ext))
        })
        .cloned()
        .ok_or_else(|| {
            if candidates.is_empty() {
                "yt-dlp produced no output media file".to_string()
            } else {
                let found: Vec<String> = candidates
                    .iter()
                    .filter_map(|p| p.extension().and_then(|e| e.to_str()).map(str::to_string))
                    .collect();
                format!(
                    "yt-dlp produced unexpected extension {:?} instead of expected .{expected_ext}",
                    found
                )
            }
        })?;

    let final_path = unique_dest_path(dest_dir, dest_stem, expected_ext)?;
    std::fs::rename(&produced, &final_path).map_err(|rename_err| {
        format!(
            "Failed moving downloaded file '{}' into place at '{}': {rename_err}",
            produced.display(),
            final_path.display()
        )
    })?;
    Ok(final_path)
}

/// Downloads and persists a YouTube URL into `dest_dir` (`Artist - Title.<ext>`),
/// either as video+audio (`.mkv`) or audio-only in `cfg.audio_format` (e.g. `.mp3`).
pub fn save_ytdlp_clip_to_folder(
    cfg: &YtdlpConfig,
    mpv_available: bool,
    url: &str,
    dest_dir: &Path,
    artist: &str,
    title: &str,
) -> Result<PathBuf, String> {
    save_ytdlp_clip_to_folder_with_progress(
        cfg,
        mpv_available,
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
    mpv_available: bool,
    url: &str,
    dest_dir: &Path,
    artist: &str,
    title: &str,
    on_progress: &mut dyn FnMut(Option<f32>, &str),
) -> Result<PathBuf, String> {
    save_ytdlp_clip_to_folder_cancellable(
        cfg,
        mpv_available,
        url,
        dest_dir,
        artist,
        title,
        None,
        on_progress,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn save_ytdlp_clip_to_folder_cancellable(
    cfg: &YtdlpConfig,
    mpv_available: bool,
    url: &str,
    dest_dir: &Path,
    artist: &str,
    title: &str,
    cancel: Option<&AtomicBool>,
    on_progress: &mut dyn FnMut(Option<f32>, &str),
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dest_dir)
        .map_err(|e| format!("Failed to create destination folder: {e}"))?;
    let stem = sanitize_clip_stem(artist, title);
    let tmp_tag = extract_youtube_video_id(url).unwrap_or_else(|| "clip".to_string());
    download_ytdlp_clip_atomically(
        cfg,
        mpv_available,
        url,
        dest_dir,
        &stem,
        &tmp_tag,
        cancel,
        on_progress,
    )
}

/// Resolves direct playable stream URLs via `yt-dlp -g` without caching to disk.
pub fn resolve_ytdlp_streams(
    cfg: &YtdlpConfig,
    url: &str,
    mpv_available: bool,
) -> Result<YtdlpResolvedStreams, String> {
    let effective_mode = cfg.effective_media_mode(mpv_available);
    let bin = resolve_ytdlp_binary(&cfg.ytdlp_path);
    match effective_mode {
        YtdlpMediaMode::VideoAndAudio => {
            let fmt = cfg.preferred_quality.download_format_selector();
            info!(
                "Resolving YouTube video+audio streams (bin={}, quality={:?}, js_rt={:?})",
                bin.display(),
                cfg.preferred_quality,
                detect_ytdlp_js_runtime()
            );
            let stdout = run_ytdlp_command(
                cfg,
                &["-f", &fmt, "-g", "--no-playlist", "--no-warnings", url],
            )?;
            parse_ytdlp_stream_urls(&stdout)
        }
        YtdlpMediaMode::AudioOnly => {
            let fmt = "bestaudio/ba[protocol*=m3u8]/best";
            info!(
                "Resolving YouTube audio-only stream (bin={}, js_rt={:?})",
                bin.display(),
                detect_ytdlp_js_runtime()
            );
            let stdout = run_ytdlp_command(
                cfg,
                &["-f", fmt, "-g", "--no-playlist", "--no-warnings", url],
            )?;
            let mut parsed = parse_ytdlp_stream_urls(&stdout)?;
            parsed.video_url = None;
            Ok(parsed)
        }
    }
}

/// Downloads a small cover thumbnail from a resolved YouTube `thumbnail_url` (capped at 4 MB).
pub fn fetch_thumbnail_bytes(url: &str) -> Option<Vec<u8>> {
    let agent = build_http_agent(
        Duration::from_secs(8),
        concat!("Sonde/", env!("CARGO_PKG_VERSION"), " (Desktop Audio Player)"),
    );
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
    if rb_library::image_header::detect_image_mime(&bytes).is_some() {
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
    fn unique_dest_path_avoids_overwriting_existing_files() {
        let tmp = std::env::temp_dir().join(format!("sonde_unique_dest_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let p1 = unique_dest_path(&tmp, "Artist - Track", "mp3").unwrap();
        assert_eq!(p1, tmp.join("Artist - Track.mp3"));
        std::fs::write(&p1, b"x").unwrap();

        let p2 = unique_dest_path(&tmp, "Artist - Track", "mp3").unwrap();
        assert_eq!(p2, tmp.join("Artist - Track (2).mp3"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn metadata_args_use_no_playlist_when_video_id_is_present() {
        let watch_in_list =
            "https://www.youtube.com/watch?v=BcbKoY7XpJE&list=PLbgjLtlwj1Sl4FE8CqL1gKG7gEB5n2Ebd&index=1";
        let args = metadata_fetch_args(watch_in_list);
        assert!(args.contains(&"--no-playlist"));
        assert!(!args.contains(&"--flat-playlist"));

        let pure_playlist =
            "https://www.youtube.com/playlist?list=PLbgjLtlwj1Sl4FE8CqL1gKG7gEB5n2Ebd";
        let pl_args = metadata_fetch_args(pure_playlist);
        assert!(pl_args.contains(&"--flat-playlist"));
        assert!(!pl_args.contains(&"--no-playlist"));
    }
}
