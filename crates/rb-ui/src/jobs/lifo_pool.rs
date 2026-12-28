use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use tracing::error;

struct LifoQueueState<Req> {
    queue: VecDeque<Req>,
    max_len: usize,
    closed: bool,
}

struct LifoQueueInner<Req> {
    state: Mutex<LifoQueueState<Req>>,
    cv: Condvar,
}

struct LifoCloseGuard<Req>(Arc<LifoQueueInner<Req>>);

impl<Req> Drop for LifoCloseGuard<Req> {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.0.state.lock() {
            guard.closed = true;
            self.0.cv.notify_all();
        }
    }
}

/// Bounded-thread LIFO work queue sender; closes and wakes workers once all clones drop.
pub(crate) struct LifoSender<Req> {
    inner: Arc<LifoQueueInner<Req>>,
    _close_guard: Arc<LifoCloseGuard<Req>>,
}

impl<Req> Clone for LifoSender<Req> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
            _close_guard: Arc::clone(&self._close_guard),
        }
    }
}

impl<Req> LifoSender<Req> {
    /// Queues `req` at the back (highest LIFO priority), evicting and returning the oldest
    /// stale front item if the queue has reached `max_len`.
    pub(crate) fn send(&self, req: Req) -> Result<Option<Req>, &'static str> {
        let mut guard = self
            .inner
            .state
            .lock()
            .map_err(|_| "LIFO worker queue lock poisoned")?;
        if guard.closed {
            return Err("LIFO worker queue closed");
        }
        let evicted = if guard.queue.len() >= guard.max_len {
            guard.queue.pop_front()
        } else {
            None
        };
        guard.queue.push_back(req);
        self.inner.cv.notify_one();
        Ok(evicted)
    }
}

/// Spawns `worker_count` LIFO threads (servicing most recently queued viewport items first).
pub(crate) fn spawn_lifo_workers<Req, S, Init, Handle>(
    thread_prefix: &'static str,
    queue_name: &'static str,
    worker_count: usize,
    queue_cap: usize,
    init_state: Init,
    handle_req: Handle,
) -> (LifoSender<Req>, Vec<JoinHandle<()>>)
where
    Req: Send + 'static,
    S: 'static,
    Init: Fn(usize) -> S + Send + Sync + 'static,
    Handle: Fn(&mut S, Req) -> bool + Send + Sync + 'static,
{
    let cap = queue_cap.max(16);
    let inner = Arc::new(LifoQueueInner {
        state: Mutex::new(LifoQueueState {
            queue: VecDeque::with_capacity(cap),
            max_len: cap,
            closed: false,
        }),
        cv: Condvar::new(),
    });
    let init_arc = Arc::new(init_state);
    let handle_arc = Arc::new(handle_req);
    let mut joins = Vec::with_capacity(worker_count);

    for idx in 0..worker_count {
        let q = Arc::clone(&inner);
        let init_fn = Arc::clone(&init_arc);
        let handle_fn = Arc::clone(&handle_arc);
        match std::thread::Builder::new()
            .name(format!("{thread_prefix}-{idx}"))
            .spawn(move || {
                let mut state = init_fn(idx);
                loop {
                    let req = {
                        let Ok(mut guard) = q.state.lock() else {
                            error!("{queue_name} mutex poisoned in worker {idx}; exiting");
                            break;
                        };
                        while guard.queue.is_empty() && !guard.closed {
                            guard = match q.cv.wait(guard) {
                                Ok(g) => g,
                                Err(e) => {
                                    error!(
                                        "{queue_name} condvar mutex poisoned in worker {idx}: {e}"
                                    );
                                    return;
                                }
                            };
                        }
                        if guard.closed {
                            break;
                        }
                        // Pop from back (LIFO) so currently visible viewport items decode first.
                        guard.queue.pop_back()
                    };
                    let Some(req) = req else { continue };
                    if !handle_fn(&mut state, req) {
                        break;
                    }
                }
            })
        {
            Ok(h) => joins.push(h),
            Err(e) => error!("Failed to spawn {thread_prefix} worker thread {idx}: {e}"),
        }
    }

    let close_guard = Arc::new(LifoCloseGuard(Arc::clone(&inner)));
    (
        LifoSender {
            inner,
            _close_guard: close_guard,
        },
        joins,
    )
}
