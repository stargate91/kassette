use crate::auto_dj::AutoDjConfig;
use crate::playback_order::{build_shuffle_order, mix_seed, next_index_for_order};
use rb_core::{PlaybackOrder, ReplayGainMode, Track, TrackId};
use rb_services::play_tracker::PlayCountTracker;
use rb_titlefmt::QueryExpr;
use std::borrow::Borrow;
use std::collections::{HashMap, HashSet};

/// Owns playback transport state, queue, history, shuffle deck, volume, and ReplayGain settings.
pub(crate) struct PlaybackController {
    pub(crate) playing_track_id: Option<TrackId>,
    pub(crate) playing_row_idx: Option<usize>,
    pub(crate) queue_resume_row: Option<usize>,
    pub(crate) active_from_queue: bool,
    pub(crate) abx_playback_active: bool,
    pub(crate) play_tracker: PlayCountTracker,
    pub(crate) play_history: Vec<TrackId>,
    pub(crate) queue: Vec<TrackId>,
    pub(crate) queue_labels: HashMap<TrackId, String>,
    pub(crate) queued_next_from_queue: Option<TrackId>,
    pub(crate) queued_next_unresolved_youtube: bool,
    pub(crate) stop_after_current: bool,
    pub(crate) follows_cursor: bool,
    pub(crate) cursor_follows_playback: bool,
    pub(crate) order: PlaybackOrder,
    pub(crate) random_seed: u64,
    pub(crate) shuffle_order: Vec<usize>,
    pub(crate) shuffle_cursor: usize,
    pub(crate) library_play_tracks: Vec<TrackId>,
    pub(crate) volume: f32,
    pub(crate) sleep_attenuation: f32,
    pub(crate) muted: bool,
    pub(crate) replay_gain_mode: ReplayGainMode,
    pub(crate) rg_preamp_db: f32,
    pub(crate) rg_prevent_clipping: bool,
    pub(crate) skip_query_enabled: bool,
    pub(crate) skip_query: String,
    pub(crate) compiled_skip_query: Option<QueryExpr>,
    pub(crate) skip_query_error: Option<String>,
    pub(crate) auto_dj: AutoDjConfig,
}

