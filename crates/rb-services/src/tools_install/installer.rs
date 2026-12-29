use crate::http::build_http_agent;
#[cfg(target_os = "windows")]
use rb_core::tools::find_existing_tool_binary;
use rb_core::tools::platform_exe_name;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tracing::{debug, info, warn};

const YTDLP_WIN_URL: &str =
    "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe";
const YTDLP_LINUX_URL: &str =
    "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_linux";
const YTDLP_MAC_URL: &str =
    "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_macos";

const FFMPEG_WIN_LGPL_ZIP_URL: &str =
    "https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-lgpl.zip";
const FFMPEG_LINUX_LGPL_TAR_URL: &str =
    "https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-linux64-lgpl.tar.xz";
#[cfg(target_os = "windows")]
const MPV_WIN_RELEASES_API: &str =
    "https://api.github.com/repos/shinchiro/mpv-winbuild-cmake/releases/latest";

fn remove_temp_file_logged(path: &Path) {
    if let Err(e) = std::fs::remove_file(path)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        debug!("Failed to remove temp file '{}': {e}", path.display());
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolsInstallOutcome {
    pub installed: Vec<String>,
    pub errors: Vec<String>,
}

fn download_url_to_file(
    agent: &ureq::Agent,
    url: &str,
    dest: &Path,
    max_bytes: u64,
    cancel: Option<&AtomicBool>,
    mut on_bytes: impl FnMut(u64, Option<u64>),
) -> Result<u64, String> {
    if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
        return Err("Download cancelled".to_string());
    }
    debug!("Downloading external tool from {url} -> {}", dest.display());
    let mut resp = agent
        .get(url)
        .call()
        .map_err(|e| format!("Download failed for {url}: {e}"))?;
    let content_len = resp
        .headers()
        .get("Content-Length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .filter(|&n| n > 0);
    let part = dest.with_extension("part");
    {
        let mut reader = resp.body_mut().as_reader();
        let mut out = File::create(&part)
            .map_err(|e| format!("Failed creating {}: {e}", part.display()))?;
        let mut buf = vec![0_u8; 64 * 1024];
        let mut total = 0_u64;
        let mut last_notify = Instant::now() - Duration::from_secs(1);
        loop {
            if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
                drop(out);
                remove_temp_file_logged(&part);
                return Err("Download cancelled".to_string());
            }
            let n = Read::read(&mut reader, &mut buf)
                .map_err(|e| format!("Read failed while downloading {url}: {e}"))?;
            if n == 0 {
                break;
            }
            total += n as u64;
            if total > max_bytes {
                drop(out);
                remove_temp_file_logged(&part);
                return Err(format!("Download exceeded {} MB limit", max_bytes / (1024 * 1024)));
            }
            out.write_all(&buf[..n])
                .map_err(|e| format!("Write failed for {}: {e}", part.display()))?;
            if last_notify.elapsed() >= Duration::from_millis(120) {
                last_notify = Instant::now();
                on_bytes(total, content_len);
            }
        }
        out.flush()
            .map_err(|e| format!("Flush failed for {}: {e}", part.display()))?;
        on_bytes(total, content_len);
    }
    if dest.exists() {
        remove_temp_file_logged(dest);
    }
    std::fs::rename(&part, dest)
        .map_err(|e| format!("Failed saving {}: {e}", dest.display()))?;
    let meta = std::fs::metadata(dest)
        .map_err(|e| format!("Failed inspecting {}: {e}", dest.display()))?;
    info!("Downloaded {} ({} bytes) -> {}", url, meta.len(), dest.display());
    Ok(meta.len())
}

