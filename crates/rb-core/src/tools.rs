use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{RwLock, RwLockReadGuard, RwLockWriteGuard};

fn read_lock<'a, T>(lock: &'a RwLock<T>, name: &str) -> RwLockReadGuard<'a, T> {
    lock.read()
        .unwrap_or_else(|poisoned| panic!("Tools RwLock '{name}' poisoned on read: {poisoned}"))
}

fn write_lock<'a, T>(lock: &'a RwLock<T>, name: &str) -> RwLockWriteGuard<'a, T> {
    lock.write()
        .unwrap_or_else(|poisoned| panic!("Tools RwLock '{name}' poisoned on write: {poisoned}"))
}

fn resolve_exe_path() -> Option<PathBuf> {
    match std::env::current_exe() {
        Ok(p) => Some(p),
        Err(e) => {
            tracing::warn!("Failed to determine current executable path while locating external tools: {e}");
            None
        }
    }
}

/// Persisted paths for managed media tools and optional per-binary overrides.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExternalToolsConfig {
    pub tools_dir: String,
    pub ffmpeg_path: String,
    pub ffprobe_path: String,
    pub ytdlp_path: String,
    pub mpv_path: String,
}

static DEFAULT_MANAGED_TOOLS_DIR: RwLock<Option<PathBuf>> = RwLock::new(None);
static PORTABLE_ROOT_DIR: RwLock<Option<PathBuf>> = RwLock::new(None);
static TOOLS_CONFIG: RwLock<ExternalToolsConfig> = RwLock::new(ExternalToolsConfig {
    tools_dir: String::new(),
    ffmpeg_path: String::new(),
    ffprobe_path: String::new(),
    ytdlp_path: String::new(),
    mpv_path: String::new(),
});

/// Registers the default directory where Kassette stores downloaded/managed external CLI tools.
pub fn set_managed_tools_dir(dir: PathBuf) {
    let mut guard = write_lock(&DEFAULT_MANAGED_TOOLS_DIR, "DEFAULT_MANAGED_TOOLS_DIR");
    *guard = Some(dir);
}

/// Applies user-configured external tool overrides (`tools_dir`, `ffmpeg`, `ffprobe`, `yt-dlp`, `libmpv`).
pub fn apply_external_tools_config(cfg: &ExternalToolsConfig) {
    let mut guard = write_lock(&TOOLS_CONFIG, "TOOLS_CONFIG");
    *guard = cfg.clone();
}

/// Registers the portable application root directory when `--portable` mode is active.
pub fn set_portable_root(dir: Option<PathBuf>) {
    let mut guard = write_lock(&PORTABLE_ROOT_DIR, "PORTABLE_ROOT_DIR");
    *guard = dir;
}

/// Returns the portable root directory, if active.
pub fn portable_root() -> Option<PathBuf> {
    read_lock(&PORTABLE_ROOT_DIR, "PORTABLE_ROOT_DIR").clone()
}

/// Returns the effective managed tools directory (user override first, otherwise default).
pub fn managed_tools_dir() -> Option<PathBuf> {
    let custom = read_lock(&TOOLS_CONFIG, "TOOLS_CONFIG")
        .tools_dir
        .trim()
        .to_string();
    if !custom.is_empty() {
        return Some(PathBuf::from(custom));
    }
    read_lock(&DEFAULT_MANAGED_TOOLS_DIR, "DEFAULT_MANAGED_TOOLS_DIR").clone()
}

fn configured_override_for_tool(tool_name: &str) -> Option<String> {
    let stem = tool_name
        .trim()
        .trim_end_matches(".exe")
        .trim_end_matches(".EXE")
        .to_ascii_lowercase();
    let cfg = read_lock(&TOOLS_CONFIG, "TOOLS_CONFIG");
    let val = match stem.as_str() {
        "ffmpeg" => cfg.ffmpeg_path.trim(),
        "ffprobe" => cfg.ffprobe_path.trim(),
        "yt-dlp" => cfg.ytdlp_path.trim(),
        _ => "",
    };
    (!val.is_empty()).then(|| val.to_string())
}

fn configured_mpv_override(names: &[&str]) -> Option<String> {
    let is_mpv_query = names
        .iter()
        .any(|n| n.to_ascii_lowercase().contains("mpv"));
    if !is_mpv_query {
        return None;
    }
    let cfg = read_lock(&TOOLS_CONFIG, "TOOLS_CONFIG");
    let val = cfg.mpv_path.trim();
    (!val.is_empty()).then(|| val.to_string())
}

pub fn platform_exe_name(tool_name: &str) -> String {
    let trimmed = tool_name.trim();
    if cfg!(windows) && !trimmed.to_ascii_lowercase().ends_with(".exe") {
        format!("{trimmed}.exe")
    } else {
        trimmed.to_string()
    }
}

fn candidate_paths_for(bin_name: &str, managed_dir: Option<&Path>, exe_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut out = Vec::with_capacity(4);
    if let Some(dir) = managed_dir {
        out.push(dir.join(bin_name));
    }
    if let Some(dir) = exe_dir {
        out.push(dir.join(bin_name));
        out.push(dir.join("tools").join(bin_name));
        out.push(dir.join("bin").join(bin_name));
    }
    out
}

