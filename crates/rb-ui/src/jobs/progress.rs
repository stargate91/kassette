use eframe::egui;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub(crate) struct ActiveTaskProgress {
    pub(crate) id: u64,
    pub(crate) priority: u8,
    pub(crate) label: String,
    pub(crate) item: String,
    pub(crate) fraction: Option<f32>,
    pub(crate) count_text: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct StatusProgressSnapshot {
    pub(crate) primary: ActiveTaskProgress,
    pub(crate) extra_tasks: usize,
}

pub(crate) struct TaskProgressTracker {
    egui_ctx: Option<egui::Context>,
    next_id: AtomicU64,
    inner: Mutex<TrackerInner>,
}

struct TrackerInner {
    tasks: Vec<ActiveTaskProgress>,
    last_repaint: Instant,
}

impl TaskProgressTracker {
    pub(crate) fn new(egui_ctx: egui::Context) -> Arc<Self> {
        Arc::new(Self {
            egui_ctx: Some(egui_ctx),
            next_id: AtomicU64::new(1),
            inner: Mutex::new(TrackerInner {
                tasks: Vec::new(),
                last_repaint: Instant::now() - Duration::from_secs(1),
            }),
        })
    }

    #[cfg(test)]
    pub(crate) fn headless() -> Arc<Self> {
        Arc::new(Self {
            egui_ctx: None,
            next_id: AtomicU64::new(1),
            inner: Mutex::new(TrackerInner {
                tasks: Vec::new(),
                last_repaint: Instant::now() - Duration::from_secs(1),
            }),
        })
    }

    /// Starts a tracked task whose entry is automatically removed when the returned guard drops.
    pub(crate) fn start(
        self: &Arc<Self>,
        priority: u8,
        label: impl Into<String>,
        item: impl Into<String>,
    ) -> ProgressGuard {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let should_repaint = if let Ok(mut guard) = self.inner.lock() {
            guard.tasks.push(ActiveTaskProgress {
                id,
                priority,
                label: label.into(),
                item: item.into(),
                fraction: None,
                count_text: None,
            });
            self.take_repaint_signal(&mut guard, true)
        } else {
            false
        };
        if should_repaint && let Some(ref ctx) = self.egui_ctx {
            ctx.request_repaint();
        }
        ProgressGuard {
            tracker: Arc::clone(self),
            id,
        }
    }

    fn update(&self, id: u64, item: String, fraction: Option<f32>, count_text: Option<String>) {
        let should_repaint = if let Ok(mut guard) = self.inner.lock()
            && let Some(entry) = guard.tasks.iter_mut().find(|t| t.id == id)
        {
            entry.item = item;
            entry.fraction = fraction.map(|f| f.clamp(0.0, 1.0));
            entry.count_text = count_text;
            self.take_repaint_signal(&mut guard, false)
        } else {
            false
        };
        if should_repaint && let Some(ref ctx) = self.egui_ctx {
            ctx.request_repaint();
        }
    }

    fn finish(&self, id: u64) {
        let should_repaint = if let Ok(mut guard) = self.inner.lock() {
            let before = guard.tasks.len();
            guard.tasks.retain(|t| t.id != id);
            guard.tasks.len() != before && self.take_repaint_signal(&mut guard, true)
        } else {
            false
        };
        if should_repaint && let Some(ref ctx) = self.egui_ctx {
            ctx.request_repaint();
        }
    }

    fn take_repaint_signal(&self, guard: &mut TrackerInner, force: bool) -> bool {
        if self.egui_ctx.is_none() {
            return false;
        }
        if force || guard.last_repaint.elapsed() >= Duration::from_millis(50) {
            guard.last_repaint = Instant::now();
            true
        } else {
            false
        }
    }

    pub(crate) fn snapshot(&self) -> Option<StatusProgressSnapshot> {
        let guard = self.inner.lock().ok()?;
        let best = guard
            .tasks
            .iter()
            .max_by_key(|t| (t.priority, t.id))
            .cloned()?;
        Some(StatusProgressSnapshot {
            primary: best,
            extra_tasks: guard.tasks.len().saturating_sub(1),
        })
    }
}

pub(crate) struct ProgressGuard {
    tracker: Arc<TaskProgressTracker>,
    id: u64,
}

impl ProgressGuard {
    pub(crate) fn update(
        &self,
        item: impl Into<String>,
        fraction: Option<f32>,
        count_text: Option<String>,
    ) {
        self.tracker
            .update(self.id, item.into(), fraction, count_text);
    }
}

impl Drop for ProgressGuard {
    fn drop(&mut self) {
        self.tracker.finish(self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_guard_tracks_priority_and_cleans_up_on_drop() {
        let tracker = TaskProgressTracker::headless();
        assert!(tracker.snapshot().is_none());

        let g1 = tracker.start(1, "Caching", "clip_a");
        g1.update("clip_a", Some(0.25), Some("25%".into()));
        {
            let g2 = tracker.start(3, "Downloading", "clip_b");
            g2.update("clip_b", Some(0.5), Some("50%".into()));
            let snap = tracker.snapshot().unwrap();
            assert_eq!(snap.primary.label, "Downloading");
            assert_eq!(snap.primary.item, "clip_b");
            assert_eq!(snap.extra_tasks, 1);
        }
        let snap2 = tracker.snapshot().unwrap();
        assert_eq!(snap2.primary.label, "Caching");
        assert_eq!(snap2.extra_tasks, 0);
        drop(g1);
        assert!(tracker.snapshot().is_none());
    }
}

