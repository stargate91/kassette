use super::YtdlpCacheLimit;
use super::parse::extract_youtube_video_id;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use tracing::{debug, warn};

/// Checks `cache_dir` for an already downloaded clip for `url` and refreshes its mtime for LRU.
pub fn find_cached_video_file(cache_dir: &Path, url: &str) -> Option<PathBuf> {
    let video_id = extract_youtube_video_id(url)?;
    const EXTS: &[&str] = &["mkv", "mp4", "webm", "m4a", "opus"];
    for ext in EXTS {
        let p = cache_dir.join(format!("{video_id}.{ext}"));
        if p.is_file() {
            match p.metadata() {
                Ok(m) if m.len() > 0 => {
                    match std::fs::OpenOptions::new().write(true).open(&p) {
                        Ok(f) => {
                            if let Err(e) = f.set_modified(SystemTime::now()) {
                                debug!("Failed updating cache mtime for '{}': {e}", p.display());
                            }
                        }
                        Err(e) => {
                            debug!("Failed opening cached clip '{}' for mtime update: {e}", p.display());
                        }
                    }
                    return Some(p);
                }
                Ok(_) => {}
                Err(e) => warn!("Failed reading metadata for cached clip '{}': {e}", p.display()),
            }
        }
    }
    None
}

/// Computes `(cached_file_count, total_bytes)` inside `cache_dir` (ignoring temp folders).
pub fn cache_dir_stats(cache_dir: &Path) -> (usize, u64) {
    let entries = match std::fs::read_dir(cache_dir) {
        Ok(rd) => rd,
        Err(e) => {
            if cache_dir.exists() {
                warn!("Failed to read YouTube cache dir '{}': {e}", cache_dir.display());
            }
            return (0, 0);
        }
    };
    let mut count = 0usize;
    let mut total_bytes = 0u64;
    for res in entries {
        let entry = match res {
            Ok(e) => e,
            Err(e) => {
                warn!("Failed reading YouTube cache entry in '{}': {e}", cache_dir.display());
                continue;
            }
        };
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
    for res in entries {
        let entry = match res {
            Ok(e) => e,
            Err(e) => {
                warn!("Failed reading cache entry during clear in '{}': {e}", cache_dir.display());
                continue;
            }
        };
        let path = entry.path();
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with(".tmp_"))
        {
            if let Err(e) = std::fs::remove_dir_all(&path) {
                warn!("Failed removing YouTube temp dir '{}': {e}", path.display());
            }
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
                warn!(
                    "Failed to clean stale YouTube temp dir '{}': {e}",
                    path.display()
                );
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

pub(super) fn unique_dest_path(dest_dir: &Path, stem: &str, ext: &str) -> PathBuf {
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

#[cfg(test)]
mod tests {
    use super::*;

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
}

