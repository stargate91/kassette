use crate::db::{decode_db_path, encode_db_path, upsert_track_tx};
use crate::scanner_probe::{ScanItem, discover_scan_inputs, probe_audio_files_and_cues};
use crate::{LibraryDb, LibraryError, ScanStats};
use rb_core::{AudioProperties, Track, TrackId};
use rusqlite::params;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use tracing::{info, warn};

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
    unreadable_dirs: Vec<PathBuf>,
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

    pub fn prepare_scan_library_reconcile_dirs_with_progress(
        &self,
        dirs: &[PathBuf],
        on_progress: &(dyn Fn(usize, usize, &Path) + Sync),
    ) -> Result<PreparedScan, LibraryError> {
        self.prepare_scan_with_progress(dirs, true, true, true, on_progress)
    }

    fn load_existing_track_mtimes(
        &self,
        audio_files: &[PathBuf],
        in_library: bool,
    ) -> Result<HashMap<String, (i64, u64, i64)>, LibraryError> {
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
            for p in audio_files {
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
                let decoded = decode_db_path(self.portable_root.as_deref(), &p)?;
                existing.insert(decoded.to_string_lossy().into_owned(), (id, sz, mtime));
            }
        }
        Ok(existing)
    }

    fn prepare_scan_with_progress(
        &self,
        roots: &[PathBuf],
        in_library: bool,
        collect_ids: bool,
        reconcile_missing: bool,
        on_progress: &(dyn Fn(usize, usize, &Path) + Sync),
    ) -> Result<PreparedScan, LibraryError> {
        let discovered = discover_scan_inputs(roots, reconcile_missing, on_progress);
        let mut stats = ScanStats {
            files_seen: discovered.audio_files.len(),
            errors: discovered.cue_errors + discovered.dir_errors,
            ..Default::default()
        };

        let existing = self.load_existing_track_mtimes(&discovered.audio_files, in_library)?;
        let (scan_items, cue_audio_props, cue_prop_errors) = probe_audio_files_and_cues(
            &discovered.audio_files,
            &discovered.cue_backed_paths,
            &existing,
            collect_ids,
            on_progress,
        );
        stats.errors += cue_prop_errors;

        let (seen_audio_keys, seen_cue_keys) = if !discovered.reconcile_live_roots.is_empty() {
            let audio_keys: HashSet<String> = discovered
                .audio_files
                .iter()
                .filter(|p| !discovered.cue_backed_paths.contains(*p))
                .map(|p| p.to_string_lossy().into_owned())
                .collect();
            let cue_keys: HashSet<(String, i64)> = discovered
                .all_cue_tracks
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
            cue_backed_paths: discovered.cue_backed_paths,
            all_cue_tracks: discovered.all_cue_tracks,
            cue_audio_props,
            in_library,
            collect_ids,
            reconcile_live_roots: discovered.reconcile_live_roots,
            unreadable_dirs: discovered.unreadable_dirs,
            seen_audio_keys,
            seen_cue_keys,
        })
    }

    /// Commits a previously prepared scan batch inside a single SQLite transaction.
    pub fn commit_prepared_scan(
        &mut self,
        prepared: PreparedScan,
    ) -> Result<(ScanStats, Vec<TrackId>), LibraryError> {
        self.commit_prepared_scan_with_demoted(prepared)
            .map(|(stats, ids, _)| (stats, ids))
    }

    /// Commits a prepared scan batch and also returns any track IDs demoted from `in_library`.
    pub fn commit_prepared_scan_with_demoted(
        &mut self,
        prepared: PreparedScan,
    ) -> Result<(ScanStats, Vec<TrackId>, Vec<TrackId>), LibraryError> {
        let PreparedScan {
            mut stats,
            scan_items,
            cue_backed_paths,
            all_cue_tracks,
            cue_audio_props,
            in_library,
            collect_ids,
            reconcile_live_roots,
            unreadable_dirs,
            seen_audio_keys,
            seen_cue_keys,
        } = prepared;

        let mut matched: Vec<(String, i64, TrackId)> = if collect_ids {
            Vec::with_capacity(scan_items.len() + all_cue_tracks.len())
        } else {
            Vec::new()
        };
        let mut demoted_ids: Vec<TrackId> = Vec::new();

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

        // Remove any raw subsong_index=0 entries now superseded by valid CUE sheets, then upsert CUE sub-tracks.
        for path in &cue_backed_paths {
            if !cue_audio_props.contains_key(path) {
                warn!(
                    "Skipping CUE replacement for '{}' because companion audio probe failed",
                    path.display()
                );
                continue;
            }
            let db_path = encode_db_path(portable_root.as_deref(), path);
            tx.execute(
                "DELETE FROM tracks WHERE path = ?1 AND subsong_index = 0",
                params![db_path],
            )?;
        }
        for mut ct in all_cue_tracks {
            let Some(audio) = cue_audio_props.get(&ct.path) else {
                warn!(
                    "Skipping CUE subtrack #{} for '{}' because companion audio probe failed",
                    ct.subsong_index.unwrap_or(0),
                    ct.path.display()
                );
                continue;
            };
            ct.in_library = in_library;
            ct.audio = audio.clone();
            let sub_idx = ct.subsong_index.unwrap_or(0) as i64;
            let tid = upsert_track_tx(&tx, &ct, portable_root.as_deref())?;
            if collect_ids {
                matched.push((ct.path.to_string_lossy().into_owned(), sub_idx, tid));
            }
            stats.cue_tracks_added += 1;
        }

        // Reconcile files removed/renamed under live, reachable roots without touching disconnected drives or unreadable subtrees.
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
                    let decoded = decode_db_path(portable_root.as_deref(), &stored_path)?;
                    if reconcile_live_roots.iter().any(|root| decoded.starts_with(root))
                        && !unreadable_dirs.iter().any(|u| decoded.starts_with(u))
                    {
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
                    demoted_ids.push(TrackId(id));
                }
            }
        }

        tx.commit()?;
        info!(
            "Scan complete: seen={}, updated={}, skipped={}, cue={}, demoted={}, errors={}",
            stats.files_seen,
            stats.tracks_updated,
            stats.tracks_skipped,
            stats.cue_tracks_added,
            demoted_ids.len(),
            stats.errors
        );

        if !collect_ids {
            return Ok((stats, Vec::new(), demoted_ids));
        }

        matched.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let mut seen_ids = HashSet::with_capacity(matched.len());
        let ids: Vec<TrackId> = matched
            .into_iter()
            .filter_map(|(_, _, id)| seen_ids.insert(id).then_some(id))
            .collect();
        Ok((stats, ids, demoted_ids))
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