#[cfg(unix)]
fn make_executable(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = std::fs::metadata(path)
        .map_err(|e| format!("Failed reading permissions for {}: {e}", path.display()))?
        .permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(path, perms)
        .map_err(|e| format!("Failed setting executable bit on {}: {e}", path.display()))
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> Result<(), String> {
    Ok(())
}

fn install_ytdlp(
    agent: &ureq::Agent,
    tools_dir: &Path,
    cancel: Option<&AtomicBool>,
    mut on_bytes: impl FnMut(u64, Option<u64>),
) -> Result<PathBuf, String> {
    let url = if cfg!(target_os = "windows") {
        YTDLP_WIN_URL
    } else if cfg!(target_os = "macos") {
        YTDLP_MAC_URL
    } else {
        YTDLP_LINUX_URL
    };
    let dest = tools_dir.join(platform_exe_name("yt-dlp"));
    let size = download_url_to_file(agent, url, &dest, 80 * 1024 * 1024, cancel, &mut on_bytes)?;
    if size < 100 * 1024 {
        let _ = std::fs::remove_file(&dest);
        return Err("Downloaded yt-dlp binary looks incomplete or invalid".to_string());
    }
    #[cfg(target_os = "windows")]
    {
        let hdr = std::fs::read(&dest).map_err(|e| format!("Failed verifying yt-dlp.exe: {e}"))?;
        if !hdr.starts_with(b"MZ") {
            let _ = std::fs::remove_file(&dest);
            return Err("Downloaded yt-dlp.exe is not a valid Windows executable".to_string());
        }
    }
    make_executable(&dest)?;
    Ok(dest)
}

#[cfg(target_os = "windows")]
fn extract_ffmpeg_archive(archive: &Path, tools_dir: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let archive_escaped = archive.to_string_lossy().replace('\'', "''");
    let dest_escaped = tools_dir.to_string_lossy().replace('\'', "''");
    let script = format!(
        "Add-Type -AssemblyName System.IO.Compression.FileSystem; \
         $z = [System.IO.Compression.ZipFile]::OpenRead('{archive_escaped}'); \
         try {{ \
           foreach ($e in $z.Entries) {{ \
             if ($e.FullName -match '[/\\\\]bin[/\\\\](ffmpeg|ffprobe)\\.exe$') {{ \
               $target = Join-Path '{dest_escaped}' $Matches[0].Split('/')[-1].Split('\\')[-1]; \
               [System.IO.Compression.ZipFileExtensions]::ExtractToFile($e, $target, $true); \
             }} \
           }} \
         }} finally {{ $z.Dispose() }}"
    );
    let out = Command::new("powershell")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .map_err(|e| format!("Failed launching PowerShell zip extractor: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        warn!(
            "PowerShell FFmpeg zip extraction failed (status={}): {}",
            out.status,
            stderr.trim()
        );
        return Err(format!("Failed extracting FFmpeg zip ({}): {}", out.status, stderr.trim()));
    }
    let ffmpeg_dest = tools_dir.join("ffmpeg.exe");
    let ffprobe_dest = tools_dir.join("ffprobe.exe");
    if !ffmpeg_dest.is_file() || !ffprobe_dest.is_file() {
        return Err("FFmpeg zip did not contain bin/ffmpeg.exe and bin/ffprobe.exe".to_string());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn extract_ffmpeg_archive(archive: &Path, tools_dir: &Path) -> Result<(), String> {
    let out = Command::new("tar")
        .args(["-xJf"])
        .arg(archive)
        .args(["--wildcards", "--strip-components=2", "-C"])
        .arg(tools_dir)
        .args(["*/bin/ffmpeg", "*/bin/ffprobe"])
        .output()
        .map_err(|e| format!("Failed running tar extractor: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("Failed extracting FFmpeg archive: {}", stderr.trim()));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn extract_ffmpeg_archive(_archive: &Path, _tools_dir: &Path) -> Result<(), String> {
    Err("Automatic FFmpeg download is not bundled on macOS; install via `brew install ffmpeg`.".to_string())
}

fn install_ffmpeg(
    agent: &ureq::Agent,
    tools_dir: &Path,
    cancel: Option<&AtomicBool>,
    mut on_phase: impl FnMut(Option<(u64, Option<u64>)>),
) -> Result<(), String> {
    let (url, ext) = if cfg!(target_os = "windows") {
        (FFMPEG_WIN_LGPL_ZIP_URL, "zip")
    } else if cfg!(target_os = "linux") {
        (FFMPEG_LINUX_LGPL_TAR_URL, "tar.xz")
    } else {
        return Err(
            "Automatic FFmpeg installer supports Windows/Linux; on macOS run `brew install ffmpeg`."
                .to_string(),
        );
    };
    let archive_path = tools_dir.join(format!("ffmpeg-lgpl.{ext}"));
    let dl_res = download_url_to_file(
        agent,
        url,
        &archive_path,
        250 * 1024 * 1024,
        cancel,
        |bytes, total| on_phase(Some((bytes, total))),
    );
    if let Err(e) = dl_res {
        remove_temp_file_logged(&archive_path);
        return Err(e);
    }
    on_phase(None);
    let ext_res = extract_ffmpeg_archive(&archive_path, tools_dir);
    remove_temp_file_logged(&archive_path);
    ext_res
}

fn format_download_status(tool: &str, bytes: u64, total: Option<u64>) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if let Some(tot) = total.filter(|&t| t > 0) {
        let pct = ((bytes as f64 / tot as f64) * 100.0).clamp(0.0, 100.0);
        let tot_mb = tot as f64 / (1024.0 * 1024.0);
        format!("Downloading {tool}... {pct:.0}% ({mb:.1} / {tot_mb:.1} MB)")
    } else {
        format!("Downloading {tool}... {mb:.1} MB")
    }
}

/// Downloads and installs missing FFmpeg (LGPL), yt-dlp, and/or libmpv into `tools_dir`
/// independently so a single transient failure does not block the other tools.
pub fn install_external_tools_resilient(
    tools_dir: &Path,
    need_ffmpeg: bool,
    need_ytdlp: bool,
    need_mpv: bool,
    cancel: Option<&AtomicBool>,
    mut on_progress: impl FnMut(Option<f32>, &str),
) -> ToolsInstallOutcome {
    let mut outcome = ToolsInstallOutcome::default();
    if let Err(e) = std::fs::create_dir_all(tools_dir) {
        outcome
            .errors
            .push(format!("Failed creating {}: {e}", tools_dir.display()));
        return outcome;
    }
    let total_steps = usize::from(need_ytdlp) + usize::from(need_ffmpeg) + usize::from(need_mpv);
    if total_steps == 0 {
        return outcome;
    }

    let agent = build_http_agent(
        Duration::from_secs(180),
        concat!("Sonde/", env!("CARGO_PKG_VERSION"), " (Desktop Audio Player)"),
    );
    let mut step = 0_usize;

    let step_frac = |step_idx: usize, sub: f32| -> f32 {
        ((step_idx as f32 + sub.clamp(0.0, 1.0)) / total_steps as f32).clamp(0.0, 1.0)
    };

    if need_ytdlp && !cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
        on_progress(Some(step_frac(step, 0.0)), "Downloading yt-dlp...");
        match install_ytdlp(&agent, tools_dir, cancel, |bytes, total| {
            let sub = total.map_or(0.5, |t| (bytes as f32 / t as f32).clamp(0.0, 0.95));
            on_progress(
                Some(step_frac(step, sub)),
                &format_download_status("yt-dlp", bytes, total),
            );
        }) {
            Ok(_) => outcome.installed.push("yt-dlp".to_string()),
            Err(e) => {
                warn!("yt-dlp install failed: {e}");
                outcome.errors.push(format!("yt-dlp: {e}"));
            }
        }
        step += 1;
    }

    if need_ffmpeg && !cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
        on_progress(
            Some(step_frac(step, 0.0)),
            "Downloading FFmpeg + FFprobe (LGPL)...",
        );
        match install_ffmpeg(&agent, tools_dir, cancel, |phase| match phase {
            Some((bytes, total)) => {
                let sub = total.map_or(0.45, |t| (bytes as f32 / t as f32) * 0.85);
                on_progress(
                    Some(step_frac(step, sub)),
                    &format_download_status("FFmpeg + FFprobe", bytes, total),
                );
            }
            None => {
                on_progress(
                    Some(step_frac(step, 0.9)),
                    "Extracting FFmpeg + FFprobe...",
                );
            }
        }) {
            Ok(()) => outcome.installed.push("FFmpeg + FFprobe".to_string()),
            Err(e) => {
                warn!("FFmpeg install failed: {e}");
                outcome.errors.push(format!("FFmpeg: {e}"));
            }
        }
        step += 1;
    }

    if need_mpv && !cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
        on_progress(Some(step_frac(step, 0.0)), "Downloading libmpv...");
        match install_libmpv(&agent, tools_dir, cancel, |phase| match phase {
            Some((bytes, total)) => {
                let sub = total.map_or(0.45, |t| (bytes as f32 / t as f32) * 0.85);
                on_progress(
                    Some(step_frac(step, sub)),
                    &format_download_status("libmpv", bytes, total),
                );
            }
            None => {
                on_progress(Some(step_frac(step, 0.9)), "Extracting libmpv...");
            }
        }) {
            Ok(_) => outcome.installed.push("libmpv".to_string()),
            Err(e) => {
                warn!("libmpv install failed: {e}");
                outcome.errors.push(format!("libmpv: {e}"));
            }
        }
    }

    outcome
}

/// Downloads and installs FFmpeg (LGPL build), yt-dlp, and/or libmpv into `tools_dir`.
pub fn install_external_tools(
    tools_dir: &Path,
    need_ffmpeg: bool,
    need_ytdlp: bool,
    need_mpv: bool,
    mut on_status: impl FnMut(&str),
) -> Result<Vec<String>, String> {
    let outcome = install_external_tools_resilient(
        tools_dir,
        need_ffmpeg,
        need_ytdlp,
        need_mpv,
        None,
        |_, msg| on_status(msg),
    );
    if outcome.errors.is_empty() {
        Ok(outcome.installed)
    } else {
        Err(outcome.errors.join("; "))
    }
}

#[cfg(target_os = "windows")]
fn find_7z_binary() -> Option<PathBuf> {
    if let Some(p) = find_existing_tool_binary("7z", None) {
        return Some(p);
    }
    for cand in [
        r"C:\Program Files\7-Zip\7z.exe",
        r"C:\Program Files (x86)\7-Zip\7z.exe",
    ] {
        let p = PathBuf::from(cand);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn install_libmpv(
    agent: &ureq::Agent,
    tools_dir: &Path,
    cancel: Option<&AtomicBool>,
    mut on_phase: impl FnMut(Option<(u64, Option<u64>)>),
) -> Result<PathBuf, String> {
    #[derive(serde::Deserialize)]
    struct Release {
        assets: Vec<Asset>,
    }
    #[derive(serde::Deserialize)]
    struct Asset {
        name: String,
        browser_download_url: String,
    }

    if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
        return Err("Download cancelled".to_string());
    }
    let body: String = agent
        .get(MPV_WIN_RELEASES_API)
        .call()
        .map_err(|e| format!("Failed querying libmpv release metadata: {e}"))?
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("Failed reading libmpv release JSON: {e}"))?;
    let rel: Release =
        serde_json::from_str(&body).map_err(|e| format!("Invalid libmpv release JSON: {e}"))?;
    let asset = rel
        .assets
        .iter()
        .find(|a| {
            a.name.starts_with("mpv-dev-x86_64-")
                && !a.name.contains("-v3-")
                && a.name.ends_with(".7z")
        })
        .or_else(|| {
            rel.assets
                .iter()
                .find(|a| a.name.starts_with("mpv-dev-x86_64") && a.name.ends_with(".7z"))
        })
        .ok_or_else(|| "No mpv-dev-x86_64 .7z asset found in latest release".to_string())?;

    let archive_path = tools_dir.join("mpv-dev.7z");
    if let Err(e) = download_url_to_file(
        agent,
        &asset.browser_download_url,
        &archive_path,
        250 * 1024 * 1024,
        cancel,
        |bytes, total| on_phase(Some((bytes, total))),
    ) {
        remove_temp_file_logged(&archive_path);
        return Err(e);
    }

    on_phase(None);
    let extract_res = extract_libmpv_7z(&archive_path, tools_dir);
    remove_temp_file_logged(&archive_path);
    extract_res?;

    let dll = tools_dir.join("libmpv-2.dll");
    if !dll.is_file() {
        return Err("libmpv-2.dll was not produced after extraction".to_string());
    }
    Ok(dll)
}

#[cfg(target_os = "windows")]
fn extract_libmpv_with_sevenz_rust(archive: &Path, tools_dir: &Path) -> Result<bool, String> {
    let dest = tools_dir.join("libmpv-2.dll");
    let part = tools_dir.join("libmpv-2.dll.part");
    let mut found = false;
    let res = sevenz_rust2::decompress_file_with_extract_fn(archive, tools_dir, |entry, reader, _| {
        if entry.is_directory() {
            return Ok(true);
        }
        let is_target = Path::new(entry.name())
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("libmpv-2.dll"));
        if !is_target {
            return Ok(true);
        }
        let mut out = File::create(&part)?;
        std::io::copy(reader, &mut out)?;
        out.flush()?;
        found = true;
        // Stop iterating once libmpv-2.dll has been extracted.
        Ok(false)
    });
    if let Err(e) = res {
        remove_temp_file_logged(&part);
        return Err(format!("Built-in 7z extractor failed: {e}"));
    }
    if !found || !part.is_file() {
        remove_temp_file_logged(&part);
        return Ok(false);
    }
    if dest.exists() {
        remove_temp_file_logged(&dest);
    }
    std::fs::rename(&part, &dest)
        .map_err(|e| format!("Failed saving {}: {e}", dest.display()))?;
    Ok(true)
}

