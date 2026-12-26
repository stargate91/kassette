use crate::http::build_http_agent;
use rb_core::tools::{
    find_existing_shared_library, find_existing_tool_binary, managed_tools_dir, platform_exe_name,
};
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
const MPV_WIN_RELEASES_API: &str =
    "https://api.github.com/repos/shinchiro/mpv-winbuild-cmake/releases/latest";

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
}

pub fn detect_external_tools(
    ytdlp_configured: &str,
    fallback_tools_dir: &Path,
) -> ExternalToolStatus {
    let find_in_fallback = |name: &str| {
        let cand = fallback_tools_dir.join(platform_exe_name(name));
        cand.is_file().then_some(cand)
    };
    let ytdlp = if ytdlp_configured.trim().is_empty() {
        find_in_fallback("yt-dlp").or_else(|| find_existing_tool_binary("yt-dlp", Some(ytdlp_configured)))
    } else {
        find_existing_tool_binary("yt-dlp", Some(ytdlp_configured))
    };
    let mpv_lib = mpv_library_filenames()
        .iter()
        .map(|n| fallback_tools_dir.join(n))
        .find(|p| p.is_file())
        .or_else(|| find_existing_shared_library(mpv_library_filenames()));
    ExternalToolStatus {
        ffmpeg: find_in_fallback("ffmpeg").or_else(|| find_existing_tool_binary("ffmpeg", None)),
        ffprobe: find_in_fallback("ffprobe").or_else(|| find_existing_tool_binary("ffprobe", None)),
        ytdlp,
        mpv_lib,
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

/// Downloads and installs FFmpeg (LGPL build), yt-dlp, and/or libmpv into `tools_dir`.
pub fn install_external_tools(
    tools_dir: &Path,
    need_ffmpeg: bool,
    need_ytdlp: bool,
    need_mpv: bool,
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
    if need_mpv {
        on_status("Downloading libmpv...");
        install_libmpv(&agent, tools_dir)?;
        installed.push("libmpv".to_string());
    }
    Ok(installed)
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
fn install_libmpv(agent: &ureq::Agent, tools_dir: &Path) -> Result<PathBuf, String> {
    #[derive(serde::Deserialize)]
    struct Release {
        assets: Vec<Asset>,
    }
    #[derive(serde::Deserialize)]
    struct Asset {
        name: String,
        browser_download_url: String,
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
    ) {
        let _ = std::fs::remove_file(&archive_path);
        return Err(e);
    }

    let extract_res = extract_libmpv_7z(&archive_path, tools_dir);
    let _ = std::fs::remove_file(&archive_path);
    extract_res?;

    let dll = tools_dir.join("libmpv-2.dll");
    if !dll.is_file() {
        return Err("libmpv-2.dll was not produced after extraction".to_string());
    }
    Ok(dll)
}

#[cfg(target_os = "windows")]
fn extract_libmpv_7z(archive: &Path, tools_dir: &Path) -> Result<(), String> {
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
            .map_err(|e| format!("Failed launching 7z.exe: {e}"))?;
        if out.status.success() && tools_dir.join("libmpv-2.dll").is_file() {
            return Ok(());
        }
    }

    let out = Command::new("tar")
        .creation_flags(CREATE_NO_WINDOW)
        .arg("-xf")
        .arg(archive)
        .arg("-C")
        .arg(tools_dir)
        .arg("--wildcards")
        .arg("*libmpv-2.dll")
        .output()
        .map_err(|e| format!("Failed extracting mpv-dev.7z (install 7-Zip or place libmpv-2.dll in tools/): {e}"))?;
    if !out.status.success() || !tools_dir.join("libmpv-2.dll").is_file() {
        return Err(
            "Could not extract libmpv-2.dll from .7z archive (install 7-Zip or copy libmpv-2.dll manually into the tools folder)."
                .to_string(),
        );
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn install_libmpv(_agent: &ureq::Agent, _tools_dir: &Path) -> Result<PathBuf, String> {
    Err("Install libmpv via your OS package manager (e.g. `apt install libmpv2` or `brew install mpv`).".to_string())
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

