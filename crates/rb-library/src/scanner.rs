use crate::db::{decode_db_path, encode_db_path, upsert_track_tx};
use crate::metadata::{is_audio_file, read_track_metadata};
use crate::{LibraryDb, LibraryError, ScanStats, cue};
use rayon::prelude::*;
use rb_core::{AudioProperties, Track, TrackId};
use rusqlite::params;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, UNIX_EPOCH};
use tracing::{info, warn};

enum ScanItem {
    Skipped(Option<(String, i64, TrackId)>),
    Parsed(Result<Track, String>),
}

/// Prepared scan batch computed on a read snapshot + parallel worker pool prior to DB commit.
pub struct PreparedScan {
    stats: ScanStats,
    scan_items: Vec<ScanItem>,
    cue_backed_paths: HashSet<PathBuf>,
    all_cue_tracks: Vec<Track>,
    cue_audio_props: HashMap<PathBuf, AudioProperties>,
    in_library: bool,
    collect_ids: bool,
    reconcile_live_roots: Vec<PathBuf>,
    seen_audio_keys: HashSet<String>,
    seen_cue_keys: HashSet<(String, i64)>,
}

impl LibraryDb {
    /// Scans the given library root directories in parallel with `rayon` and upserts changed tracks as `in_library = true`.
    pub fn scan_directories(&mut self, roots: &[PathBuf]) -> Result<ScanStats, LibraryError> {
        let prepared = self.prepare_scan_directories(roots)?;
        self.commit_prepared_scan(prepared).map(|(s, _)| s)
    }

    pub fn prepare_scan_directories(&self, roots: &[PathBuf]) -> Result<PreparedScan, LibraryError> {
        self.prepare_scan_with_progress(roots, true, false, true, &|_, _, _| {})
    }

    pub fn prepare_scan_directories_with_progress(
        &self,
        roots: &[PathBuf],
        on_progress: &(dyn Fn(usize, usize, &Path) + Sync),
    ) -> Result<PreparedScan, LibraryError> {
        self.prepare_scan_with_progress(roots, true, false, true, on_progress)
    }

    pub fn prepare_scan_paths_collecting_ids(
        &self,
        paths: &[PathBuf],
    ) -> Result<PreparedScan, LibraryError> {
        self.prepare_scan_with_progress(paths, false, true, false, &|_, _, _| {})
    }

    pub fn prepare_scan_paths_with_progress(
        &self,
        paths: &[PathBuf],
        on_progress: &(dyn Fn(usize, usize, &Path) + Sync),
    ) -> Result<PreparedScan, LibraryError> {
        self.prepare_scan_with_progress(paths, false, true, false, on_progress)
    }

    pub fn prepare_scan_library_paths_collecting_ids(
        &self,
        paths: &[PathBuf],
    ) -> Result<PreparedScan, LibraryError> {
        self.prepare_scan_with_progress(paths, true, true, false, &|_, _, _| {})
    }

    pub fn prepare_scan_library_paths_with_progress(
        &self,
        paths: &[PathBuf],
        on_progress: &(dyn Fn(usize, usize, &Path) + Sync),
    ) -> Result<PreparedScan, LibraryError> {
        self.prepare_scan_with_progress(paths, true, true, false, on_progress)
    }

