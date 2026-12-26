use crate::KassetteApp;
use crate::jobs::{
    self, DbWriteMsg, spawn_directory_scan, spawn_import_paths, spawn_incremental_library_scan,
    spawn_ytdlp_metadata,
};
use rb_core::{Playlist, PlaylistId, Track, TrackId};
use rb_library::m3u::is_playlist_file;
use rb_library::{LibraryWatcher, read_track_metadata};
use std::path::{Path, PathBuf};
use tracing::{debug, error, warn};

impl KassetteApp {
    pub(crate) fn merge_loaded_tracks(&mut self, tracks: Vec<Track>) {
        for t in tracks {
            self.catalog.upsert_track(t, false);
        }
    }

    pub(crate) fn remove_library_root(&mut self, root: PathBuf) {
        self.catalog.roots.retain(|r| r != &root);
        self.catalog.demote_outside_roots();
        let dispatched = self.db_writer.as_ref().is_some_and(|w| {
            w.send(DbWriteMsg::RemoveLibraryRoot {
                root: root.clone(),
                remaining_roots: self.catalog.roots.clone(),
            })
        });
        if !dispatched {
            if let Err(e) = self.db.remove_root(&root) {
                warn!("Failed to remove root {}: {e}", root.display());
                self.log(format!("DB error removing root {}: {e}", root.display()));
            }
            if let Err(e) = self.db.demote_tracks_outside_roots(&self.catalog.roots) {
                warn!("Failed to update library membership after root removal: {e}");
                self.log(format!(
                    "DB error updating library membership after root removal: {e}"
                ));
            }
        }
        self.catalog.rebuild_track_index();
        self.invalidate_all_library_views();
        self.refresh_autoplaylists();
        self.rebuild_visible_rows();
    }

    pub(crate) fn identify_unlinked_library_tracks(&mut self) {
        let linked = match self.db.load_linked_track_ids() {
            Ok(ids) => ids,
            Err(e) => {
                error!("Failed loading linked track IDs before AcoustID run: {e}");
                self.log(format!("AcoustID failed reading DB links: {e}"));
                return;
            }
        };
        let targets: Vec<Track> = self
            .catalog
            .tracks
            .iter()
            .filter(|t| {
                t.in_library
                    && t.id.0 > 0
                    && t.subsong_index.is_none()
                    && !t.is_stream()
                    && !linked.contains(&t.id)
            })
            .map(|t| (**t).clone())
            .collect();
        if targets.is_empty() {
            self.log("All library tracks are already entity-linked.");
        } else if let Some(writer) = self.db_writer.clone() {
            self.active_bg_jobs += 1;
            self.log(format!(
                "Identifying {} unlinked library track(s) via Chromaprint / AcoustID...",
                targets.len()
            ));
            jobs::spawn_acoustid_identify(
                self.db_path.clone(),
                writer,
                self.acoustid.clone(),
                targets,
                self.bg_tx.clone(),
            );
        }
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
        self.catalog.roots = match self.db.roots() {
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
            Ok(w) => Some(w),
            Err(e) => {
                warn!("Failed to start library watcher: {e}");
                self.log(format!("Filesystem watcher unavailable: {e}"));
                None
            }
        };
        self.watcher_state.set_watcher(watcher);
        if let Some(writer) = self.db_writer.clone() {
            self.scanning = true;
            self.log(format!("Scanning {} root folder(s)...", roots.len()));
            spawn_directory_scan(
                self.db_path.clone(),
                writer,
                roots,
                std::sync::Arc::clone(&self.job_progress),
                self.bg_tx.clone(),
            );
        } else {
            self.log("Cannot scan library: DB writer unavailable.");
        }
    }