impl PlaybackController {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        replay_gain_mode: ReplayGainMode,
        rg_preamp_db: f32,
        rg_prevent_clipping: bool,
        order: PlaybackOrder,
        volume: f32,
        muted: bool,
        follows_cursor: bool,
        cursor_follows_playback: bool,
    ) -> Self {
        Self {
            playing_track_id: None,
            playing_row_idx: None,
            queue_resume_row: None,
            active_from_queue: false,
            abx_playback_active: false,
            play_tracker: PlayCountTracker::default(),
            play_history: Vec::new(),
            queue: Vec::new(),
            queue_labels: HashMap::new(),
            queued_next_from_queue: None,
            queued_next_unresolved_youtube: false,
            stop_after_current: false,
            follows_cursor,
            cursor_follows_playback,
            order,
            random_seed: 0x9e37_79b9_7f4a_7c15,
            shuffle_order: Vec::new(),
            shuffle_cursor: 0,
            library_play_tracks: Vec::new(),
            volume,
            sleep_attenuation: 1.0,
            muted,
            replay_gain_mode,
            rg_preamp_db,
            rg_prevent_clipping,
            skip_query_enabled: false,
            skip_query: String::new(),
            compiled_skip_query: None,
            skip_query_error: None,
            auto_dj: AutoDjConfig::default(),
        }
    }

    pub(crate) fn set_skip_query(&mut self, query: String) {
        self.skip_query = query;
        match QueryExpr::parse(&self.skip_query) {
            Ok(expr) => {
                self.compiled_skip_query = expr;
                self.skip_query_error = None;
            }
            Err(e) => {
                self.compiled_skip_query = None;
                self.skip_query_error = Some(e.to_string());
            }
        }
    }

    pub(crate) fn should_skip_track(&self, track: &Track) -> bool {
        self.skip_query_enabled
            && self
                .compiled_skip_query
                .as_ref()
                .is_some_and(|q| q.matches(track))
    }

    pub(crate) fn effective_volume(&self) -> f32 {
        if self.muted {
            0.0
        } else {
            (self.volume * self.sleep_attenuation).clamp(0.0, 1.0)
        }
    }

    pub(crate) fn toggle_mute(&mut self) -> f32 {
        self.muted = !self.muted;
        self.effective_volume()
    }

    pub(crate) fn set_volume(&mut self, new_vol: f32) -> f32 {
        self.volume = new_vol.clamp(0.0, 1.0);
        if self.volume > 0.0 {
            self.muted = false;
        }
        self.effective_volume()
    }

    pub(crate) fn linear_gain_for(&self, track: &Track) -> f32 {
        track.replay_gain.linear_gain(
            self.replay_gain_mode,
            self.rg_preamp_db,
            self.rg_prevent_clipping,
        )
    }

    pub(crate) fn reset_playback_prefs(&mut self) {
        self.replay_gain_mode = ReplayGainMode::default();
        self.rg_preamp_db = 0.0;
        self.rg_prevent_clipping = true;
        self.order = PlaybackOrder::default();
    }

    pub(crate) fn clear_playing(&mut self) {
        self.stop_after_current = false;
        self.playing_track_id = None;
        self.playing_row_idx = None;
        self.queue_resume_row = None;
        self.active_from_queue = false;
        self.play_tracker.on_stop_or_clear();
    }

    pub(crate) fn sync_playing_row(&mut self, visible_track_ids: &[TrackId]) {
        if !self.library_play_tracks.is_empty() {
            self.playing_row_idx = None;
            return;
        }
        self.playing_row_idx = self
            .playing_track_id
            .and_then(|tid| visible_track_ids.iter().position(|&id| id == tid));
        self.sync_shuffle_cursor();
    }

    fn sync_shuffle_cursor(&mut self) {
        if let Some(row) = self.playing_row_idx
            && !self.shuffle_order.is_empty()
        {
            if self.shuffle_order.get(self.shuffle_cursor) == Some(&row) {
                return;
            }
            let next_c = (self.shuffle_cursor + 1) % self.shuffle_order.len();
            if self.shuffle_order.get(next_c) == Some(&row) {
                self.shuffle_cursor = next_c;
            } else if let Some(pos) = self.shuffle_order.iter().position(|&r| r == row) {
                self.shuffle_cursor = pos;
            }
        }
    }

    pub(crate) fn rebuild_shuffle_deck(
        &mut self,
        visible_track_ids: &[TrackId],
        track_index: &HashMap<TrackId, usize>,
        tracks: &[impl Borrow<Track>],
    ) {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9e37_79b9_7f4a_7c15);
        self.random_seed = mix_seed(nanos);
        self.shuffle_order = build_shuffle_order(
            self.order,
            visible_track_ids,
            track_index,
            tracks,
            self.random_seed,
        );
        self.shuffle_cursor = 0;
    }

    #[cfg(test)]
    pub(crate) fn resolve_next_track_candidate(
        &self,
        visible_track_ids: &[TrackId],
        primary_row: Option<usize>,
        track_index: &HashMap<TrackId, usize>,
    ) -> Option<(TrackId, bool)> {
        self.resolve_next_track_candidate_filtered(visible_track_ids, primary_row, track_index, |_| false)
    }

    pub(crate) fn resolve_next_track_candidate_filtered(
        &self,
        visible_track_ids: &[TrackId],
        primary_row: Option<usize>,
        track_index: &HashMap<TrackId, usize>,
        is_skipped: impl Fn(TrackId) -> bool,
    ) -> Option<(TrackId, bool)> {
        if self.stop_after_current {
            return None;
        }
        if let Some(&q_tid) = self.queue.first()
            && track_index.contains_key(&q_tid)
        {
            return Some((q_tid, true));
        }
        if self.follows_cursor
            && let Some(cursor_row) = primary_row
            && Some(cursor_row) != self.playing_row_idx
            && let Some(&tid) = visible_track_ids.get(cursor_row)
            && !is_skipped(tid)
        {
            return Some((tid, false));
        }
        if let Some(cur_row) = self.queue_resume_row.or(self.playing_row_idx)
            && self.library_play_tracks.is_empty()
        {
            let next_idx = self.find_unskipped_row(cur_row, visible_track_ids, &is_skipped)?;
            let tid = visible_track_ids.get(next_idx).copied()?;
            return Some((tid, false));
        }
        if !self.library_play_tracks.is_empty()
            && let Some(cur_tid) = self.playing_track_id
            && let Some(lib_pos) = self.library_play_tracks.iter().position(|&id| id == cur_tid)
        {
            let len = self.library_play_tracks.len();
            let mut probe = lib_pos;
            let mut seed = self.random_seed;
            let mut visited = HashSet::new();
            for step in 0..len {
                let Some(next_lib) = next_index_for_order(self.order, probe, len, &[], 0, seed)
                else {
                    break;
                };
                if !visited.insert(next_lib) {
                    break;
                }
                let tid = self.library_play_tracks[next_lib];
                if !is_skipped(tid) {
                    return Some((tid, false));
                }
                if self.order == PlaybackOrder::RepeatTrack {
                    break;
                }
                probe = next_lib;
                seed = mix_seed(seed ^ (step as u64 + 1));
            }
        }
        None
    }

    fn find_unskipped_row(
        &self,
        start_row: usize,
        visible_track_ids: &[TrackId],
        is_skipped: &impl Fn(TrackId) -> bool,
    ) -> Option<usize> {
        let len = visible_track_ids.len();
        if len == 0 {
            return None;
        }
        let mut probe = start_row;
        let mut seed = self.random_seed;
        let mut cursor = self.shuffle_cursor;
        let mut visited = HashSet::new();
        for step in 0..len {
            let next_idx = next_index_for_order(
                self.order,
                probe,
                len,
                &self.shuffle_order,
                cursor,
                seed,
            )?;
            if !visited.insert(next_idx) {
                return None;
            }
            let tid = visible_track_ids[next_idx];
            if !is_skipped(tid) {
                return Some(next_idx);
            }
            if self.order == PlaybackOrder::RepeatTrack {
                return None;
            }
            probe = next_idx;
            if !self.shuffle_order.is_empty() {
                cursor = (cursor + 1) % self.shuffle_order.len();
            }
            seed = mix_seed(seed ^ (step as u64 + 1));
        }
        None
    }

    pub(crate) fn rebuild_queue_labels(&mut self) {
        self.queue_labels.clear();
        if self.queue.is_empty() {
            return;
        }
        let mut grouped: HashMap<TrackId, Vec<usize>> = HashMap::new();
        for (qi, &tid) in self.queue.iter().enumerate() {
            grouped.entry(tid).or_default().push(qi + 1);
        }
        for (tid, positions) in grouped {
            let mut s = String::from("[");
            for (idx, pos) in positions.iter().enumerate() {
                if idx > 0 {
                    s.push(',');
                }
                use std::fmt::Write;
                let _ = write!(s, "{pos}");
            }
            s.push(']');
            self.queue_labels.insert(tid, s);
        }
    }

    pub(crate) fn queue_label(&self, tid: TrackId) -> Option<&str> {
        self.queue_labels.get(&tid).map(String::as_str)
    }

    pub(crate) fn resolve_next_play_target_filtered(
        &mut self,
        visible_track_ids: &[TrackId],
        primary_row: Option<usize>,
        is_skipped: impl Fn(TrackId) -> bool,
    ) -> Option<(TrackId, Option<usize>)> {
        if !self.queue.is_empty() {
            let tid = self.queue.remove(0);
            self.rebuild_queue_labels();
            if self.queue_resume_row.is_none() {
                self.queue_resume_row = self.playing_row_idx;
            }
            self.active_from_queue = true;
            return Some((tid, None));
        }
        self.active_from_queue = false;
        if self.follows_cursor
            && let Some(cursor_row) = primary_row
            && Some(cursor_row) != self.playing_row_idx
            && let Some(&tid) = visible_track_ids.get(cursor_row)
            && !is_skipped(tid)
        {
            return Some((tid, Some(cursor_row)));
        }
        if let Some(cur_row) = self.queue_resume_row.or(self.playing_row_idx)
            && self.library_play_tracks.is_empty()
            && let Some(idx) = self.find_unskipped_row(cur_row, visible_track_ids, &is_skipped)
            && let Some(&tid) = visible_track_ids.get(idx)
        {
            return Some((tid, Some(idx)));
        }
        if !self.library_play_tracks.is_empty()
            && let Some(cur_tid) = self.playing_track_id
            && let Some(lib_pos) = self.library_play_tracks.iter().position(|&id| id == cur_tid)
        {
            let len = self.library_play_tracks.len();
            let mut probe = lib_pos;
            let mut seed = self.random_seed;
            let mut visited = HashSet::new();
            for step in 0..len {
                let Some(next_lib) = next_index_for_order(self.order, probe, len, &[], 0, seed)
                else {
                    break;
                };
                if !visited.insert(next_lib) {
                    break;
                }
                let tid = self.library_play_tracks[next_lib];
                if !is_skipped(tid) {
                    return Some((tid, None));
                }
                if self.order == PlaybackOrder::RepeatTrack {
                    break;
                }
                probe = next_lib;
                seed = mix_seed(seed ^ (step as u64 + 1));
            }
        }
        visible_track_ids
            .iter()
            .enumerate()
            .find(|&(_, &tid)| !is_skipped(tid))
            .map(|(i, &tid)| (tid, Some(i)))
    }

    pub(crate) fn resolve_prev_play_target(
        &mut self,
        visible_track_ids: &[TrackId],
    ) -> Option<(TrackId, Option<usize>)> {
        if matches!(
            self.order,
            PlaybackOrder::Random
                | PlaybackOrder::ShuffleTracks
                | PlaybackOrder::ShuffleAlbums
                | PlaybackOrder::ShuffleFolders
        ) && let Some(prev_id) = self.play_history.pop()
        {
            return Some((prev_id, None));
        }
        if self.playing_row_idx.is_none()
            && !self.library_play_tracks.is_empty()
            && let Some(cur_tid) = self.playing_track_id
            && let Some(lib_pos) = self.library_play_tracks.iter().position(|&id| id == cur_tid)
        {
            let prev_lib = lib_pos.saturating_sub(1);
            if let Some(&tid) = self.library_play_tracks.get(prev_lib) {
                return Some((tid, None));
            }
        }
        if visible_track_ids.is_empty() {
            return None;
        }
        let prev_idx = match self.playing_row_idx {
            Some(r) if r > 0 => r - 1,
            _ => 0,
        };
        visible_track_ids.get(prev_idx).copied().map(|tid| (tid, Some(prev_idx)))
    }

    pub(crate) fn enqueue(&mut self, tids: &[TrackId], front: bool) {
        if tids.is_empty() {
            return;
        }
        if front {
            for &tid in tids.iter().rev() {
                self.queue.insert(0, tid);
            }
        } else {
            self.queue.extend_from_slice(tids);
        }
        self.rebuild_queue_labels();
    }

    pub(crate) fn remove_from_queue(&mut self, tids: &[TrackId]) -> bool {
        if tids.is_empty() {
            return false;
        }
        let prev_len = self.queue.len();
        self.queue.retain(|id| !tids.contains(id));
        let changed = self.queue.len() != prev_len;
        if changed {
            self.rebuild_queue_labels();
        }
        changed
    }

    pub(crate) fn remove_queue_index(&mut self, idx: usize) -> bool {
        if idx < self.queue.len() {
            self.queue.remove(idx);
            self.rebuild_queue_labels();
            true
        } else {
            false
        }
    }

    pub(crate) fn take_queue_index(&mut self, idx: usize) -> Option<TrackId> {
        if idx < self.queue.len() {
            let tid = self.queue.remove(idx);
            self.rebuild_queue_labels();
            Some(tid)
        } else {
            None
        }
    }

    pub(crate) fn move_queue_item(&mut self, idx: usize, delta: isize) -> bool {
        let target = idx as isize + delta;
        if target >= 0 && (target as usize) < self.queue.len() && idx < self.queue.len() {
            self.queue.swap(idx, target as usize);
            self.rebuild_queue_labels();
            true
        } else {
            false
        }
    }

    pub(crate) fn clear_queue(&mut self) {
        if !self.queue.is_empty() {
            self.queue.clear();
            self.queue_labels.clear();
        }
    }

    pub(crate) fn record_history(&mut self, next_tid: TrackId) {
        if let Some(prev) = self.playing_track_id
            && prev != next_tid
        {
            self.play_history.push(prev);
            if self.play_history.len() > 200 {
                self.play_history.remove(0);
            }
        }
    }

    pub(crate) fn on_track_started(&mut self, tid: TrackId, visible_track_ids: &[TrackId]) {
        let from_queue = self.queued_next_from_queue == Some(tid);
        if from_queue {
            if self.queue.first().copied() == Some(tid) {
                self.queue.remove(0);
                self.rebuild_queue_labels();
            }
            if self.queue_resume_row.is_none() {
                self.queue_resume_row = self.playing_row_idx;
            }
            self.active_from_queue = true;
        } else if !self.active_from_queue {
            self.queue_resume_row = None;
        }
        self.queued_next_from_queue = None;
        self.random_seed = mix_seed(self.random_seed ^ (tid.0 as u64));
        self.playing_track_id = Some(tid);
        self.playing_row_idx = visible_track_ids.iter().position(|&id| id == tid);
        self.sync_shuffle_cursor();
    }

    pub(crate) fn on_track_finished_stop_check(&mut self) -> bool {
        if self.stop_after_current {
            self.clear_playing();
            true
        } else {
            false
        }
    }

    pub(crate) fn shuffle_slice(&mut self, ids: &mut [TrackId]) {
        if ids.len() > 1 {
            for i in (1..ids.len()).rev() {
                self.random_seed = mix_seed(self.random_seed ^ (i as u64));
                let j = (self.random_seed as usize) % (i + 1);
                ids.swap(i, j);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_controller() -> PlaybackController {
        PlaybackController::new(
            ReplayGainMode::Track,
            0.0,
            true,
            PlaybackOrder::Default,
            0.8,
            false,
            false,
            true,
        )
    }

    #[test]
    fn queue_precedes_playlist_and_stop_after_current_blocks_next() {
        let mut pc = test_controller();
        let visible = vec![TrackId(1), TrackId(2), TrackId(3)];
        let index = HashMap::from([(TrackId(1), 0), (TrackId(2), 1), (TrackId(3), 2)]);
        pc.playing_track_id = Some(TrackId(1));
        pc.playing_row_idx = Some(0);

        pc.enqueue(&[TrackId(3)], false);
        pc.enqueue(&[TrackId(2)], true);
        assert_eq!(pc.queue_label(TrackId(2)), Some("[1]"));
        assert_eq!(pc.queue_label(TrackId(3)), Some("[2]"));
        assert_eq!(pc.queue_label(TrackId(1)), None);
        assert_eq!(pc.queue, vec![TrackId(2), TrackId(3)]);

        assert_eq!(
            pc.resolve_next_track_candidate(&visible, None, &index),
            Some((TrackId(2), true))
        );

        pc.stop_after_current = true;
        assert_eq!(pc.resolve_next_track_candidate(&visible, None, &index), None);
        assert!(pc.on_track_finished_stop_check());
        assert_eq!(pc.playing_track_id, None);
    }

    #[test]
    fn follows_cursor_and_history_prev_behave_cleanly() {
        let mut pc = test_controller();
        let visible = vec![TrackId(10), TrackId(20), TrackId(30)];
        let index = HashMap::from([(TrackId(10), 0), (TrackId(20), 1), (TrackId(30), 2)]);
        pc.playing_track_id = Some(TrackId(10));
        pc.playing_row_idx = Some(0);
        pc.follows_cursor = true;

        assert_eq!(
            pc.resolve_next_track_candidate(&visible, Some(2), &index),
            Some((TrackId(30), false))
        );

        pc.order = PlaybackOrder::ShuffleTracks;
        pc.record_history(TrackId(30));
        assert_eq!(pc.resolve_prev_play_target(&visible), Some((TrackId(10), None)));
    }

    #[test]
    fn skip_query_skips_matching_tracks_and_guards_all_skipped() {
        let mut pc = test_controller();
        pc.skip_query_enabled = true;
        pc.set_skip_query("%genre% HAS Spoken".into());
        assert!(pc.skip_query_error.is_none());

        let visible = vec![TrackId(1), TrackId(2), TrackId(3)];
        let index = HashMap::from([(TrackId(1), 0), (TrackId(2), 1), (TrackId(3), 2)]);
        pc.playing_track_id = Some(TrackId(1));
        pc.playing_row_idx = Some(0);

        let is_spoken = |tid: TrackId| tid == TrackId(2);
        assert_eq!(
            pc.resolve_next_track_candidate_filtered(&visible, None, &index, is_spoken),
            Some((TrackId(3), false))
        );
        assert_eq!(
            pc.resolve_next_play_target_filtered(&visible, None, is_spoken),
            Some((TrackId(3), Some(2)))
        );

        let all_skipped = |_tid: TrackId| true;
        assert_eq!(
            pc.resolve_next_track_candidate_filtered(&visible, None, &index, all_skipped),
            None
        );
        assert_eq!(
            pc.resolve_next_play_target_filtered(&visible, None, all_skipped),
            None
        );
    }
}
