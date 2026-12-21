use crate::LibraryError;
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use std::path::PathBuf;
use std::sync::mpsc;
use tracing::warn;

pub fn is_fs_remove_or_rename(event: &Event) -> bool {
    event.kind.is_remove()
        || matches!(
            event.kind,
            notify::EventKind::Modify(notify::event::ModifyKind::Name(_))
        )
}

/// Live filesystem watcher for configured library roots.
pub struct LibraryWatcher {
    _watcher: RecommendedWatcher,
    pub events: mpsc::Receiver<Result<Event, notify::Error>>,
}

impl LibraryWatcher {
    pub fn watch(roots: &[PathBuf]) -> Result<Self, LibraryError> {
        let (tx, rx) = mpsc::channel();
        let mut watcher = notify::recommended_watcher(move |res| {
            if tx.send(res).is_err() {
                tracing::debug!("LibraryWatcher event receiver closed");
            }
        })?;
        for root in roots {
            if root.exists()
                && let Err(e) = watcher.watch(root, RecursiveMode::Recursive)
            {
                warn!("Failed to watch {}: {e}", root.display());
            }
        }
        Ok(Self {
            _watcher: watcher,
            events: rx,
        })
    }
}