    fn prepare_scan_with_progress(
        &self,
        roots: &[PathBuf],
        in_library: bool,
        collect_ids: bool,
        reconcile_missing: bool,
        on_progress: &(dyn Fn(usize, usize, &Path) + Sync),
    ) -> Result<PreparedScan, LibraryError> {
        let mut audio_files = Vec::new();
        let mut cue_files = Vec::new();
        let mut reconcile_live_roots = Vec::new();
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
                &mut |count, cur_path| {
                    if last_discover_emit.elapsed() >= Duration::from_millis(60) {
                        last_discover_emit = Instant::now();
                        on_progress(count, 0, cur_path);
                    }
                },
            );
        }

        let mut stats = ScanStats {
            files_seen: audio_files.len(),
            ..Default::default()
        };

        // Parse CUE sheets first so we know which companion audio files are CUE-backed (avoiding duplicate album entries).
        let mut all_cue_tracks: Vec<Track> = Vec::new();
        let mut cue_backed_paths: HashSet<PathBuf> = HashSet::new();
        for cue_path in &cue_files {
            match cue::parse_cue_file(cue_path) {
                Ok(cue_tracks) => {
                    for ct in cue_tracks {
                        if ct.path.is_file() {
                            cue_backed_paths.insert(ct.path.clone());
                            all_cue_tracks.push(ct);
                        }
                    }
                }
                Err(e) => {
                    warn!("Failed to parse CUE sheet '{}': {e}", cue_path.display());
                    stats.errors += 1;
                }
            }
        }

        // Load existing (path, subsong=0) -> (id, file_size, modified_unix) to skip unchanged files.
        // When scanning library roots (`in_library == true`), only skip entries already marked `in_library = 1`
        // so previously ad-hoc playlist tracks under a newly added root get promoted cleanly.
        let mut existing: HashMap<String, (i64, u64, i64)> = HashMap::new();
        if audio_files.len() <= 64 {
            let sql = if in_library {
                "SELECT id, file_size, modified_unix FROM tracks WHERE path = ?1 AND subsong_index = 0 AND in_library = 1"
            } else {
                "SELECT id, file_size, modified_unix FROM tracks WHERE path = ?1 AND subsong_index = 0"
            };
            let mut stmt = self.conn.prepare_cached(sql)?;
            for p in &audio_files {
                let db_key = encode_db_path(self.portable_root.as_deref(), p);
                let raw_key = p.to_string_lossy();
                let mut rows = stmt.query_map(params![db_key.as_str()], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)? as u64,
                        row.get::<_, i64>(2)?,
                    ))
                })?;
                if let Some(res) = rows.next() {
                    let (id, sz, mtime) = res?;
                    existing.insert(raw_key.into_owned(), (id, sz, mtime));
                }
            }
        } else {
            let sql = if in_library {
                "SELECT id, path, file_size, modified_unix FROM tracks WHERE subsong_index = 0 AND in_library = 1"
            } else {
                "SELECT id, path, file_size, modified_unix FROM tracks WHERE subsong_index = 0"
            };
            let mut stmt = self.conn.prepare(sql)?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)? as u64,
                    row.get::<_, i64>(3)?,
                ))
            })?;
            for r in rows {
                let (id, p, sz, mtime) = r?;
                let decoded = decode_db_path(self.portable_root.as_deref(), &p);
                existing.insert(decoded.to_string_lossy().into_owned(), (id, sz, mtime));
            }
        }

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
        for (path, res) in cue_audio_results {
            match res {
                Ok(audio) => {
                    cue_audio_props.insert(path, audio);
                }
                Err(e) => {
                    warn!("Failed to read CUE audio properties '{}': {e}", path.display());
                    stats.errors += 1;
                }
            }
        }

        let (seen_audio_keys, seen_cue_keys) = if !reconcile_live_roots.is_empty() {
            let audio_keys: HashSet<String> = audio_files
                .iter()
                .filter(|p| !cue_backed_paths.contains(*p))
                .map(|p| p.to_string_lossy().into_owned())
                .collect();
            let cue_keys: HashSet<(String, i64)> = all_cue_tracks
                .iter()
                .map(|ct| {
                    (
                        ct.path.to_string_lossy().into_owned(),
                        ct.subsong_index.unwrap_or(0) as i64,
                    )
                })
                .collect();
            (audio_keys, cue_keys)
        } else {
            (HashSet::new(), HashSet::new())
        };

        Ok(PreparedScan {
            stats,
            scan_items,
            cue_backed_paths,
            all_cue_tracks,
            cue_audio_props,
            in_library,
            collect_ids,
            reconcile_live_roots,
            seen_audio_keys,
            seen_cue_keys,
        })
    }

    /// Commits a previously prepared scan batch inside a single SQLite transaction.
    pub fn commit_prepared_scan(
        &mut self,
        prepared: PreparedScan,
    ) -> Result<(ScanStats, Vec<TrackId>), LibraryError> {
        let PreparedScan {
            mut stats,
            scan_items,
            cue_backed_paths,
            all_cue_tracks,
            cue_audio_props,
            in_library,
            collect_ids,
            reconcile_live_roots,
            seen_audio_keys,
            seen_cue_keys,
        } = prepared;

        let mut matched: Vec<(String, i64, TrackId)> = if collect_ids {
            Vec::with_capacity(scan_items.len() + all_cue_tracks.len())
        } else {
            Vec::new()
        };

        let portable_root = self.portable_root.clone();
        let tx = self.conn.transaction()?;
        for item in scan_items {
            match item {
                ScanItem::Skipped(entry) => {
                    stats.tracks_skipped += 1;
                    if let Some(m) = entry {
                        matched.push(m);
                    }
                }
                ScanItem::Parsed(Ok(mut track)) => {
                    track.in_library = in_library;
                    let tid = upsert_track_tx(&tx, &track, portable_root.as_deref())?;
                    if collect_ids {
                        matched.push((track.path.to_string_lossy().into_owned(), 0, tid));
                    }
                    stats.tracks_updated += 1;
                }
                ScanItem::Parsed(Err(e)) => {
                    warn!("Failed to parse audio metadata: {e}");
                    stats.errors += 1;
                }
            }
        }

        // Remove any raw subsong_index=0 entries now superseded by CUE sheets, then upsert CUE sub-tracks.
        for path in &cue_backed_paths {
            let db_path = encode_db_path(portable_root.as_deref(), path);
            tx.execute(
                "DELETE FROM tracks WHERE path = ?1 AND subsong_index = 0",
                params![db_path],
            )?;
        }
        for mut ct in all_cue_tracks {
            ct.in_library = in_library;
            if let Some(audio) = cue_audio_props.get(&ct.path) {
                ct.audio = audio.clone();
            }
            let sub_idx = ct.subsong_index.unwrap_or(0) as i64;
            let tid = upsert_track_tx(&tx, &ct, portable_root.as_deref())?;
            if collect_ids {
                matched.push((ct.path.to_string_lossy().into_owned(), sub_idx, tid));
            }
            stats.cue_tracks_added += 1;
        }

        // Reconcile files removed/renamed under live, reachable roots without touching disconnected drives.
        if !reconcile_live_roots.is_empty() {
            let mut missing_ids: Vec<i64> = Vec::new();
            {
                let mut stmt =
                    tx.prepare("SELECT id, path, subsong_index FROM tracks WHERE in_library = 1")?;
                let rows = stmt.query_map([], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))
                })?;
                for r in rows {
                    let (id, stored_path, sub_idx) = r?;
                    let decoded = decode_db_path(portable_root.as_deref(), &stored_path);
                    if reconcile_live_roots.iter().any(|root| decoded.starts_with(root)) {
                        let path_key = decoded.to_string_lossy().into_owned();
                        let still_present = if sub_idx > 0 {
                            seen_cue_keys.contains(&(path_key, sub_idx))
                        } else {
                            seen_audio_keys.contains(&path_key)
                        };
                        if !still_present {
                            missing_ids.push(id);
                        }
                    }
                }
            }
            if !missing_ids.is_empty() {
                let mut demote = tx.prepare_cached("UPDATE tracks SET in_library = 0 WHERE id = ?1")?;
                for id in missing_ids {
                    demote.execute(params![id])?;
                }
            }
        }

        tx.commit()?;
        info!(
            "Scan complete: seen={}, updated={}, skipped={}, cue={}, errors={}",
            stats.files_seen,
            stats.tracks_updated,
            stats.tracks_skipped,
            stats.cue_tracks_added,
            stats.errors
        );

        if !collect_ids {
            return Ok((stats, Vec::new()));
        }

        matched.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let mut seen_ids = HashSet::with_capacity(matched.len());
        let ids: Vec<TrackId> = matched
            .into_iter()
            .filter_map(|(_, _, id)| seen_ids.insert(id).then_some(id))
            .collect();
        Ok((stats, ids))
    }

    /// Scans ad-hoc dropped files/folders/CUE sheets (`in_library = false`) and returns matching TrackIds.
    pub fn scan_paths_collecting_ids(
        &mut self,
        paths: &[PathBuf],
    ) -> Result<Vec<TrackId>, LibraryError> {
        let prepared = self.prepare_scan_paths_collecting_ids(paths)?;
        self.commit_prepared_scan(prepared).map(|(_, ids)| ids)
    }

    /// Incrementally scans changed paths inside configured library roots (`in_library = true`) and returns their TrackIds.
    pub fn scan_library_paths_collecting_ids(
        &mut self,
        paths: &[PathBuf],
    ) -> Result<Vec<TrackId>, LibraryError> {
        let prepared = self.prepare_scan_library_paths_collecting_ids(paths)?;
        self.commit_prepared_scan(prepared).map(|(_, ids)| ids)
    }
}

fn collect_files_with_progress(
    dir: &Path,
    audio: &mut Vec<PathBuf>,
    cues: &mut Vec<PathBuf>,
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
            return;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                warn!("Failed reading directory entry in {}: {e}", dir.display());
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
            collect_files_with_progress(&path, audio, cues, on_found);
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