/// Resolves an external CLI binary in priority order:
/// explicit configuration -> managed tools directory -> executable / `tools/` / `bin/` -> `PATH`.
pub fn resolve_tool_binary(tool_name: &str, configured_path: Option<&str>) -> PathBuf {
    if let Some(custom) = configured_path
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| configured_override_for_tool(tool_name))
    {
        let p = PathBuf::from(custom);
        if !p.is_file() {
            tracing::warn!(
                "Configured binary for '{tool_name}' does not exist or is not a file: {}",
                p.display()
            );
        }
        return p;
    }
    let bin_name = platform_exe_name(tool_name);
    let managed = managed_tools_dir();
    let exe_path = resolve_exe_path();
    let exe_dir = exe_path.as_deref().and_then(Path::parent);
    for candidate in candidate_paths_for(&bin_name, managed.as_deref(), exe_dir) {
        if candidate.is_file() {
            tracing::debug!("Resolved tool '{tool_name}' to {}", candidate.display());
            return candidate;
        }
    }
    tracing::debug!("Resolved tool '{tool_name}' via PATH lookup ({bin_name})");
    PathBuf::from(bin_name)
}

/// Strictly resolves an external CLI binary, failing fast if an explicit override is missing
/// on disk or if the binary cannot be found in managed, executable, or `PATH` directories.
pub fn resolve_tool_binary_checked(
    tool_name: &str,
    configured_path: Option<&str>,
) -> Result<PathBuf, String> {
    if let Some(raw) = configured_path {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.is_file() {
                return Ok(p);
            }
            return Err(format!(
                "Configured binary for '{tool_name}' does not exist on disk: {}",
                p.display()
            ));
        }
    }
    if let Some(custom) = configured_override_for_tool(tool_name) {
        let p = PathBuf::from(&custom);
        if p.is_file() {
            return Ok(p);
        }
        return Err(format!(
            "Configured '{tool_name}' path does not exist on disk: {}",
            p.display()
        ));
    }
    find_existing_tool_binary(tool_name, None).ok_or_else(|| {
        format!(
            "Required external tool '{tool_name}' not found in managed tools, application folder, or PATH"
        )
    })
}

/// Returns the on-disk path of an existing binary if found in config, local folders, or `PATH`.
/// If an explicit path is configured, fails fast instead of silently masking a broken path.
pub fn find_existing_tool_binary(tool_name: &str, configured_path: Option<&str>) -> Option<PathBuf> {
    if let Some(custom) = configured_path
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| configured_override_for_tool(tool_name))
    {
        let p = PathBuf::from(custom);
        if p.is_file() {
            return Some(p);
        }
        tracing::warn!(
            "Configured binary override for '{tool_name}' not found on disk: {}",
            p.display()
        );
        return None;
    }
    let bin_name = platform_exe_name(tool_name);
    let managed = managed_tools_dir();
    let exe_path = resolve_exe_path();
    let exe_dir = exe_path.as_deref().and_then(Path::parent);
    for candidate in candidate_paths_for(&bin_name, managed.as_deref(), exe_dir) {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let p = dir.join(&bin_name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    tracing::debug!("Tool '{tool_name}' ({bin_name}) not found in managed, exe, or PATH directories");
    None
}

/// Searches explicit config, managed tools, executable directories (`./`, `./tools/`, `./bin/`),
/// and `PATH` for a shared library filename (e.g. `libmpv-2.dll`, `libmpv.so.2`).
pub fn find_existing_shared_library(names: &[&str]) -> Option<PathBuf> {
    if let Some(custom) = configured_mpv_override(names) {
        let p = PathBuf::from(custom);
        if p.is_file() {
            return Some(p);
        }
        tracing::warn!(
            "Configured shared library override does not exist on disk: {}",
            p.display()
        );
        return None;
    }
    let managed = managed_tools_dir();
    let exe_path = resolve_exe_path();
    let exe_dir = exe_path.as_deref().and_then(Path::parent);
    for name in names {
        for candidate in candidate_paths_for(name, managed.as_deref(), exe_dir) {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            for name in names {
                let p = dir.join(name);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    tracing::debug!("Shared library {:?} not found in configured, local, or PATH directories", names);
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_configured_then_managed_and_exe_candidates() {
        assert_eq!(
            resolve_tool_binary("ffmpeg", Some("  C:/custom/ffmpeg.exe  ")),
            PathBuf::from("C:/custom/ffmpeg.exe")
        );
        assert!(find_existing_tool_binary("ffmpeg", Some("C:/definitely/missing_ffmpeg_12345.exe")).is_none());

        let bin = platform_exe_name("ffmpeg");
        let managed = PathBuf::from("/app/data/tools");
        let exe = PathBuf::from("/app/bin");
        let cands = candidate_paths_for(&bin, Some(&managed), Some(&exe));
        assert_eq!(cands[0], managed.join(&bin));
        assert_eq!(cands[1], exe.join(&bin));
        assert_eq!(cands[2], exe.join("tools").join(&bin));
        assert_eq!(cands[3], exe.join("bin").join(&bin));
        assert!(find_existing_shared_library(&["definitely_missing_kassette_lib_12345.dll"]).is_none());

        let prev_dir = managed_tools_dir();
        apply_external_tools_config(&ExternalToolsConfig {
            tools_dir: "/custom/kassette_tools".to_string(),
            ffmpeg_path: "/custom/ffmpeg_bin".to_string(),
            ffprobe_path: "/custom/ffprobe_bin".to_string(),
            ytdlp_path: "/custom/ytdlp_bin".to_string(),
            mpv_path: "/custom/libmpv.dll".to_string(),
        });
        assert_eq!(managed_tools_dir(), Some(PathBuf::from("/custom/kassette_tools")));
        assert_eq!(resolve_tool_binary("ffmpeg", None), PathBuf::from("/custom/ffmpeg_bin"));
        assert_eq!(resolve_tool_binary("ffprobe", None), PathBuf::from("/custom/ffprobe_bin"));
        assert_eq!(resolve_tool_binary("yt-dlp", None), PathBuf::from("/custom/ytdlp_bin"));
        apply_external_tools_config(&ExternalToolsConfig::default());
        assert_eq!(managed_tools_dir(), prev_dir);
    }
}

