use crate::RustbarApp;
use crate::artwork_cache::ArtworkKey;
use crate::jobs::BgJobMsg;
use rb_audio::compute_waveform_peaks_range;
use rb_core::{AudioProperties, Playlist, PlaylistId, ReplayGainInfo, TagMap, Track, TrackId};
use rb_library::m3u::{is_playlist_file, load_playlist_file};
use rb_library::ops::write_track_tags;
use rb_library::{LibraryDb, LibraryWatcher, read_track_metadata};
use std::path::{Path, PathBuf};
use tracing::{debug, error, warn};

impl RustbarApp {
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
                extra_roots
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

    pub(crate) fn upsert_imported_track(
        &mut self,
        path: &Path,
        stream_title: Option<&str>,
    ) -> Option<TrackId> {
        if let Some(existing) = self.tracks.iter().find(|t| t.path == path) {
            return Some(existing.id);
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
            })
        } else {
            read_track_metadata(path)
        };
        match track_res {
            Ok(mut track) => match self.db.upsert_single_track(&track) {
                Ok(tid) => {
                    track.id = tid;
                    if let Some(&idx) = self.track_index.get(&tid) {
                        self.tracks[idx] = track;
                    } else {
                        let idx = self.tracks.len();
                        self.tracks.push(track);
                        self.track_index.insert(tid, idx);
                    }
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
        let target = if self
            .playlists
            .get(self.active_playlist_idx)
            .is_some_and(|pl| pl.auto_query.is_none())
        {
            Some(self.active_playlist_idx)
        } else {
            None
        };
        self.import_files_to_playlist(paths, target);
    }

    pub(crate) fn import_files_to_playlist(
        &mut self,
        paths: Vec<PathBuf>,
        target_playlist_idx: Option<usize>,
    ) {
        let has_dir_or_cue = paths.iter().any(|p| {
            p.is_dir()
                || p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("cue"))
        });

        if has_dir_or_cue {
            let db_path = self.db_path.clone();
            let tx = self.bg_tx.clone();
            let label = paths
                .first()
                .and_then(|p| p.file_name().or_else(|| p.file_stem()))
                .and_then(|s| s.to_str())
                .unwrap_or("Imported Folder")
                .to_string();
            let scan_paths: Vec<PathBuf> = paths
                .into_iter()
                .filter(|p| !is_playlist_file(p))
                .collect();
            if scan_paths.is_empty() {
                return;
            }
            self.active_bg_jobs += 1;
            self.log(format!("Importing {} path(s) ('{label}')...", scan_paths.len()));
            std::thread::spawn(move || match LibraryDb::open(&db_path) {
                Ok(mut db) => match db.scan_paths_collecting_ids(&scan_paths) {
                    Ok(added_ids) => match db.load_all_tracks() {
                        Ok(tracks) => {
                            let _ = tx.send(BgJobMsg::ImportPathsDone {
                                target_playlist_idx,
                                tracks,
                                added_ids,
                                label,
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(BgJobMsg::Error(format!(
                                "Failed to reload library after import: {e}"
                            )));
                        }
                    },
                    Err(e) => {
                        let _ = tx.send(BgJobMsg::Error(format!("Folder import failed: {e}")));
                    }
                },
                Err(e) => {
                    let _ = tx.send(BgJobMsg::Error(format!(
                        "Failed to open library DB for import: {e}"
                    )));
                }
            });
            return;
        }

        let mut added_ids = Vec::new();
        for p in paths {
            if is_playlist_file(&p) {
                match load_playlist_file(&p) {
                    Ok(entries) => {
                        let mut pl_ids = Vec::new();
                        for entry in entries {
                            if let Some(tid) =
                                self.upsert_imported_track(&entry.path, entry.title.as_deref())
                            {
                                pl_ids.push(tid);
                            }
                        }
                        if !pl_ids.is_empty() {
                            let pl_name = p
                                .file_stem()
                                .and_then(|s| s.to_str())
                                .unwrap_or("Imported Playlist")
                                .to_string();
                            self.rebuild_album_tree();
                            self.refresh_autoplaylists();
                            self.create_playlist_with_tracks(pl_name.clone(), pl_ids);
                            self.log(format!("Imported playlist '{pl_name}'."));
                        }
                    }
                    Err(e) => self.log(format!("Failed to load playlist {}: {e}", p.display())),
                }
                continue;
            }
            if let Some(tid) = self.upsert_imported_track(&p, None) {
                added_ids.push(tid);
            }
        }
        if !added_ids.is_empty() {
            self.apply_imported_track_ids(added_ids, target_playlist_idx, "Imported Files");
        }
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
        self.rebuild_album_tree();

        match target_playlist_idx {
            Some(idx) => {
                if self.add_tracks_to_playlist_idx(idx, added_ids, false) {
                    self.refresh_autoplaylists();
                    self.rebuild_visible_rows();
                }
                return;
            }
            None => {
                let count = added_ids.len();
                self.create_playlist_with_tracks(fallback_name.to_string(), added_ids);
                self.log(format!(
                    "Created playlist '{fallback_name}' with {count} track(s)."
                ));
            }
        }
        self.refresh_autoplaylists();
        self.rebuild_visible_rows();
    }

    pub(crate) fn ensure_waveform(&mut self, tid: TrackId) {
        if self.waveform_cache.contains_key(&tid) || self.waveform_pending.contains(&tid) {
            return;
        }
        if let Err(e) = self.db.load_waveform(tid).map(|opt| {
            if let Some(cached) = opt {
                self.waveform_cache.insert(tid, cached);
                true
            } else {
                false
            }
        }) {
            warn!("Failed to read cached waveform for track {}: {e}", tid.0);
        } else if self.waveform_cache.contains_key(&tid) {
            return;
        }
        let Some(track) = self.get_track(tid).cloned() else {
            return;
        };
        self.waveform_pending.insert(tid);
        let tx = self.bg_tx.clone();
        std::thread::spawn(move || {
            match compute_waveform_peaks_range(&track.path, track.start_ms, track.end_ms, 400) {
                Ok(peaks) => {
                    let _ = tx.send(BgJobMsg::WaveformDone {
                        track_id: tid,
                        peaks,
                    });
                }
                Err(e) => {
                    debug!(
                        "Waveform peak generation skipped for {}: {e}",
                        track.path.display()
                    );
                    let _ = tx.send(BgJobMsg::WaveformFailed { track_id: tid });
                }
            }
        });
    }

    pub(crate) fn ensure_dock_artwork(&mut self, tid: TrackId) {
        if let Some(t) = self.get_track(tid) {
            let key = ArtworkKey::for_track(t);
            let dom = self
                .artwork_cache
                .borrow_mut()
                .get_or_request_thumb(&key, &t.path)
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
        let mut saved = 0_usize;
        let mut errors = 0_usize;
        for updated in updated_tracks {
            let Some(&idx) = self.track_index.get(&updated.id) else {
                continue;
            };
            if updated.subsong_index.is_some() {
                if let Err(e) = self.db.upsert_single_track(&updated) {
                    errors += 1;
                    error!("{context_label} DB update failed for {}: {e}", updated.path.display());
                    self.log(format!("DB error ({}): {e}", updated.path.display()));
                } else {
                    saved += 1;
                }
                self.cell_cache.borrow_mut().remove(&updated.id);
                self.artwork_cache.borrow_mut().invalidate_track(&updated);
                self.tracks[idx] = updated;
                continue;
            }
            match write_track_tags(&updated.path, &updated.tags) {
                Ok(()) => {
                    if let Err(e) = self.db.upsert_single_track(&updated) {
                        errors += 1;
                        error!("{context_label} DB save failed for {}: {e}", updated.path.display());
                        self.log(format!("Tags written to file, but DB save failed: {e}"));
                    } else {
                        saved += 1;
                    }
                    self.cell_cache.borrow_mut().remove(&updated.id);
                    self.artwork_cache.borrow_mut().invalidate_track(&updated);
                    self.tracks[idx] = updated;
                }
                Err(e) => {
                    errors += 1;
                    warn!("{context_label} tag write failed for {}: {e}", updated.path.display());
                    self.log(format!(
                        "Failed to write tags ({}): {e}",
                        updated.path.display()
                    ));
                }
            }
        }
        self.rebuild_album_tree();
        self.rebuild_facets();
        self.lyrics.track_id = None;
        self.tag_draft = None;
        self.log(format!(
            "{context_label} updated {saved} file(s){}.",
            if errors > 0 {
                format!(" ({errors} error(s))")
            } else {
                String::new()
            }
        ));
    }
}
