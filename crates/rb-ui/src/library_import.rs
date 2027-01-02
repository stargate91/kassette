use crate::SondeApp;
use crate::jobs::{
    spawn_directory_scan, spawn_import_paths, spawn_incremental_library_scan,
};
use crate::library_watcher::WatcherSyncBatch;
use rb_core::{Playlist, PlaylistId, Track, TrackId};
use rb_library::m3u::is_playlist_file;
use rb_library::{LibraryWatcher, read_track_metadata};
use std::path::{Path, PathBuf};
use tracing::{error, warn};

impl SondeApp {
    pub(crate) fn merge_loaded_tracks(&mut self, tracks: Vec<Track>) {
        for t in tracks {
            self.catalog.upsert_track(t, false);
        }
    }

    pub(crate) fn remove_library_root(&mut self, root: PathBuf) {
        let remaining_roots: Vec<PathBuf> = self
            .catalog
            .roots
            .iter()
            .filter(|r| *r != &root)
            .cloned()
            .collect();
        let root_db = root.clone();
        let remaining_db = remaining_roots.clone();
        if let Err(e) = self.write_db_sync(move |db| {
            db.remove_root(&root_db)?;
            db.demote_tracks_outside_roots(&remaining_db)?;
            Ok(())
        }) {
            error!("Failed to remove root {} from DB: {e}", root.display());
            self.log(format!("DB error removing root {}: {e}", root.display()));
            return;
        }
        self.catalog.roots = remaining_roots;
        self.catalog.demote_outside_roots();
        self.catalog.rebuild_track_index();
        let watcher = if self.catalog.roots.is_empty() {
            self.watcher_error = None;
            None
        } else {
            match LibraryWatcher::watch(&self.catalog.roots) {
                Ok(w) => {
                    self.watcher_error = None;
                    Some(w)
                }
                Err(e) => {
                    let msg = format!("Filesystem watcher unavailable: {e}");
                    warn!("{msg}");
                    self.log(msg.clone());
                    self.watcher_error = Some(msg);
                    None
                }
            }
        };
        self.watcher_state
            .set_watcher(watcher, self.catalog.roots.clone());
        self.invalidate_all_library_views();
        self.refresh_autoplaylists();
        self.rebuild_visible_rows();
    }

    pub(crate) fn trigger_rescan(&mut self, extra_roots: Vec<PathBuf>) {
        if self.scanning {
            return;
        }
        for r in &extra_roots {
            let root_clone = r.clone();
            if let Err(e) = self.write_db_sync(move |db| db.add_root(&root_clone)) {
                warn!("Failed to persist library root {}: {e}", r.display());
                self.log(format!("DB error adding root {}: {e}", r.display()));
            }
        }
        self.catalog.roots = match self.db.conn.roots() {
            Ok(r) => r,
            Err(e) => {
                warn!("Failed to load library roots: {e}");
                self.log(format!("DB error reading roots: {e}"));
                return;
            }
        };
        let roots = self.catalog.roots.clone();
        if roots.is_empty() {
            self.log("No library folders configured.");
            return;
        }
        let watcher = match LibraryWatcher::watch(&roots) {
            Ok(w) => {
                self.watcher_error = None;
                Some(w)
            }
            Err(e) => {
                let msg = format!("Filesystem watcher unavailable: {e}");
                warn!("{msg}");
                self.log(msg.clone());
                self.watcher_error = Some(msg);
                None
            }
        };
        self.watcher_state.set_watcher(watcher, roots.clone());
        let scan_roots = if extra_roots.is_empty() {
            roots
        } else {
            extra_roots
        };
        if let Some(writer) = self.db.clone_writer() {
            self.scanning = true;
            self.log(format!("Scanning {} root folder(s)...", scan_roots.len()));
            spawn_directory_scan(
                self.db.path.clone(),
                writer,
                scan_roots,
                std::sync::Arc::clone(&self.job_progress),
                self.bg_tx.clone(),
            );
        } else {
            self.log("Cannot scan library: DB writer unavailable.");
        }
    }

