use crate::RustbarApp;
use crate::jobs::{
    BgJobMsg, spawn_import_paths, spawn_incremental_library_scan, spawn_load_waveform,
    spawn_tag_updates,
};
use rb_core::{AudioProperties, Playlist, PlaylistId, ReplayGainInfo, TagMap, Track, TrackId};
use rb_library::m3u::is_playlist_file;
use rb_library::{LibraryDb, LibraryWatcher, read_track_metadata};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tracing::warn;

impl RustbarApp {
    pub(crate) fn merge_loaded_tracks(&mut self, tracks: Vec<Track>) {
        for t in tracks {
            let tid = t.id;
            if t.subsong_index.is_none() {
                self.path_index.insert(t.path.clone(), tid);
            }
            let arc_t = Arc::new(t);
            if let Some(&idx) = self.track_index.get(&tid) {
                self.tracks[idx] = arc_t;
            } else {
                let idx = self.tracks.len();
                self.tracks.push(arc_t);
                self.track_index.insert(tid, idx);
            }
            self.invalidate_cell_cache_for(tid);
        }
        self.cached_lib_snapshot = None;
    }

    pub(crate) fn trigger_rescan(&mut self, extra_roots: Vec<PathBuf>) {
        if self.scanning {
            return;
        }
        for r in &extra_roots {
            if let Err(e) = self.db.add_root(r) {
                warn!("Failed to persist library root {}: {e}", r.display());
                self.log(format!("DB error adding root {}: {e}", r.display()));
            }
        }
        self.library_roots = match self.db.roots() {
            Ok(r) => r,
            Err(e) => {
                warn!("Failed to load library roots: {e}");
                self.log(format!("DB error reading roots: {e}"));
                return;
            }
        };
        let roots = self.library_roots.clone();
        if roots.is_empty() {
            self.log("No library folders configured.");
            return;
        }
        self.watcher = match LibraryWatcher::watch(&roots) {
            Ok(w) => Some(w),
            Err(e) => {
                warn!("Failed to start library watcher: {e}");
                self.log(format!("Filesystem watcher unavailable: {e}"));
                None
            }
        };
        self.scanning = true;
        self.log(format!("Scanning {} root folder(s)...", roots.len()));
        let db_path = self.db_path.clone();
        let tx = self.bg_tx.clone();
        std::thread::spawn(move || match LibraryDb::open(&db_path) {
            Ok(mut db) => match db.scan_directories(&roots) {
                Ok(stats) => match db.load_all_tracks() {
                    Ok(tracks) => {
                        let _ = tx.send(BgJobMsg::ScanDone { stats, tracks });
                    }
                    Err(e) => {
                        let _ = tx.send(BgJobMsg::Error(format!(
                            "Failed to reload tracks after scan: {e}"
                        )));
                    }
                },
                Err(e) => {
                    let _ = tx.send(BgJobMsg::Error(e.to_string()));
                }
            },
            Err(e) => {
                let _ = tx.send(BgJobMsg::Error(e.to_string()));
            }
        });
    }

    pub(crate) fn trigger_incremental_library_scan(&mut self, paths: Vec<PathBuf>) {
        if self.scanning || paths.is_empty() {
            return;
        }
        self.scanning = true;
        spawn_incremental_library_scan(self.db_path.clone(), paths, self.bg_tx.clone());
    }

