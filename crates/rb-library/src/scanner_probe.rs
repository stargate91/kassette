use crate::cue;
use crate::metadata::{is_audio_file, read_track_metadata};
use rayon::prelude::*;
use rb_core::{AudioProperties, Track, TrackId};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, UNIX_EPOCH};
use tracing::warn;

pub(crate) enum ScanItem {
    Skipped(Option<(String, i64, TrackId)>),
    Parsed(Result<Track, String>),
}

pub(crate) struct DiscoveredScanInputs {
    pub(crate) audio_files: Vec<PathBuf>,
    pub(crate) cue_backed_paths: HashSet<PathBuf>,
    pub(crate) all_cue_tracks: Vec<Track>,
    pub(crate) reconcile_live_roots: Vec<PathBuf>,
    pub(crate) unreadable_dirs: Vec<PathBuf>,
    pub(crate) dir_errors: usize,
    pub(crate) cue_errors: usize,
}

/// Walks `roots`, collects audio/CUE files, parses CUE sheets, and records live reachable roots.
pub(crate) fn discover_scan_inputs(
    roots: &[PathBuf],
    reconcile_missing: bool,
    on_progress: &(dyn Fn(usize, usize, &Path) + Sync),
) -> DiscoveredScanInputs {
    let mut audio_files = Vec::new();
    let mut cue_files = Vec::new();
    let mut reconcile_live_roots = Vec::new();
    let mut unreadable_dirs = Vec::new();
    let mut dir_errors = 0_usize;
    let mut last_discover_emit = Instant::now() - Duration::from_secs(1);

    for root in roots {
        if reconcile_missing && root.is_dir() && std::fs::read_dir(root).is_ok() {
            reconcile_live_roots.push(root.clone());
        }
        on_progress(audio_files.len(), 0, root);
        collect_files_with_progress(
            root,
            &mut audio_files,
            &mut cue_files,
            &mut unreadable_dirs,
            &mut dir_errors,
            &mut |count, cur_path| {
                if last_discover_emit.elapsed() >= Duration::from_millis(60) {
                    last_discover_emit = Instant::now();
                    on_progress(count, 0, cur_path);
                }
            },
        );
    }

    // Deduplicate overlapping inputs (e.g. a newly created folder alongside its child file events).
    let mut seen_audio = HashSet::with_capacity(audio_files.len());
    audio_files.retain(|p| seen_audio.insert(p.clone()));
    let mut seen_cues = HashSet::with_capacity(cue_files.len());
    cue_files.retain(|p| seen_cues.insert(p.clone()));

    // Parse CUE sheets first so we know which companion audio files are CUE-backed (avoiding duplicate album entries).
    let mut all_cue_tracks: Vec<Track> = Vec::new();
    let mut cue_backed_paths: HashSet<PathBuf> = HashSet::new();
    let mut cue_errors = 0_usize;
    for cue_path in &cue_files {
        match cue::parse_cue_file(cue_path) {
            Ok(cue_tracks) => {
                if cue_tracks.is_empty() {
                    warn!("CUE sheet '{}' yielded 0 audio tracks", cue_path.display());
                    cue_errors += 1;
                    continue;
                }
                let mut had_missing = false;
                for ct in cue_tracks {
                    if ct.path.is_file() {
                        cue_backed_paths.insert(ct.path.clone());
                        all_cue_tracks.push(ct);
                    } else {
                        warn!(
                            "CUE sheet '{}' references missing audio file '{}'",
                            cue_path.display(),
                            ct.path.display()
                        );
                        had_missing = true;
                    }
                }
                if had_missing {
                    cue_errors += 1;
                }
            }
            Err(e) => {
                warn!("Failed to parse CUE sheet '{}': {e}", cue_path.display());
                cue_errors += 1;
            }
        }
    }

    DiscoveredScanInputs {
        audio_files,
        cue_backed_paths,
        all_cue_tracks,
        reconcile_live_roots,
        unreadable_dirs,
        dir_errors,
        cue_errors,
    }
}