    pub(crate) fn trigger_watcher_sync(&mut self, batch: WatcherSyncBatch) {
        if batch.is_empty() {
            return;
        }
        if self.scanning {
            self.queued_watcher_batches.push(batch);
            return;
        }
        let Some(writer) = self.db.clone_writer() else {
            error!("Cannot apply watcher sync batch: DB writer unavailable");
            self.log("DB writer unavailable; pending filesystem changes were not synced.".to_string());
            return;
        };
        self.scanning = true;
        spawn_incremental_library_scan(
            self.db.path.clone(),
            writer,
            batch.upsert_paths,
            batch.removed_paths,
            batch.reconcile_dirs,
            std::sync::Arc::clone(&self.job_progress),
            self.bg_tx.clone(),
        );
    }

    pub(crate) fn flush_queued_watcher_sync(&mut self) {
        if self.scanning {
            return;
        }
        if !self.queued_watcher_batches.is_empty() {
            let mut merged = WatcherSyncBatch::default();
            for b in self.queued_watcher_batches.drain(..) {
                merged.upsert_paths.extend(b.upsert_paths);
                merged.removed_paths.extend(b.removed_paths);
                merged.reconcile_dirs.extend(b.reconcile_dirs);
            }
            self.trigger_watcher_sync(merged);
        } else if std::mem::take(&mut self.needs_full_reconcile) && !self.catalog.roots.is_empty() {
            self.trigger_rescan(Vec::new());
        }
    }

    #[cfg(test)]
    pub(crate) fn trigger_incremental_library_scan(&mut self, paths: Vec<PathBuf>) {
        self.trigger_watcher_sync(WatcherSyncBatch {
            upsert_paths: paths,
            ..Default::default()
        });
    }

    pub(crate) fn upsert_imported_track(
        &mut self,
        path: &Path,
        stream_title: Option<&str>,
    ) -> Option<TrackId> {
        if let Some(&tid) = self.catalog.path_index.get(path) {
            return Some(tid);
        }
        let path_str = path.to_string_lossy();
        let track_res = if path_str.starts_with("http://") || path_str.starts_with("https://") {
            Ok(Track::new_stream(path.to_path_buf(), stream_title))
        } else {
            read_track_metadata(path)
        };
        match track_res {
            Ok(mut track) => {
                let trk_clone = track.clone();
                match self.write_db_sync(move |db| db.upsert_single_track(&trk_clone)) {
                    Ok(tid) => {
                        track.id = tid;
                        self.catalog.upsert_track(track, true);
                        Some(tid)
                    }
                    Err(e) => {
                        self.log(format!("DB error: {e}"));
                        None
                    }
                }
            }
            Err(e) => {
                self.log(format!("Metadata error ({}): {e}", path.display()));
                None
            }
        }
    }

    pub(crate) fn import_files(&mut self, paths: Vec<PathBuf>) {
        self.import_files_with_autoplay(paths, false);
    }

    pub(crate) fn import_files_with_autoplay(&mut self, paths: Vec<PathBuf>, auto_play_first: bool) {
        let target = if self.playlist.active_is_manual() {
            Some(self.playlist.active_idx)
        } else {
            None
        };
        self.import_files_to_playlist_inner(paths, target, None, auto_play_first);
    }

    pub(crate) fn import_files_to_playlist_at(
        &mut self,
        paths: Vec<PathBuf>,
        target_playlist_idx: Option<usize>,
        insert_at: Option<usize>,
    ) {
        self.import_files_to_playlist_inner(paths, target_playlist_idx, insert_at, false);
    }

