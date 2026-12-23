use crate::http::build_http_agent;
use rb_core::tools::{find_existing_tool_binary, managed_tools_dir, platform_exe_name};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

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

#[derive(Debug, Clone)]
pub struct ExternalToolStatus {
    pub ffmpeg: Option<PathBuf>,
    pub ffprobe: Option<PathBuf>,
    pub ytdlp: Option<PathBuf>,
    pub tools_dir: PathBuf,
}

impl ExternalToolStatus {
    pub fn has_ffmpeg_pair(&self) -> bool {
        self.ffmpeg.is_some() && self.ffprobe.is_some()
    }

    pub fn has_all_media_tools(&self) -> bool {
        self.has_ffmpeg_pair() && self.ytdlp.is_some()
    }
}

pub fn detect_external_tools(
    ytdlp_configured: &str,
    fallback_tools_dir: &Path,
) -> ExternalToolStatus {
    ExternalToolStatus {
        ffmpeg: find_existing_tool_binary("ffmpeg", None),
        ffprobe: find_existing_tool_binary("ffprobe", None),
        ytdlp: find_existing_tool_binary("yt-dlp", Some(ytdlp_configured)),
        tools_dir: managed_tools_dir().unwrap_or_else(|| fallback_tools_dir.to_path_buf()),
    }
}

fn download_url_to_file(
    agent: &ureq::Agent,
    url: &str,
    dest: &Path,
    max_bytes: u64,
) -> Result<u64, String> {
    let mut resp = agent
        .get(url)
        .call()
        .map_err(|e| format!("Download failed for {url}: {e}"))?;
    let part = dest.with_extension("part");
    {
        let mut reader = resp.body_mut().as_reader();
        let mut out = File::create(&part)
            .map_err(|e| format!("Failed creating {}: {e}", part.display()))?;
        let mut buf = vec![0_u8; 64 * 1024];
        let mut total = 0_u64;
        loop {
            let n = std::io::Read::read(&mut reader, &mut buf)
                .map_err(|e| format!("Read failed while downloading {url}: {e}"))?;
            if n == 0 {
                break;
            }
            total += n as u64;
            if total > max_bytes {
                drop(out);
                let _ = std::fs::remove_file(&part);
                return Err(format!("Download exceeded {} MB limit", max_bytes / (1024 * 1024)));
            }
            out.write_all(&buf[..n])
                .map_err(|e| format!("Write failed for {}: {e}", part.display()))?;
        }
        out.flush()
            .map_err(|e| format!("Flush failed for {}: {e}", part.display()))?;
    }
    if dest.exists() {
        let _ = std::fs::remove_file(dest);
    }
    std::fs::rename(&part, dest)
        .map_err(|e| format!("Failed saving {}: {e}", dest.display()))?;
    let meta = std::fs::metadata(dest)
        .map_err(|e| format!("Failed inspecting {}: {e}", dest.display()))?;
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

fn install_ytdlp(agent: &ureq::Agent, tools_dir: &Path) -> Result<PathBuf, String> {
    let url = if cfg!(target_os = "windows") {
        YTDLP_WIN_URL
    } else if cfg!(target_os = "macos") {
        YTDLP_MAC_URL
    } else {
        YTDLP_LINUX_URL
    };
    let dest = tools_dir.join(platform_exe_name("yt-dlp"));
    let size = download_url_to_file(agent, url, &dest, 80 * 1024 * 1024)?;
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
        return Err(format!("Failed extracting FFmpeg zip: {}", stderr.trim()));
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
        .args([
            "--wildcards",
            "--strip-components=2",
            "-C",
        ])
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

fn install_ffmpeg(agent: &ureq::Agent, tools_dir: &Path) -> Result<(), String> {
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
    let dl_res = download_url_to_file(agent, url, &archive_path, 250 * 1024 * 1024);
    if let Err(e) = dl_res {
        let _ = std::fs::remove_file(&archive_path);
        return Err(e);
    }
    let ext_res = extract_ffmpeg_archive(&archive_path, tools_dir);
    let _ = std::fs::remove_file(&archive_path);
    ext_res
}

/// Downloads and installs FFmpeg (LGPL build) and/or yt-dlp into `tools_dir`.
pub fn install_external_tools(
    tools_dir: &Path,
    need_ffmpeg: bool,
    need_ytdlp: bool,
    mut on_status: impl FnMut(&str),
) -> Result<Vec<String>, String> {
    std::fs::create_dir_all(tools_dir)
        .map_err(|e| format!("Failed creating {}: {e}", tools_dir.display()))?;
    let agent = build_http_agent(
        Duration::from_secs(180),
        "Kassette/0.1 (Desktop Audio Player)",
    );
    let mut installed = Vec::new();
    if need_ytdlp {
        on_status("Downloading yt-dlp...");
        install_ytdlp(&agent, tools_dir)?;
        installed.push("yt-dlp".to_string());
    }
    if need_ffmpeg {
        on_status("Downloading FFmpeg + FFprobe (LGPL)...");
        install_ffmpeg(&agent, tools_dir)?;
        installed.push("FFmpeg + FFprobe".to_string());
    }
    Ok(installed)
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

