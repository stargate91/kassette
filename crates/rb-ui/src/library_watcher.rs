use rb_library::LibraryWatcher;
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tracing::warn;

pub(crate) enum WatcherAction {
    FullRescan,
    Incremental(Vec<PathBuf>),
}

/// Owns the filesystem watcher handle and its debounce/suppression state.
pub(crate) struct LibraryWatcherState {
    watcher: Option<LibraryWatcher>,
    last_event: Option<Instant>,
    pending_paths: HashSet<PathBuf>,
    full_rescan_needed: bool,
    suppress_until: Option<Instant>,
}

impl LibraryWatcherState {
    pub(crate) fn new(watcher: Option<LibraryWatcher>) -> Self {
        Self {
            watcher,
            last_event: None,
            pending_paths: HashSet::new(),
            full_rescan_needed: false,
            suppress_until: None,
        }
    }

    pub(crate) fn set_watcher(&mut self, watcher: Option<LibraryWatcher>) {
        self.watcher = watcher;
    }

    pub(crate) fn suppress_for(&mut self, dur: Duration) {
        self.suppress_until = Some(Instant::now() + dur);
    }

    pub(crate) fn poll(&mut self) -> Option<WatcherAction> {
        let mut disconnected = false;
        if let Some(ref watcher) = self.watcher {
            let suppressed = self
                .suppress_until
                .is_some_and(|until| Instant::now() < until);
            loop {
                match watcher.events.try_recv() {
                    Ok(Ok(ev)) => {
                        if suppressed {
                            continue;
                        }
                        let mut relevant = false;
                        if rb_library::is_fs_remove_or_rename(&ev) {
                            for p in &ev.paths {
                                let is_cue = p
                                    .extension()
                                    .and_then(|e| e.to_str())
                                    .is_some_and(|e| e.eq_ignore_ascii_case("cue"));
                                if rb_library::is_audio_file(p)
                                    || is_cue
                                    || p.extension().is_none()
                                {
                                    relevant = true;
                                    self.full_rescan_needed = true;
                                }
                            }
                        } else {
                            for p in ev.paths {
                                let is_cue = p
                                    .extension()
                                    .and_then(|e| e.to_str())
                                    .is_some_and(|e| e.eq_ignore_ascii_case("cue"));
                                if is_cue {
                                    relevant = true;
                                    self.full_rescan_needed = true;
                                } else if rb_library::is_audio_file(&p) {
                                    relevant = true;
                                    if self.pending_paths.len() < 32 {
                                        self.pending_paths.insert(p);
                                    } else {
                                        self.full_rescan_needed = true;
                                    }
                                } else if p.is_dir() {
                                    relevant = true;
                                    self.full_rescan_needed = true;
                                }
                            }
                        }
                        if relevant {
                            self.last_event = Some(Instant::now());
                        }
                    }
                    Ok(Err(e)) => {
                        warn!("Filesystem watcher reported an error: {e}");
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        warn!("Filesystem watcher channel disconnected");
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        if disconnected {
            self.watcher = None;
        }
        if let Some(t0) = self.last_event
            && t0.elapsed() >= Duration::from_millis(1500)
        {
            self.last_event = None;
            let need_full = std::mem::take(&mut self.full_rescan_needed);
            let paths: Vec<PathBuf> = self.pending_paths.drain().collect();
            if need_full || paths.is_empty() || paths.len() > 32 {
                return Some(WatcherAction::FullRescan);
            }
            return Some(WatcherAction::Incremental(paths));
        }
        None
    }
}

