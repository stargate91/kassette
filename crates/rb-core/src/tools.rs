use std::path::{Path, PathBuf};
use std::sync::RwLock;

static MANAGED_TOOLS_DIR: RwLock<Option<PathBuf>> = RwLock::new(None);
static PORTABLE_ROOT_DIR: RwLock<Option<PathBuf>> = RwLock::new(None);

/// Registers the directory where Kassette stores downloaded/managed external CLI tools.
pub fn set_managed_tools_dir(dir: PathBuf) {
    let mut guard = MANAGED_TOOLS_DIR
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard = Some(dir);
}

/// Registers the portable application root directory when `--portable` mode is active.
pub fn set_portable_root(dir: Option<PathBuf>) {
    let mut guard = PORTABLE_ROOT_DIR
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard = dir;
}

/// Returns the configured portable root directory, if active.
pub fn portable_root() -> Option<PathBuf> {
    PORTABLE_ROOT_DIR
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

/// Returns the configured managed tools directory, if initialized.
pub fn managed_tools_dir() -> Option<PathBuf> {
    MANAGED_TOOLS_DIR
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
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
    if let Some(custom) = configured_path.map(str::trim).filter(|s| !s.is_empty()) {
        return PathBuf::from(custom);
    }
    let bin_name = platform_exe_name(tool_name);
    let managed = managed_tools_dir();
    let exe_path = std::env::current_exe().ok();
    let exe_dir = exe_path.as_deref().and_then(Path::parent);
    for candidate in candidate_paths_for(&bin_name, managed.as_deref(), exe_dir) {
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from(bin_name)
}

/// Returns the on-disk path of an existing binary if found in config, local folders, or `PATH`.
/// If `configured_path` is explicitly set, fails fast instead of silently masking a broken path.
pub fn find_existing_tool_binary(tool_name: &str, configured_path: Option<&str>) -> Option<PathBuf> {
    if let Some(custom) = configured_path.map(str::trim).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(custom);
        return p.is_file().then_some(p);
    }
    let bin_name = platform_exe_name(tool_name);
    let managed = managed_tools_dir();
    let exe_path = std::env::current_exe().ok();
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
    None
}

/// Searches managed tools, executable directories (`./`, `./tools/`, `./bin/`), and `PATH`
/// for a shared library filename (e.g. `libmpv-2.dll`, `libmpv.so.2`).
pub fn find_existing_shared_library(names: &[&str]) -> Option<PathBuf> {
    let managed = managed_tools_dir();
    let exe_path = std::env::current_exe().ok();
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
    }
}

