use rb_core::Track;
use rb_titlefmt::TitleFormat;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Computes the target path for a File Operations rename/move using a compiled `TitleFormat` pattern.
pub fn preview_target_path(track: &Track, base_dir: &Path, pattern: &TitleFormat) -> PathBuf {
    let raw = pattern.evaluate(track);
    let mut segments: Vec<String> = raw
        .split(['/', '\\'])
        .map(sanitize_filename)
        .filter(|s| !s.is_empty())
        .collect();
    let mut out = base_dir.to_path_buf();
    if let Some(last) = segments.pop() {
        for seg in segments {
            out.push(seg);
        }
        let mut final_name = last;
        if let Some(ext) = track.path.extension().and_then(|e| e.to_str())
            && !final_name
                .to_ascii_lowercase()
                .ends_with(&format!(".{}", ext.to_ascii_lowercase()))
        {
            final_name.push('.');
            final_name.push_str(ext);
        }
        out.push(final_name);
    }
    out
}

/// Returns the indices of target paths that collide with another item in `targets`.
pub fn find_target_collisions(targets: &[PathBuf]) -> HashSet<usize> {
    let mut seen: HashMap<String, usize> = HashMap::with_capacity(targets.len());
    let mut colliding = HashSet::new();
    for (idx, p) in targets.iter().enumerate() {
        let raw = p.to_string_lossy();
        let key = if cfg!(any(windows, target_os = "macos")) {
            raw.to_ascii_lowercase()
        } else {
            raw.into_owned()
        };
        if let Some(&first_idx) = seen.get(&key) {
            colliding.insert(first_idx);
            colliding.insert(idx);
        } else {
            seen.insert(key, idx);
        }
    }
    colliding
}

fn is_case_only_rename(src: &Path, dest: &Path) -> bool {
    if !cfg!(any(windows, target_os = "macos")) {
        return false;
    }
    match (src.parent(), dest.parent(), src.file_name(), dest.file_name()) {
        (Some(sp), Some(dp), Some(sf), Some(df)) => {
            sp.to_string_lossy().eq_ignore_ascii_case(&dp.to_string_lossy())
                && sf.to_string_lossy().eq_ignore_ascii_case(&df.to_string_lossy())
        }
        _ => false,
    }
}

fn is_cross_device_error(err: &std::io::Error) -> bool {
    if err.kind() == std::io::ErrorKind::CrossesDevices {
        return true;
    }
    #[cfg(windows)]
    if err.raw_os_error() == Some(17) {
        return true;
    }
    #[cfg(unix)]
    if err.raw_os_error() == Some(18) {
        return true;
    }
    false
}

/// Renames or moves `src` to `dest` (creating parent directories if needed), refusing to overwrite
/// a distinct existing file at `dest`.
pub fn move_track_file(src: &Path, dest: &Path) -> std::io::Result<()> {
    if src == dest {
        return Ok(());
    }
    if dest.exists() && !is_case_only_rename(src, dest) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            format!("destination file already exists: {}", dest.display()),
        ));
    }
    if let Some(parent) = dest.parent()
        && let Err(e) = std::fs::create_dir_all(parent)
    {
        tracing::warn!(
            "Failed to create target directory '{}': {e}",
            parent.display()
        );
        return Err(std::io::Error::new(
            e.kind(),
            format!("failed to create directory '{}': {e}", parent.display()),
        ));
    }
    match std::fs::rename(src, dest) {
        Ok(()) => Ok(()),
        Err(err) if is_cross_device_error(&err) => {
            // Stage copy into a sibling temporary file, sync_all, and atomically rename onto dest.
            let parent = dest.parent().unwrap_or_else(|| Path::new("."));
            let tmp_name = format!(".kassette_move_{}_{}.tmp", std::process::id(), crate::now_unix_secs());
            let tmp_dest = parent.join(tmp_name);
            let copy_res = (|| -> std::io::Result<()> {
                let mut reader = std::fs::File::open(src)?;
                let mut writer = std::fs::File::create(&tmp_dest)?;
                std::io::copy(&mut reader, &mut writer)?;
                writer.sync_all()?;
                Ok(())
            })();
            if let Err(copy_err) = copy_res {
                tracing::warn!(
                    "Failed cross-device copy from '{}' to '{}': {copy_err}",
                    src.display(),
                    tmp_dest.display()
                );
                let _ = std::fs::remove_file(&tmp_dest);
                return Err(std::io::Error::new(
                    copy_err.kind(),
                    format!(
                        "failed copying '{}' to '{}': {copy_err}",
                        src.display(),
                        dest.display()
                    ),
                ));
            }
            if let Err(rename_err) = std::fs::rename(&tmp_dest, dest) {
                let _ = std::fs::remove_file(&tmp_dest);
                return Err(std::io::Error::new(
                    rename_err.kind(),
                    format!(
                        "failed finalizing moved file '{}': {rename_err}",
                        dest.display()
                    ),
                ));
            }
            if let Err(rm_err) = std::fs::remove_file(src) {
                if let Err(cleanup_err) = std::fs::remove_file(dest) {
                    tracing::warn!(
                        "Failed to roll back moved file '{}' after source delete failure ({rm_err}): {cleanup_err}",
                        dest.display()
                    );
                }
                return Err(std::io::Error::new(
                    rm_err.kind(),
                    format!(
                        "failed removing source '{}' after move: {rm_err}",
                        src.display()
                    ),
                ));
            }
            Ok(())
        }
        Err(err) => {
            tracing::warn!(
                "Failed to move/rename '{}' to '{}': {err}",
                src.display(),
                dest.display()
            );
            Err(std::io::Error::new(
                err.kind(),
                format!(
                    "failed moving '{}' to '{}': {err}",
                    src.display(),
                    dest.display()
                ),
            ))
        }
    }
}

pub fn sanitize_filename(name: &str) -> String {
    name.trim()
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect::<String>()
        .trim_end_matches('.')
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap, TrackId};

    #[test]
    fn preview_target_path_sanitizes_invalid_chars() {
        let mut tags = TagMap::new();
        tags.add("ARTIST", "AC/DC");
        tags.add("ALBUM", "Who Made Who?");
        tags.add("TRACKNUMBER", "1");
        tags.add("TITLE", "Who Made Who: Extended");
        let track = Track {
            id: TrackId(1),
            path: PathBuf::from("/tmp/01.flac"),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 0,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties::default(),
            replay_gain: ReplayGainInfo::default(),
            tags,
            rating: None,
            play_count: 0,
            in_library: true,
        };
        let tf = TitleFormat::compile("%artist%/%album%/%tracknumber% - %title%").unwrap();
        let dest = preview_target_path(&track, Path::new("/out"), &tf);
        let s = dest.to_string_lossy();
        assert!(s.ends_with(".flac"));
        assert!(!s.contains('?'));
    }
}