    pub(crate) fn upsert_imported_track(
        &mut self,
        path: &Path,
        stream_title: Option<&str>,
    ) -> Option<TrackId> {
        if let Some(&tid) = self.path_index.get(path) {
            return Some(tid);
        }
        let path_str = path.to_string_lossy();
        let track_res = if path_str.starts_with("http://") || path_str.starts_with("https://") {
            let mut tags = TagMap::new();
            let title = stream_title.filter(|s| !s.is_empty()).unwrap_or(&path_str);
            tags.set_single("TITLE", title);
            Ok(Track {
                id: TrackId(0),
                path: path.to_path_buf(),
                subsong_index: None,
                start_ms: None,
                end_ms: None,
                file_size: 0,
                modified_unix_secs: 0,
                added_unix_secs: 0,
                last_played_unix_secs: None,
                audio: AudioProperties {
                    codec: "HTTP Stream".into(),
                    ..Default::default()
                },
                replay_gain: ReplayGainInfo::default(),
                tags,
                rating: None,
                play_count: 0,
                in_library: false,
            })
        } else {
            read_track_metadata(path)
        };
        match track_res {
            Ok(mut track) => match self.db.upsert_single_track(&track) {
                Ok(tid) => {
                    track.id = tid;
                    if track.subsong_index.is_none() {
                        self.path_index.insert(track.path.clone(), tid);
                    }
                    if let Some(&idx) = self.track_index.get(&tid) {
                        track.in_library = self.tracks[idx].in_library;
                        self.tracks[idx] = Arc::new(track);
                    } else {
                        let idx = self.tracks.len();
                        self.tracks.push(Arc::new(track));
                        self.track_index.insert(tid, idx);
                    }
                    self.cached_lib_snapshot = None;
                    self.cell_cache.borrow_mut().remove(&tid);
                    Some(tid)
                }
                Err(e) => {
                    self.log(format!("DB error: {e}"));
                    None
                }
            },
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
        let target = if self
            .playlists
            .get(self.active_playlist_idx)
            .is_some_and(|pl| pl.auto_query.is_none())
        {
            Some(self.active_playlist_idx)
        } else {
            None
        };
        self.import_files_to_playlist_inner(paths, target, auto_play_first);
    }

    pub(crate) fn import_files_to_playlist(
        &mut self,
        paths: Vec<PathBuf>,
        target_playlist_idx: Option<usize>,
    ) {
        self.import_files_to_playlist_inner(paths, target_playlist_idx, false);
    }

    fn import_files_to_playlist_inner(
        &mut self,
        paths: Vec<PathBuf>,
        target_playlist_idx: Option<usize>,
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
            && let Some(&tid) = self.path_index.get(p)
        {
            self.apply_imported_track_ids(vec![tid], target_playlist_idx, "Imported Files");
            if auto_play_first && !self.visible_track_ids.is_empty() {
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
        let total = playlist_files.len() + media_paths.len();
        self.active_bg_jobs += 1;
        self.log(format!("Importing {total} path(s) ('{label}')..."));
        spawn_import_paths(
            self.db_path.clone(),
            playlist_files,
            media_paths,
            target_playlist_idx,
            auto_play_first,
            self.bg_tx.clone(),
        );
    }

    pub(crate) fn apply_imported_track_ids(
        &mut self,
        added_ids: Vec<TrackId>,
        target_playlist_idx: Option<usize>,
        fallback_name: &str,
    ) {
        if added_ids.is_empty() {
            return;
        }

        match target_playlist_idx {
            Some(idx) => {
                self.add_tracks_to_playlist_idx(idx, added_ids, false);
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

    pub(crate) fn ensure_waveform(&mut self, tid: TrackId) {
        if self.waveform_cache.contains_key(&tid) || self.waveform_pending.contains(&tid) {
            return;
        }
        let Some(track) = self.get_track(tid).cloned() else {
            return;
        };
        self.waveform_pending.insert(tid);
        spawn_load_waveform(self.db_path.clone(), track, self.bg_tx.clone());
    }

    pub(crate) fn ensure_dock_artwork(&mut self, tid: TrackId) {
        if let Some(t) = self.get_track(tid) {
            let dom = self
                .artwork_cache
                .borrow_mut()
                .get_or_request_thumb_for_track(t)
                .and_then(|(_, d)| d);
            self.adaptive_accent_rgb = dom;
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
        let target_idx = if self
            .playlists
            .get(self.active_playlist_idx)
            .is_some_and(|pl| pl.auto_query.is_none())
        {
            Some(self.active_playlist_idx)
        } else {
            self.playlists.iter().position(|pl| pl.auto_query.is_none())
        };
        if let Some(idx) = target_idx {
            let pl = &mut self.playlists[idx];
            if !pl.tracks.contains(&tid) {
                pl.tracks.push(tid);
                self.save_playlist_persist(idx);
            }
        } else {
            let mut pl = Playlist {
                id: PlaylistId(0),
                name: "Radio Streams".into(),
                tracks: vec![tid],
                active_index: None,
                auto_query: None,
            };
            if let Ok(pid) = self.db.save_playlist(&pl) {
                pl.id = pid;
            }
            self.playlists.push(pl);
            self.active_playlist_idx = self.playlists.len() - 1;
        }
        self.rebuild_visible_rows();
        if play_now {
            self.play_track_id(tid, None, true);
        } else if let Some(lbl) = name {
            self.log(format!("Added radio station '{lbl}' to playlist."));
        }
    }

    pub(crate) fn persist_tag_updates(
        &mut self,
        updated_tracks: Vec<Track>,
        context_label: &str,
    ) {
        let filtered: Vec<Track> = updated_tracks
            .into_iter()
            .filter(|t| self.track_index.contains_key(&t.id))
            .collect();
        if filtered.is_empty() {
            return;
        }
        self.active_bg_jobs += 1;
        self.suppress_fs_watcher_until =
            Some(std::time::Instant::now() + std::time::Duration::from_secs(3));
        self.log(format!(
            "{context_label}: saving tags for {} file(s)...",
            filtered.len()
        ));
        spawn_tag_updates(
            self.db_path.clone(),
            filtered,
            context_label.to_string(),
            self.bg_tx.clone(),
        );
    }
}