#[cfg(target_os = "windows")]
fn extract_libmpv_7z(archive: &Path, tools_dir: &Path) -> Result<(), String> {
    match extract_libmpv_with_sevenz_rust(archive, tools_dir) {
        Ok(true) => {
            info!("Extracted libmpv-2.dll via built-in sevenz-rust2 into {}", tools_dir.display());
            return Ok(());
        }
        Ok(false) => {
            warn!("Built-in 7z extractor did not find libmpv-2.dll in '{}'", archive.display());
        }
        Err(e) => {
            warn!("Built-in 7z extraction failed, trying external fallbacks: {e}");
        }
    }

    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    if let Some(seven_z) = find_7z_binary() {
        let out = Command::new(&seven_z)
            .creation_flags(CREATE_NO_WINDOW)
            .arg("e")
            .arg(archive)
            .arg(format!("-o{}", tools_dir.display()))
            .args(["libmpv-2.dll", "-r", "-y"])
            .output()
            .map_err(|e| {
                format!(
                    "Failed launching 7-Zip extractor '{}': {e}",
                    seven_z.display()
                )
            })?;
        if out.status.success() && tools_dir.join("libmpv-2.dll").is_file() {
            info!("Extracted libmpv-2.dll via {}", seven_z.display());
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        let detail = if !stderr.trim().is_empty() {
            stderr.trim().to_string()
        } else if !stdout.trim().is_empty() {
            stdout.trim().to_string()
        } else {
            format!("exit {}", out.status)
        };
        return Err(format!(
            "7-Zip ('{}') failed extracting libmpv-2.dll from '{}': {detail}",
            seven_z.display(),
            archive.display()
        ));
    }
    debug!("No 7z binary found; attempting libmpv .7z extraction via tar");

    let out = Command::new("tar")
        .creation_flags(CREATE_NO_WINDOW)
        .arg("-xf")
        .arg(archive)
        .arg("-C")
        .arg(tools_dir)
        .arg("--wildcards")
        .arg("*libmpv-2.dll")
        .output()
        .map_err(|e| {
            warn!("Failed launching tar for mpv-dev.7z: {e}");
            format!("Failed extracting mpv-dev.7z (install 7-Zip or place libmpv-2.dll in tools/): {e}")
        })?;
    if !out.status.success() || !tools_dir.join("libmpv-2.dll").is_file() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        warn!(
            "tar extraction of mpv-dev.7z failed (status={}): stderr={:?}, stdout={:?}",
            out.status,
            stderr.trim(),
            stdout.trim()
        );
        let detail = stderr.trim();
        let detail_suffix = if detail.is_empty() {
            format!("exit {}", out.status)
        } else {
            format!("exit {}: {detail}", out.status)
        };
        return Err(format!(
            "Could not extract libmpv-2.dll from .7z archive ({detail_suffix}; install 7-Zip or copy libmpv-2.dll manually into the tools folder)."
        ));
    }
    info!("Extracted libmpv-2.dll via tar into {}", tools_dir.display());
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn install_libmpv(
    _agent: &ureq::Agent,
    _tools_dir: &Path,
    _cancel: Option<&AtomicBool>,
    _on_phase: impl FnMut(Option<(u64, Option<u64>)>),
) -> Result<PathBuf, String> {
    Err("Install libmpv via your OS package manager (e.g. `apt install libmpv2` or `brew install mpv`).".to_string())
}