    pub(crate) fn trigger_incremental_library_scan(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        if self.scanning {
            debug!(
                "Deferring/dropping {} incremental watcher path(s) while library scan is in progress",
                paths.len()
            );
            return;
        }
        if let Some(ref writer) = self.db_writer {
            self.scanning = true;
            spawn_incremental_library_scan(
                self.db_path.clone(),
                writer.clone(),
                paths,
                std::sync::Arc::clone(&self.job_progress),
                self.bg_tx.clone(),
            );
        }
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

        let label = media_paths
            .first()
            .or_else(|| playlist_files.first())
            .and_then(|p| p.file_name().or_else(|| p.file_stem()))
            .and_then(|s| s.to_str())
            .unwrap_or("Imported Files")
            .to_string();
        if let Some(writer) = self.db_writer.clone() {
            let total = playlist_files.len() + media_paths.len();
            self.active_bg_jobs += 1;
            self.log(format!("Importing {total} path(s) ('{label}')..."));
            spawn_import_paths(
                self.db_path.clone(),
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
                self.create_playlist_with_tracks(fallback_name.to_string(), added_ids);
                self.log(format!(
                    "Created playlist '{fallback_name}' with {count} track(s)."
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
        if !rb_services::ytdlp::is_youtube_url(url) {
            self.add_or_insert_stream_track(url, title, action.wants_play());
            return;
        }
        if action.is_download() {
            if let Some(dest_dir) = self.ytdlp.effective_download_dir() {
                self.add_youtube_url(url, action, Some(dest_dir));
            } else {
                self.modals.pending_url_download = Some((url.to_string(), action));
                self.log("Select a YouTube download folder...");
                crate::file_dialogs::spawn_pick_folder(
                    crate::file_dialogs::FileDialogTarget::PickYoutubeDownloadDir,
                    self.bg_tx.clone(),
                );
            }
        } else {
            self.add_youtube_url(url, action, None);
        }
    }

    pub(crate) fn add_youtube_url(
        &mut self,
        url: &str,
        action: crate::modals::OpenLocationAction,
        download_dir: Option<PathBuf>,
    ) {
        self.add_youtube_url_to_playlist(url, action, download_dir, None);
    }

    pub(crate) fn add_youtube_url_to_playlist(
        &mut self,
        url: &str,
        action: crate::modals::OpenLocationAction,
        download_dir: Option<PathBuf>,
        target_playlist_idx: Option<Option<usize>>,
    ) {
        self.add_youtube_url_to_playlist_at(url, action, download_dir, target_playlist_idx, None);
    }

    pub(crate) fn add_youtube_url_to_playlist_at(
        &mut self,
        url: &str,
        action: crate::modals::OpenLocationAction,
        download_dir: Option<PathBuf>,
        target_playlist_idx: Option<Option<usize>>,
        insert_at: Option<usize>,
    ) {
        self.active_bg_jobs += 1;
        self.log(format!("Looking up YouTube metadata for {url}..."));
        spawn_ytdlp_metadata(
            self.ytdlp.clone(),
            url.to_string(),
            action,
            download_dir,
            target_playlist_idx,
            insert_at,
            std::sync::Arc::clone(&self.job_progress),
            self.bg_tx.clone(),
        );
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

    pub(crate) fn upsert_ytdlp_entry(
        &mut self,
        entry: &rb_services::ytdlp::YtdlpTrackEntry,
    ) -> Result<TrackId, String> {
        let path = PathBuf::from(&entry.url);
        if let Some(&tid) = self.catalog.path_index.get(&path) {
            return Ok(tid);
        }
        let mut track = Track::new_stream(path, Some(&entry.title));
        if !entry.artist.trim().is_empty() {
            track.tags.set_single("ARTIST", entry.artist.trim());
        }
        track.audio.duration_ms = entry.duration_ms;
        track.audio.codec = "YOUTUBE".to_string();
        let trk_clone = track.clone();
        match self.write_db_sync(move |db| db.upsert_single_track(&trk_clone)) {
            Ok(tid) => {
                track.id = tid;
                self.catalog.upsert_track(track, true);
                Ok(tid)
            }
            Err(e) => {
                let msg = format!("Failed saving YouTube entry '{}': {e}", entry.url);
                error!("{msg}");
                Err(msg)
            }
        }
    }
}