    fn import_files_to_playlist_inner(
        &mut self,
        paths: Vec<PathBuf>,
        target_playlist_idx: Option<usize>,
        insert_at: Option<usize>,
        auto_play_first: bool,
    ) {
        let mut playlist_files = Vec::new();
        let mut media_paths = Vec::new();
        for p in paths {
            if is_playlist_file(&p) {
                playlist_files.push(p);
            } else {
                media_paths.push(p);
            }
        }

        if playlist_files.is_empty() && media_paths.is_empty() {
            return;
        }

        // Fast path: single already-indexed non-CUE audio file needs zero disk I/O or DB work.
        if playlist_files.is_empty()
            && media_paths.len() == 1
            && let Some(p) = media_paths.first()
            && !p.is_dir()
            && !p
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("cue"))
            && let Some(&tid) = self.catalog.path_index.get(p)
        {
            let label = p
                .file_stem()
                .or_else(|| p.file_name())
                .and_then(|s| s.to_str())
                .unwrap_or("Imported Files");
            self.apply_imported_track_ids_at(vec![tid], target_playlist_idx, insert_at, label);
            if auto_play_first && !self.playlist.visible_track_ids.is_empty() {
                self.play_visible_row(0);
            }
            return;
        }

        let label = crate::jobs::playlist_name_for_import_paths(&media_paths)
            .unwrap_or_else(|| "Imported Files".to_string());
        if let Some(writer) = self.db.clone_writer() {
            let total = playlist_files.len() + media_paths.len();
            self.active_bg_jobs += 1;
            self.log(format!("Importing {total} path(s) ('{label}')..."));
            spawn_import_paths(
                self.db.path.clone(),
                writer,
                playlist_files,
                media_paths,
                target_playlist_idx,
                insert_at,
                auto_play_first,
                std::sync::Arc::clone(&self.job_progress),
                self.bg_tx.clone(),
            );
        } else {
            self.log("Cannot import paths: DB writer unavailable.");
        }
    }

    pub(crate) fn apply_imported_track_ids_at(
        &mut self,
        added_ids: Vec<TrackId>,
        target_playlist_idx: Option<usize>,
        insert_at: Option<usize>,
        fallback_name: &str,
    ) {
        if added_ids.is_empty() {
            return;
        }

        match target_playlist_idx {
            Some(idx) => {
                self.insert_tracks_to_playlist_idx_at(idx, added_ids, insert_at, false);
            }
            None => {
                let count = added_ids.len();
                let name = if fallback_name.trim().is_empty() {
                    self.playlist.next_default_playlist_name()
                } else {
                    fallback_name.trim().to_string()
                };
                self.create_playlist_with_tracks(name.clone(), added_ids);
                self.log(format!(
                    "Created playlist '{name}' with {count} track(s)."
                ));
            }
        }
    }

    pub(crate) fn add_or_insert_stream_track(
        &mut self,
        url: &str,
        name: Option<&str>,
        play_now: bool,
    ) {
        let Some(tid) = self.upsert_imported_track(Path::new(url), name) else {
            return;
        };
        self.insert_track_ids_into_manual_playlist(&[tid], "Radio Streams");
        self.rebuild_visible_rows();
        if play_now {
            self.play_track_id(tid, None, true);
        } else if let Some(lbl) = name {
            self.log(format!("Added stream '{lbl}' to playlist."));
        } else {
            self.log(format!("Added stream '{url}' to playlist."));
        }
    }

    pub(crate) fn import_dropped_urls(
        &mut self,
        urls: Vec<crate::os_drop::OsDroppedUrl>,
        target_playlist_idx: Option<Option<usize>>,
    ) {
        self.import_dropped_urls_at(urls, target_playlist_idx, None);
    }

    pub(crate) fn import_dropped_urls_at(
        &mut self,
        urls: Vec<crate::os_drop::OsDroppedUrl>,
        target_playlist_idx: Option<Option<usize>>,
        insert_at: Option<usize>,
    ) {
        let mut seen_urls = std::collections::HashSet::with_capacity(urls.len());
        let mut seen_tids = std::collections::HashSet::with_capacity(urls.len());
        let mut stream_tids = Vec::new();
        for item in urls {
            let trimmed = item.url.trim();
            if trimmed.is_empty() || !seen_urls.insert(trimmed.to_string()) {
                continue;
            }
            if rb_services::ytdlp::is_youtube_url(trimmed) {
                self.add_youtube_url_to_playlist_at(
                    trimmed,
                    crate::modals::OpenLocationAction::Add,
                    None,
                    target_playlist_idx,
                    insert_at,
                );
            } else if let Some(tid) =
                self.upsert_imported_track(Path::new(trimmed), item.title.as_deref())
                && seen_tids.insert(tid)
            {
                stream_tids.push(tid);
            }
        }
        if !stream_tids.is_empty() {
            let count = stream_tids.len();
            match target_playlist_idx {
                Some(Some(pl_idx)) => {
                    self.insert_tracks_to_playlist_idx_at(pl_idx, stream_tids, insert_at, false);
                }
                Some(None) => {
                    let name = self.playlist.next_default_playlist_name();
                    self.create_playlist_with_tracks(name.clone(), stream_tids);
                    self.log(format!("Created playlist '{name}' with {count} stream(s)."));
                }
                None => {
                    self.insert_track_ids_into_manual_playlist(&stream_tids, "Radio Streams");
                    self.rebuild_visible_rows();
                    self.log(format!("Added {count} stream(s) to playlist."));
                }
            }
        }
    }

    pub(crate) fn execute_open_url_action(
        &mut self,
        url: &str,
        title: Option<&str>,
        action: crate::modals::OpenLocationAction,
    ) {
        if rb_services::ytdlp::is_youtube_url(url) {
            self.open_youtube_url_action(url, action);
        } else {
            self.add_or_insert_stream_track(url, title, action.wants_play());
        }
    }

    pub(crate) fn execute_open_urls_action(
        &mut self,
        urls: Vec<String>,
        title: Option<&str>,
        action: crate::modals::OpenLocationAction,
    ) {
        if urls.len() <= 1 {
            if let Some(url) = urls.first() {
                self.execute_open_url_action(url, title, action);
            }
            return;
        }
        // Multiple URLs never auto-play; strip DownloadAddAndPlay down to DownloadAndAdd, etc.
        let batch_action = if action.is_download() {
            crate::modals::OpenLocationAction::DownloadAndAdd
        } else {
            crate::modals::OpenLocationAction::Add
        };
        let mut yt_urls = Vec::new();
        let mut stream_tids = Vec::new();
        for url in urls {
            if rb_services::ytdlp::is_youtube_url(&url) {
                yt_urls.push(url);
            } else if let Some(tid) = self.upsert_imported_track(Path::new(&url), None)
                && !stream_tids.contains(&tid)
            {
                stream_tids.push(tid);
            }
        }
        if !stream_tids.is_empty() {
            let count = stream_tids.len();
            self.insert_track_ids_into_manual_playlist(&stream_tids, "Radio Streams");
            self.rebuild_visible_rows();
            self.log(format!("Added {count} stream(s) to playlist."));
        }
        if !yt_urls.is_empty() {
            self.open_youtube_urls_action(yt_urls, batch_action);
        }
    }

    pub(crate) fn insert_track_ids_into_manual_playlist(
        &mut self,
        tids: &[TrackId],
        fallback_playlist_name: &str,
    ) {
        if tids.is_empty() {
            return;
        }
        let target_idx = if self.playlist.active_is_manual() {
            Some(self.playlist.active_idx)
        } else {
            self.playlist
                .playlists
                .iter()
                .position(|pl| pl.auto_query.is_none())
        };
        if let Some(idx) = target_idx {
            let pl = &mut self.playlist.playlists[idx];
            let mut changed = false;
            for &tid in tids {
                if !pl.tracks.contains(&tid) {
                    pl.tracks.push(tid);
                    changed = true;
                }
            }
            if changed {
                self.save_playlist_persist(idx);
            }
        } else {
            let mut pl = Playlist {
                id: PlaylistId(0),
                name: fallback_playlist_name.into(),
                tracks: tids.to_vec(),
                active_index: None,
                auto_query: None,
            };
            let pl_clone = pl.clone();
            match self.write_db_sync(move |db| db.save_playlist(&pl_clone)) {
                Ok(pid) => pl.id = pid,
                Err(e) => {
                    error!("Failed to save '{fallback_playlist_name}' playlist: {e}");
                    self.log(format!("DB error saving playlist '{fallback_playlist_name}': {e}"));
                    return;
                }
            }
            self.playlist.playlists.push(pl);
            self.playlist.active_idx = self.playlist.playlists.len() - 1;
        }
    }
}
