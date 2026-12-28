use rb_library::LibraryWatcher;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tracing::warn;

#[derive(Debug, Default)]
pub(crate) struct WatcherSyncBatch {
    pub(crate) upsert_paths: Vec<PathBuf>,
    pub(crate) removed_paths: Vec<PathBuf>,
    pub(crate) reconcile_dirs: Vec<PathBuf>,
}

impl WatcherSyncBatch {
    pub(crate) fn is_empty(&self) -> bool {
        self.upsert_paths.is_empty()
            && self.removed_paths.is_empty()
            && self.reconcile_dirs.is_empty()
    }
}

#[derive(Debug, Default)]
pub(crate) struct WatcherPollOutcome {
    pub(crate) batch: Option<WatcherSyncBatch>,
    pub(crate) overflow_rescan: bool,
    pub(crate) error: Option<String>,
}

/// Owns the filesystem watcher handle and its debounce/suppression state.
pub(crate) struct LibraryWatcherState {
    watcher: Option<LibraryWatcher>,
    library_roots: Vec<PathBuf>,
    last_event: Option<Instant>,
    pending_upsert_paths: HashSet<PathBuf>,
    pending_remove_paths: HashSet<PathBuf>,
    pending_reconcile_dirs: HashSet<PathBuf>,
    suppress_until: Option<Instant>,
}

impl LibraryWatcherState {
    pub(crate) fn new(watcher: Option<LibraryWatcher>, library_roots: Vec<PathBuf>) -> Self {
        Self {
            watcher,
            library_roots,
            last_event: None,
            pending_upsert_paths: HashSet::new(),
            pending_remove_paths: HashSet::new(),
            pending_reconcile_dirs: HashSet::new(),
            suppress_until: None,
        }
    }

    pub(crate) fn set_watcher(
        &mut self,
        watcher: Option<LibraryWatcher>,
        library_roots: Vec<PathBuf>,
    ) {
        self.watcher = watcher;
        self.library_roots = library_roots;
    }

    pub(crate) fn suppress_for(&mut self, dur: Duration) {
        self.suppress_until = Some(Instant::now() + dur);
    }

    fn is_library_root(&self, path: &Path) -> bool {
        self.library_roots.iter().any(|root| same_path(path, root))
    }

    pub(crate) fn poll(&mut self, paused: bool) -> WatcherPollOutcome {
        let mut disconnected = false;
        let mut overflow_rescan = false;
        let mut poll_error: Option<String> = None;
        let suppressed = self
            .suppress_until
            .is_some_and(|until| Instant::now() < until);

        let mut events = Vec::new();
        if let Some(ref watcher) = self.watcher {
            loop {
                match watcher.events.try_recv() {
                    Ok(Ok(ev)) => {
                        if !suppressed {
                            events.push(ev);
                        }
                    }
                    Ok(Err(e)) => {
                        let msg = e.to_string();
                        warn!("Filesystem watcher reported an error: {msg}");
                        let lower = msg.to_ascii_lowercase();
                        if lower.contains("overflow")
                            || lower.contains("rescan")
                            || lower.contains("too many")
                        {
                            overflow_rescan = true;
                        }
                        poll_error = Some(format!("Library watcher error: {msg}"));
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        let msg =
                            "Filesystem watcher disconnected; live folder monitoring stopped."
                                .to_string();
                        warn!("{msg}");
                        poll_error = Some(msg);
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        if disconnected {
            self.watcher = None;
        }

        for ev in events {
            let mut relevant = false;
            if rb_library::is_fs_remove_or_rename(&ev) {
                for p in ev.paths {
                    if is_cue_file(&p) {
                        if let Some(parent) = p.parent() {
                            if parent.exists() && !self.is_library_root(parent) {
                                self.pending_reconcile_dirs.insert(parent.to_path_buf());
                                relevant = true;
                            } else if !parent.exists() && !self.is_library_root(parent) {
                                self.pending_remove_paths.insert(parent.to_path_buf());
                                relevant = true;
                            }
                        }
                    } else if p.exists() {
                        if !p.is_dir() || !self.is_library_root(&p) {
                            self.pending_upsert_paths.insert(p);
                            relevant = true;
                        }
                    } else if !self.is_library_root(&p) {
                        self.pending_remove_paths.insert(p);
                        relevant = true;
                    }
                }
            } else {
                for p in ev.paths {
                    if is_cue_file(&p) {
                        if let Some(parent) = p.parent()
                            && !self.is_library_root(parent)
                        {
                            self.pending_reconcile_dirs.insert(parent.to_path_buf());
                        } else if p.exists() {
                            self.pending_upsert_paths.insert(p);
                        }
                        relevant = true;
                    } else if rb_library::is_audio_file(&p) {
                        self.pending_upsert_paths.insert(p);
                        relevant = true;
                    } else if p.is_dir() && !self.is_library_root(&p) {
                        self.pending_upsert_paths.insert(p);
                        relevant = true;
                    }
                }
            }
            if relevant {
                self.last_event = Some(Instant::now());
            }
        }

        let batch = if !paused
            && let Some(t0) = self.last_event
            && t0.elapsed() >= Duration::from_millis(1500)
        {
            self.last_event = None;
            let mut upsert_paths: Vec<PathBuf> = self.pending_upsert_paths.drain().collect();
            let mut removed_paths: Vec<PathBuf> = self.pending_remove_paths.drain().collect();
            let reconcile_dirs: Vec<PathBuf> = self.pending_reconcile_dirs.drain().collect();

            // Resolve paths that appeared in both create/modify and remove/rename batches.
            upsert_paths.retain(|p| p.exists());
            removed_paths.retain(|p| !p.exists());

            let batch = WatcherSyncBatch {
                upsert_paths,
                removed_paths,
                reconcile_dirs,
            };
            (!batch.is_empty()).then_some(batch)
        } else {
            None
        };

        WatcherPollOutcome {
            batch,
            overflow_rescan,
            error: poll_error,
        }
    }
}

fn is_cue_file(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("cue"))
}

fn same_path(a: &Path, b: &Path) -> bool {
    #[cfg(windows)]
    {
        a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watcher_queues_many_files_and_dirs_without_32_file_cap_and_respects_paused() {
        let tmp = std::env::temp_dir().join(format!("kassette_watcher_u_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let root = tmp.join("Music");
        let new_album = root.join("NewAlbum");
        std::fs::create_dir_all(&new_album).unwrap();

        let mut st = LibraryWatcherState::new(None, vec![root.clone()]);
        assert!(!st.is_library_root(&new_album));
        assert!(st.is_library_root(&root));

        // Simulate 100 new files + a new subdirectory + a deleted path arriving before debounce.
        for i in 0..100 {
            let f = new_album.join(format!("track_{i:03}.flac"));
            std::fs::write(&f, b"x").unwrap();
            st.pending_upsert_paths.insert(f);
        }
        st.pending_upsert_paths.insert(new_album.clone());
        st.pending_remove_paths.insert(root.join("DeletedAlbum"));
        st.last_event = Some(Instant::now() - Duration::from_secs(2));

        // While a scan is already active, poll must retain pending events without dropping them.
        assert!(st.poll(true).batch.is_none());
        assert_eq!(st.pending_upsert_paths.len(), 101);
        assert_eq!(st.pending_remove_paths.len(), 1);

        let batch = st
            .poll(false)
            .batch
            .expect("expected incremental WatcherSyncBatch");
        assert_eq!(batch.upsert_paths.len(), 101);
        assert_eq!(batch.removed_paths, vec![root.join("DeletedAlbum")]);
        assert!(batch.reconcile_dirs.is_empty());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