/// Probes changed/new audio files and CUE companion audio properties in parallel with `rayon`.
pub(crate) fn probe_audio_files_and_cues(
    audio_files: &[PathBuf],
    cue_backed_paths: &HashSet<PathBuf>,
    existing: &HashMap<String, (i64, u64, i64)>,
    collect_ids: bool,
    on_progress: &(dyn Fn(usize, usize, &Path) + Sync),
) -> (Vec<ScanItem>, HashMap<PathBuf, AudioProperties>, usize) {
    let total_files = audio_files.len();
    let scanned_done = AtomicUsize::new(0);
    let last_emit = Mutex::new(Instant::now() - Duration::from_secs(1));
    let emit_progress = |done: usize, p: &Path| {
        if done == total_files
            || last_emit
                .try_lock()
                .ok()
                .is_some_and(|mut t| {
                    if t.elapsed() >= Duration::from_millis(60) {
                        *t = Instant::now();
                        true
                    } else {
                        false
                    }
                })
        {
            on_progress(done, total_files, p);
        }
    };

    let scan_items: Vec<ScanItem> = audio_files
        .par_iter()
        .map(|p| {
            let item = if cue_backed_paths.contains(p) {
                ScanItem::Skipped(None)
            } else {
                let key = p.to_string_lossy();
                let mut skipped_existing = None;
                if let Ok(meta) = std::fs::metadata(p) {
                    let sz = meta.len();
                    let mtime = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_secs() as i64)
                        .unwrap_or(0);
                    if let Some(&(existing_id, ex_sz, ex_mtime)) = existing.get(key.as_ref())
                        && (ex_sz, ex_mtime) == (sz, mtime)
                    {
                        skipped_existing = Some(ScanItem::Skipped(
                            collect_ids.then(|| (key.into_owned(), 0, TrackId(existing_id))),
                        ));
                    }
                }
                match skipped_existing {
                    Some(s) => s,
                    None => ScanItem::Parsed(
                        read_track_metadata(p).map_err(|e| format!("{}: {e}", p.display())),
                    ),
                }
            };
            let done = scanned_done.fetch_add(1, Ordering::Relaxed) + 1;
            emit_progress(done, p);
            item
        })
        .collect();

    let cue_audio_results: Vec<(PathBuf, Result<AudioProperties, String>)> = cue_backed_paths
        .par_iter()
        .map(|p| {
            let res = read_track_metadata(p)
                .map(|t| t.audio)
                .map_err(|e| format!("{e}"));
            (p.clone(), res)
        })
        .collect();
    let mut cue_audio_props: HashMap<PathBuf, AudioProperties> =
        HashMap::with_capacity(cue_audio_results.len());
    let mut cue_prop_errors = 0_usize;
    for (path, res) in cue_audio_results {
        match res {
            Ok(audio) => {
                cue_audio_props.insert(path, audio);
            }
            Err(e) => {
                warn!("Failed to read CUE audio properties '{}': {e}", path.display());
                cue_prop_errors += 1;
            }
        }
    }

    (scan_items, cue_audio_props, cue_prop_errors)
}

fn collect_files_with_progress(
    dir: &Path,
    audio: &mut Vec<PathBuf>,
    cues: &mut Vec<PathBuf>,
    unreadable_dirs: &mut Vec<PathBuf>,
    dir_errors: &mut usize,
    on_found: &mut dyn FnMut(usize, &Path),
) {
    if dir.is_file() {
        if dir
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("cue"))
        {
            cues.push(dir.to_path_buf());
        } else if is_audio_file(dir) {
            audio.push(dir.to_path_buf());
            on_found(audio.len(), dir);
        }
        return;
    }
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) => {
            warn!("Failed to read directory {}: {e}", dir.display());
            unreadable_dirs.push(dir.to_path_buf());
            *dir_errors += 1;
            return;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                warn!("Failed reading directory entry in {}: {e}", dir.display());
                unreadable_dirs.push(dir.to_path_buf());
                *dir_errors += 1;
                continue;
            }
        };
        let path = entry.path();
        let is_dir = match entry.file_type() {
            Ok(ft) => ft.is_dir(),
            Err(e) => {
                warn!("Failed checking file type for {}: {e}", path.display());
                path.is_dir()
            }
        };
        if is_dir {
            collect_files_with_progress(&path, audio, cues, unreadable_dirs, dir_errors, on_found);
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("cue"))
        {
            cues.push(path);
        } else if is_audio_file(&path) {
            audio.push(path.clone());
            on_found(audio.len(), &path);
        }
    }
}

