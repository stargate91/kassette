use rb_core::TrackId;
use rb_titlefmt::StyledSpan;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::Arc;

type CachedRowCells = Arc<Vec<Vec<StyledSpan>>>;

pub(crate) struct CellCache {
    map: HashMap<TrackId, (u64, CachedRowCells)>,
    order: VecDeque<(TrackId, u64)>,
    tick: u64,
    frame_scoped: bool,
    max_entries: usize,
}

impl Default for CellCache {
    fn default() -> Self {
        Self::new(4096)
    }
}

impl CellCache {
    pub(crate) fn new(max_entries: usize) -> Self {
        Self {
            map: HashMap::with_capacity(max_entries.min(512)),
            order: VecDeque::with_capacity(max_entries.min(512)),
            tick: 0,
            frame_scoped: false,
            max_entries: max_entries.max(1),
        }
    }

    pub(crate) fn begin_frame(&mut self) {
        self.tick = self.tick.wrapping_add(1);
        self.frame_scoped = true;
    }

    pub(crate) fn get(&mut self, tid: &TrackId) -> Option<CachedRowCells> {
        let entry = self.map.get_mut(tid)?;
        let cloned = Arc::clone(&entry.1);
        if !self.frame_scoped {
            self.tick = self.tick.wrapping_add(1);
        }
        if !self.frame_scoped || entry.0 != self.tick {
            entry.0 = self.tick;
            self.order.push_back((*tid, self.tick));
            if self.order.len() > self.max_entries.saturating_mul(2) {
                self.compact_order();
            }
        }
        Some(cloned)
    }

    pub(crate) fn insert(&mut self, tid: TrackId, val: CachedRowCells) {
        if !self.map.contains_key(&tid) && self.map.len() >= self.max_entries {
            self.evict_one();
        }
        if !self.frame_scoped {
            self.tick = self.tick.wrapping_add(1);
        }
        self.map.insert(tid, (self.tick, val));
        self.order.push_back((tid, self.tick));
        if self.order.len() > self.max_entries.saturating_mul(2) {
            self.compact_order();
        }
    }

    pub(crate) fn remove(&mut self, tid: &TrackId) {
        self.map.remove(tid);
    }

    pub(crate) fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
    }

    fn evict_one(&mut self) {
        while let Some((tid, gen_tick)) = self.order.pop_front() {
            if let Some(&(cur_tick, _)) = self.map.get(&tid)
                && cur_tick == gen_tick
            {
                self.map.remove(&tid);
                return;
            }
        }
        if let Some(&any_tid) = self.map.keys().next() {
            self.map.remove(&any_tid);
        }
    }

    fn compact_order(&mut self) {
        let map = &self.map;
        self.order
            .retain(|&(tid, gen_tick)| map.get(&tid).is_some_and(|&(t, _)| t == gen_tick));
    }
}

#[derive(Default, Clone)]
pub(crate) struct TrackedSelection {
    rows: BTreeSet<usize>,
    rev: u64,
}

impl std::ops::Deref for TrackedSelection {
    type Target = BTreeSet<usize>;
    fn deref(&self) -> &Self::Target {
        &self.rows
    }
}

impl TrackedSelection {
    pub(crate) fn clear(&mut self) {
        if !self.rows.is_empty() {
            self.rows.clear();
            self.rev = self.rev.wrapping_add(1);
        }
    }

    pub(crate) fn insert(&mut self, value: usize) -> bool {
        let changed = self.rows.insert(value);
        if changed {
            self.rev = self.rev.wrapping_add(1);
        }
        changed
    }

    pub(crate) fn remove(&mut self, value: &usize) -> bool {
        let changed = self.rows.remove(value);
        if changed {
            self.rev = self.rev.wrapping_add(1);
        }
        changed
    }

    pub(crate) fn replace(&mut self, new_rows: BTreeSet<usize>) {
        self.rows = new_rows;
        self.rev = self.rev.wrapping_add(1);
    }

    pub(crate) fn rev(&self) -> u64 {
        self.rev
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_cache_evicts_least_recently_used_entry() {
        let mut cache = CellCache::new(2);
        let v1 = Arc::new(vec![vec![StyledSpan {
            text: "one".into(),
            color: None,
        }]]);
        let v2 = Arc::new(vec![vec![StyledSpan {
            text: "two".into(),
            color: None,
        }]]);
        let v3 = Arc::new(vec![vec![StyledSpan {
            text: "three".into(),
            color: None,
        }]]);

        cache.insert(TrackId(1), Arc::clone(&v1));
        cache.insert(TrackId(2), Arc::clone(&v2));
        // Access TrackId(1) so TrackId(2) becomes the least recently used entry.
        assert!(cache.get(&TrackId(1)).is_some());
        cache.insert(TrackId(3), Arc::clone(&v3));

        assert!(cache.get(&TrackId(1)).is_some());
        assert!(cache.get(&TrackId(2)).is_none());
        assert!(cache.get(&TrackId(3)).is_some());
    }
}

