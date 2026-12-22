use crate::KassetteApp;
use crate::playback_order::{build_shuffle_order, mix_seed, next_index_for_order};
use rb_audio::AudioCommand;
use rb_core::{PlaybackOrder, PlaybackState, ReplayGainMode, Track, TrackId};
use std::borrow::Borrow;
use std::collections::HashMap;
use std::time::Instant;

const PLAY_COUNT_THRESHOLD_PCT: u64 = 50;
const MIN_PLAY_COUNT_WAIT_MS: u64 = 3_000;
const MAX_PLAY_COUNT_WAIT_MS: u64 = 240_000;
const STREAM_PLAY_COUNT_WAIT_MS: u64 = 30_000;
const MIN_SKIP_LISTEN_MS: u64 = 2_000;
const COMPLETED_RATIO_PCT: u64 = 90;

fn classify_local_outcome(listened_ms: u64, duration_ms: u64) -> &'static str {
    if duration_ms == 0 || listened_ms >= duration_ms.saturating_mul(COMPLETED_RATIO_PCT) / 100 {
        rb_library::PLAY_OUTCOME_COMPLETED
    } else {
        rb_library::PLAY_OUTCOME_PARTIAL
    }
}

pub(crate) fn compute_play_count_threshold_ms(duration_ms: u64, is_stream: bool) -> u64 {
    if is_stream || duration_ms == 0 {
        return STREAM_PLAY_COUNT_WAIT_MS;
    }
    let half = duration_ms.saturating_mul(PLAY_COUNT_THRESHOLD_PCT) / 100;
    half.clamp(MIN_PLAY_COUNT_WAIT_MS.min(duration_ms), MAX_PLAY_COUNT_WAIT_MS)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CompletedPlay {
    pub(crate) event_uid: Option<String>,
    pub(crate) track_id: Option<TrackId>,
    pub(crate) artist: String,
    pub(crate) album_artist: Option<String>,
    pub(crate) title: String,
    pub(crate) album: Option<String>,
    pub(crate) genre: Option<String>,
    pub(crate) recording_mbid: Option<String>,
    pub(crate) release_mbid: Option<String>,
    pub(crate) artist_mbids: Option<String>,
    pub(crate) isrc: Option<String>,
    pub(crate) duration_ms: u64,
    pub(crate) listened_ms: u64,
    pub(crate) track_duration_ms: u64,
    pub(crate) outcome: &'static str,
    pub(crate) codec: Option<String>,
    pub(crate) sample_rate: Option<u32>,
    pub(crate) bit_depth: Option<u8>,
    pub(crate) source: &'static str,
    pub(crate) increment_track: bool,
}

#[derive(Debug, Clone)]
struct ActivePlaySession {
    event_uid: String,
    track_id: TrackId,
    artist: String,
    album_artist: Option<String>,
    title: String,
    album: Option<String>,
    genre: Option<String>,
    recording_mbid: Option<String>,
    release_mbid: Option<String>,
    artist_mbids: Option<String>,
    isrc: Option<String>,
    duration_ms: u64,
    codec: Option<String>,
    sample_rate: Option<u32>,
    bit_depth: Option<u8>,
    is_stream: bool,
    listened_ms: u64,
    threshold_ms: u64,
    counted: bool,
}

impl ActivePlaySession {
    fn to_completed_play(&self, outcome: &'static str, increment_track: bool) -> CompletedPlay {
        CompletedPlay {
            event_uid: Some(self.event_uid.clone()),
            track_id: Some(self.track_id),
            artist: self.artist.clone(),
            album_artist: self.album_artist.clone(),
            title: self.title.clone(),
            album: self.album.clone(),
            genre: self.genre.clone(),
            recording_mbid: self.recording_mbid.clone(),
            release_mbid: self.release_mbid.clone(),
            artist_mbids: self.artist_mbids.clone(),
            isrc: self.isrc.clone(),
            duration_ms: if self.is_stream {
                self.listened_ms
            } else {
                self.duration_ms
            },
            listened_ms: self.listened_ms,
            track_duration_ms: if self.is_stream { 0 } else { self.duration_ms },
            outcome,
            codec: self.codec.clone(),
            sample_rate: self.sample_rate,
            bit_depth: self.bit_depth,
            source: if self.is_stream { "radio" } else { "local" },
            increment_track,
        }
    }
}

fn non_empty_opt(s: &str) -> Option<String> {
    let trimmed = s.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn first_tag_opt(tags: &rb_core::TagMap, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|k| tags.get_first(k).and_then(non_empty_opt))
}

fn joined_tag_ids(tags: &rb_core::TagMap, keys: &[&str]) -> Option<String> {
    let mut ids: Vec<String> = Vec::new();
    for k in keys {
        for raw in tags.get_all(k) {
            for part in rb_core::TagMap::split_multi_value_iter(raw) {
                if !ids.iter().any(|existing| existing == part) {
                    ids.push(part.to_string());
                }
            }
        }
    }
    (!ids.is_empty()).then(|| ids.join(";"))
}

fn build_session(track: &Track, is_stream: bool) -> ActivePlaySession {
    let duration_ms = track.effective_duration_ms();
    let artist = rb_titlefmt::resolve_field("artist", track).text;
    let album_artist = non_empty_opt(&rb_titlefmt::resolve_field("album artist", track).text)
        .filter(|aa| aa != artist.trim());
    let title = rb_titlefmt::resolve_field("title", track).text;
    let album = non_empty_opt(&rb_titlefmt::resolve_field("album", track).text);
    let genre = track
        .tags
        .get_all("GENRE")
        .iter()
        .flat_map(|v| rb_core::TagMap::split_multi_value_iter(v))
        .collect::<Vec<_>>()
        .join("; ");
    let recording_mbid = first_tag_opt(
        &track.tags,
        &[
            "MUSICBRAINZ_TRACKID",
            "MUSICBRAINZ TRACK ID",
            "MUSICBRAINZ_RECORDINGID",
        ],
    );
    let release_mbid = first_tag_opt(
        &track.tags,
        &[
            "MUSICBRAINZ_ALBUMID",
            "MUSICBRAINZ ALBUM ID",
            "MUSICBRAINZ_RELEASEID",
        ],
    );
    let artist_mbids =
        joined_tag_ids(&track.tags, &["MUSICBRAINZ_ARTISTID", "MUSICBRAINZ ARTIST ID"]);
    let isrc = joined_tag_ids(&track.tags, &["ISRC", "TSRC"]);
    let codec = if is_stream {
        Some("Radio".to_string())
    } else {
        non_empty_opt(&track.audio.codec)
    };
    let sample_rate = (track.audio.sample_rate > 0).then_some(track.audio.sample_rate);
    ActivePlaySession {
        event_uid: rb_library::new_event_uid(),
        track_id: track.id,
        artist: if artist.trim().is_empty() {
            "Unknown Artist".to_string()
        } else {
            artist.trim().to_string()
        },
        album_artist,
        title: if title.trim().is_empty() {
            track
                .path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Unknown Track")
                .to_string()
        } else {
            title.trim().to_string()
        },
        album,
        genre: non_empty_opt(&genre),
        recording_mbid,
        release_mbid,
        artist_mbids,
        isrc,
        duration_ms,
        codec,
        sample_rate,
        bit_depth: track.audio.bit_depth,
        is_stream,
        listened_ms: 0,
        threshold_ms: compute_play_count_threshold_ms(duration_ms, is_stream),
        counted: false,
    }
}

/// Tracks active listening time so `play_count` and `play_history` record after a real
/// listening threshold (for both local tracks and live radio ICY segments).
#[derive(Default)]
pub(crate) struct PlayCountTracker {
    active: Option<ActivePlaySession>,
    last_tick: Option<Instant>,
}

impl PlayCountTracker {
    pub(crate) fn on_track_started(&mut self, track: &Track) -> Option<CompletedPlay> {
        let prev = self.finalize_active_session();
        self.last_tick = Some(Instant::now());
        self.active = Some(build_session(track, track.is_stream()));
        prev
    }

    pub(crate) fn on_stream_metadata(&mut self, track: &Track) -> Option<CompletedPlay> {
        let prev = self.finalize_active_session();
        self.last_tick = Some(Instant::now());
        self.active = Some(build_session(track, true));
        prev
    }

    pub(crate) fn tick(&mut self, state: PlaybackState, abx_active: bool) -> Option<CompletedPlay> {
        let now = Instant::now();
        let dt_ms = self
            .last_tick
            .replace(now)
            .map(|prev| now.saturating_duration_since(prev).as_millis() as u64)
            .unwrap_or(0)
            .min(1000);
        self.advance_ms(state, abx_active, dt_ms)
    }

    pub(crate) fn advance_ms(
        &mut self,
        state: PlaybackState,
        abx_active: bool,
        dt_ms: u64,
    ) -> Option<CompletedPlay> {
        if state != PlaybackState::Playing || abx_active {
            return None;
        }
        let sess = self.active.as_mut()?;
        sess.listened_ms = sess.listened_ms.saturating_add(dt_ms);
        if sess.is_stream || sess.counted || sess.listened_ms < sess.threshold_ms {
            return None;
        }
        sess.counted = true;
        let outcome = classify_local_outcome(sess.listened_ms, sess.duration_ms);
        Some(sess.to_completed_play(outcome, true))
    }

    pub(crate) fn on_stop_or_clear(&mut self) -> Option<CompletedPlay> {
        let prev = self.finalize_active_session();
        self.active = None;
        self.last_tick = None;
        prev
    }

    fn finalize_active_session(&mut self) -> Option<CompletedPlay> {
        let sess = self.active.take()?;
        if sess.is_stream {
            if sess.listened_ms >= sess.threshold_ms {
                return Some(sess.to_completed_play(rb_library::PLAY_OUTCOME_COMPLETED, false));
            }
            if sess.listened_ms >= MIN_SKIP_LISTEN_MS {
                return Some(sess.to_completed_play(rb_library::PLAY_OUTCOME_SKIPPED, false));
            }
            return None;
        }
        if sess.counted {
            let outcome = classify_local_outcome(sess.listened_ms, sess.duration_ms);
            return Some(sess.to_completed_play(outcome, false));
        }
        if sess.listened_ms >= MIN_SKIP_LISTEN_MS {
            return Some(sess.to_completed_play(rb_library::PLAY_OUTCOME_SKIPPED, false));
        }
        None
    }
}

/// Owns playback transport state, queue, history, shuffle deck, volume, and ReplayGain settings.
pub(crate) struct PlaybackController {
    pub(crate) playing_track_id: Option<TrackId>,
    pub(crate) playing_row_idx: Option<usize>,
    pub(crate) abx_playback_active: bool,
    pub(crate) play_tracker: PlayCountTracker,
    pub(crate) play_history: Vec<TrackId>,
    pub(crate) queue: Vec<TrackId>,
    pub(crate) queue_labels: HashMap<TrackId, String>,
    pub(crate) queued_next_from_queue: Option<TrackId>,
    pub(crate) stop_after_current: bool,
    pub(crate) follows_cursor: bool,
    pub(crate) cursor_follows_playback: bool,
    pub(crate) order: PlaybackOrder,
    pub(crate) random_seed: u64,
    pub(crate) shuffle_order: Vec<usize>,
    pub(crate) shuffle_cursor: usize,
    pub(crate) library_play_tracks: Vec<TrackId>,
    pub(crate) volume: f32,
    pub(crate) muted: bool,
    pub(crate) replay_gain_mode: ReplayGainMode,
    pub(crate) rg_preamp_db: f32,
    pub(crate) rg_prevent_clipping: bool,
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
            abx_playback_active: false,
            play_tracker: PlayCountTracker::default(),
            play_history: Vec::new(),
            queue: Vec::new(),
            queue_labels: HashMap::new(),
            queued_next_from_queue: None,
            stop_after_current: false,
            follows_cursor,
            cursor_follows_playback,
            order,
            random_seed: 0x9e37_79b9_7f4a_7c15,
            shuffle_order: Vec::new(),
            shuffle_cursor: 0,
            library_play_tracks: Vec::new(),
            volume,
            muted,
            replay_gain_mode,
            rg_preamp_db,
            rg_prevent_clipping,
        }
    }

    pub(crate) fn effective_volume(&self) -> f32 {
        if self.muted { 0.0 } else { self.volume }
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

    pub(crate) fn clear_playing(&mut self) {
        self.stop_after_current = false;
        self.playing_track_id = None;
        self.playing_row_idx = None;
        self.play_tracker.on_stop_or_clear();
    }

    pub(crate) fn sync_playing_row(&mut self, visible_track_ids: &[TrackId]) {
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

    pub(crate) fn next_row_index(&self, current: usize, visible_len: usize) -> Option<usize> {
        next_index_for_order(
            self.order,
            current,
            visible_len,
            &self.shuffle_order,
            self.shuffle_cursor,
            self.random_seed,
        )
    }

    pub(crate) fn resolve_next_track_candidate(
        &self,
        visible_track_ids: &[TrackId],
        primary_row: Option<usize>,
        track_index: &HashMap<TrackId, usize>,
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
        {
            return Some((tid, false));
        }
        if let Some(cur_row) = self.playing_row_idx {
            let next_idx = self.next_row_index(cur_row, visible_track_ids.len())?;
            let tid = visible_track_ids.get(next_idx).copied()?;
            return Some((tid, false));
        }
        if !self.library_play_tracks.is_empty()
            && let Some(cur_tid) = self.playing_track_id
            && let Some(lib_pos) = self.library_play_tracks.iter().position(|&id| id == cur_tid)
            && let Some(next_lib) = next_index_for_order(
                self.order,
                lib_pos,
                self.library_play_tracks.len(),
                &[],
                0,
                self.random_seed,
            )
            && let Some(&tid) = self.library_play_tracks.get(next_lib)
        {
            return Some((tid, false));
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

    pub(crate) fn resolve_next_play_target(
        &mut self,
        visible_track_ids: &[TrackId],
        primary_row: Option<usize>,
    ) -> Option<(TrackId, Option<usize>)> {
        if !self.queue.is_empty() {
            let tid = self.queue.remove(0);
            self.rebuild_queue_labels();
            return Some((tid, None));
        }
        if self.follows_cursor
            && let Some(cursor_row) = primary_row
            && Some(cursor_row) != self.playing_row_idx
            && let Some(&tid) = visible_track_ids.get(cursor_row)
        {
            return Some((tid, Some(cursor_row)));
        }
        if let Some(cur_row) = self.playing_row_idx
            && let Some(idx) = self.next_row_index(cur_row, visible_track_ids.len())
            && let Some(&tid) = visible_track_ids.get(idx)
        {
            return Some((tid, Some(idx)));
        }
        if !self.library_play_tracks.is_empty()
            && let Some(cur_tid) = self.playing_track_id
            && let Some(lib_pos) = self.library_play_tracks.iter().position(|&id| id == cur_tid)
            && let Some(next_lib) = next_index_for_order(
                self.order,
                lib_pos,
                self.library_play_tracks.len(),
                &[],
                0,
                self.random_seed,
            )
            && let Some(&tid) = self.library_play_tracks.get(next_lib)
        {
            return Some((tid, None));
        }
        visible_track_ids.first().copied().map(|tid| (tid, Some(0)))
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
        if self.queued_next_from_queue == Some(tid) && self.queue.first().copied() == Some(tid) {
            self.queue.remove(0);
            self.rebuild_queue_labels();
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

impl KassetteApp {
    pub(crate) fn toggle_play_pause(&mut self) {
        match self.audio.metrics.state() {
            rb_core::PlaybackState::Playing => self.audio.send(AudioCommand::Pause),
            rb_core::PlaybackState::Paused => self.audio.send(AudioCommand::Resume),
            rb_core::PlaybackState::Stopped => {
                let row = self.playlist.primary_row.unwrap_or(0);
                self.play_visible_row(row);
            }
        }
    }

    pub(crate) fn handle_seekbar_interaction(&mut self, new_ms: u64, committed: bool) {
        if committed {
            self.audio.send(AudioCommand::SeekMs(new_ms));
            self.last_live_seek_ms = new_ms;
            self.last_live_seek = std::time::Instant::now();
            self.seeking_ms = None;
        } else {
            self.seeking_ms = Some(new_ms);
            let (min_interval_ms, min_delta_ms) = if self.audio.metrics.is_ffmpeg_active() {
                (280, 400)
            } else {
                (65, 150)
            };
            if self.last_live_seek.elapsed() >= std::time::Duration::from_millis(min_interval_ms)
                && new_ms.abs_diff(self.last_live_seek_ms) >= min_delta_ms
            {
                self.audio.send(AudioCommand::SeekMs(new_ms));
                self.last_live_seek_ms = new_ms;
                self.last_live_seek = std::time::Instant::now();
            }
        }
    }

    pub(crate) fn stop_playback(&mut self) {
        self.scrobble_tracker
            .on_stop_or_clear(&self.lastfm, self.scrobble_tx.as_ref());
        if let Some(done) = self.playback.play_tracker.on_stop_or_clear() {
            self.record_completed_play(done);
        }
        self.playback.clear_playing();
        self.audio.send(AudioCommand::Stop);
        self.refresh_active_autoplaylist_if_stale();
    }

    pub(crate) fn toggle_mute(&mut self) {
        let effective = self.playback.toggle_mute();
        self.audio.send(AudioCommand::SetVolume(effective));
    }

    pub(crate) fn apply_volume_change(&mut self, new_vol: f32) {
        let effective = self.playback.set_volume(new_vol);
        self.audio.send(AudioCommand::SetVolume(effective));
    }

    pub(crate) fn sync_playing_row_idx(&mut self) {
        self.playback.sync_playing_row(&self.playlist.visible_track_ids);
    }

    pub(crate) fn rebuild_shuffle_deck(&mut self) {
        self.playback.rebuild_shuffle_deck(
            &self.playlist.visible_track_ids,
            &self.catalog.track_index,
            &self.catalog.tracks,
        );
    }

    pub(crate) fn play_visible_row(&mut self, row_idx: usize) {
        let Some(&tid) = self.playlist.visible_track_ids.get(row_idx) else {
            return;
        };
        self.playback.library_play_tracks.clear();
        self.play_track_id(tid, Some(row_idx), true);
    }

    pub(crate) fn play_library_tracks(&mut self, ids: &[TrackId], start_tid: Option<TrackId>) {
        if ids.is_empty() {
            return;
        }
        let target = start_tid.unwrap_or(ids[0]);
        self.playback.library_play_tracks = ids.to_vec();
        self.play_track_id(target, None, true);
    }

    pub(crate) fn play_track_id(
        &mut self,
        tid: TrackId,
        row_idx: Option<usize>,
        record_history: bool,
    ) {
        let Some(track) = self.get_track(tid).cloned() else {
            return;
        };
        self.playback.abx_playback_active = false;
        self.playback.queued_next_from_queue = None;
        self.playback.random_seed = mix_seed(self.playback.random_seed ^ (tid.0 as u64));
        if record_history {
            self.playback.record_history(tid);
        }
        let rg = self.playback.linear_gain_for(&track);
        self.audio.send(AudioCommand::PlayTrack {
            track,
            replay_gain_linear: rg,
        });
        self.playback.playing_track_id = Some(tid);
        self.playback.playing_row_idx = row_idx.or_else(|| {
            self.playlist.visible_track_ids.iter().position(|&id| id == tid)
        });
        self.queue_next_track();
    }

    pub(crate) fn queue_next_track(&mut self) {
        let Some((tid, from_queue)) = self.playback.resolve_next_track_candidate(
            &self.playlist.visible_track_ids,
            self.playlist.primary_row,
            &self.catalog.track_index,
        ) else {
            self.playback.queued_next_from_queue = None;
            self.audio.send(AudioCommand::QueueNext(None));
            return;
        };
        let Some((track_clone, rg)) = self
            .get_track(tid)
            .map(|t| (t.clone(), self.playback.linear_gain_for(t)))
        else {
            self.playback.queued_next_from_queue = None;
            self.audio.send(AudioCommand::QueueNext(None));
            return;
        };
        self.playback.queued_next_from_queue = from_queue.then_some(tid);
        self.audio
            .send(AudioCommand::QueueNext(Some((track_clone, rg))));
    }

    pub(crate) fn enqueue_tracks(&mut self, tids: &[TrackId], front: bool) {
        if tids.is_empty() {
            return;
        }
        self.playback.enqueue(tids, front);
        self.queue_next_track();
    }

    pub(crate) fn remove_tracks_from_queue(&mut self, tids: &[TrackId]) {
        if self.playback.remove_from_queue(tids) {
            self.queue_next_track();
        }
    }

    pub(crate) fn flush_queue(&mut self) {
        self.playback.clear_queue();
        self.queue_next_track();
    }

    pub(crate) fn play_next(&mut self) {
        if let Some((tid, row_opt)) = self
            .playback
            .resolve_next_play_target(&self.playlist.visible_track_ids, self.playlist.primary_row)
        {
            if row_opt.is_some() {
                self.playback.library_play_tracks.clear();
            }
            self.play_track_id(tid, row_opt, true);
        }
    }

    pub(crate) fn play_prev(&mut self) {
        if let Some((tid, row_opt)) = self
            .playback
            .resolve_prev_play_target(&self.playlist.visible_track_ids)
        {
            if row_opt.is_some() {
                self.playback.library_play_tracks.clear();
            }
            self.play_track_id(tid, row_opt, false);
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
    fn play_count_tracker_requires_threshold_and_ignores_pauses_and_skips() {
        assert_eq!(compute_play_count_threshold_ms(180_000, false), 90_000);
        assert_eq!(compute_play_count_threshold_ms(900_000, false), 240_000);
        assert_eq!(compute_play_count_threshold_ms(4_000, false), 3_000);
        assert_eq!(compute_play_count_threshold_ms(2_000, false), 2_000);
        assert_eq!(compute_play_count_threshold_ms(0, true), 30_000);

        let make_local = |id: i64| -> Track {
            let mut tags = rb_core::TagMap::new();
            tags.set_single("ARTIST", "Artist");
            tags.set_single("TITLE", format!("Song {id}"));
            tags.set_single("MUSICBRAINZ_TRACKID", format!("rec-{id}"));
            tags.set_single("MUSICBRAINZ_ALBUMID", "rel-album-1");
            tags.set_multi("MUSICBRAINZ_ARTISTID", "art-1; art-2");
            tags.set_single("ISRC", "USRC17607839");
            Track {
                id: TrackId(id),
                path: std::path::PathBuf::from(format!("/music/{id}.flac")),
                subsong_index: None,
                start_ms: None,
                end_ms: None,
                file_size: 1000,
                modified_unix_secs: 0,
                added_unix_secs: 0,
                last_played_unix_secs: None,
                audio: rb_core::AudioProperties {
                    duration_ms: 10_000,
                    sample_rate: 96_000,
                    bit_depth: Some(24),
                    codec: "FLAC".into(),
                    ..Default::default()
                },
                replay_gain: rb_core::ReplayGainInfo::default(),
                tags,
                rating: None,
                play_count: 0,
                in_library: true,
            }
        };

        let mut tracker = PlayCountTracker::default();
        let t1 = make_local(1);
        let t2 = make_local(2);
        let t3 = make_local(3);
        assert!(tracker.on_track_started(&t1).is_none()); // 5s threshold
        assert_eq!(tracker.advance_ms(PlaybackState::Playing, false, 1_000), None);
        // Very brief (< 2s) skip is ignored:
        assert!(tracker.on_track_started(&t3).is_none());
        assert_eq!(tracker.advance_ms(PlaybackState::Playing, false, 3_000), None);
        assert_eq!(tracker.advance_ms(PlaybackState::Paused, false, 10_000), None);
        assert_eq!(tracker.advance_ms(PlaybackState::Playing, true, 10_000), None);
        // Skipping intentionally (2s..threshold) logs a 'skipped' event without play_count bump:
        let skipped = tracker
            .on_track_started(&t2)
            .expect("t3 skip after 3s logged as skipped");
        assert_eq!(skipped.track_id, Some(TrackId(3)));
        assert_eq!(skipped.outcome, rb_library::PLAY_OUTCOME_SKIPPED);
        assert_eq!(skipped.listened_ms, 3_000);
        assert_eq!(skipped.track_duration_ms, 10_000);
        assert!(!skipped.increment_track);

        assert_eq!(tracker.advance_ms(PlaybackState::Playing, false, 4_000), None);
        let done = tracker
            .advance_ms(PlaybackState::Playing, false, 1_500)
            .expect("t2 completes threshold at 5.5s");
        assert_eq!(done.track_id, Some(TrackId(2)));
        assert!(done.increment_track);
        assert_eq!(done.source, "local");
        assert_eq!(done.outcome, rb_library::PLAY_OUTCOME_PARTIAL);
        assert_eq!(done.listened_ms, 5_500);
        assert_eq!(done.track_duration_ms, 10_000);
        assert_eq!(done.codec.as_deref(), Some("FLAC"));
        assert_eq!(done.sample_rate, Some(96_000));
        assert_eq!(done.bit_depth, Some(24));
        assert_eq!(done.recording_mbid.as_deref(), Some("rec-2"));
        assert_eq!(done.release_mbid.as_deref(), Some("rel-album-1"));
        assert_eq!(done.artist_mbids.as_deref(), Some("art-1;art-2"));
        assert_eq!(done.isrc.as_deref(), Some("USRC17607839"));
        // Only increments once per session:
        assert_eq!(tracker.advance_ms(PlaybackState::Playing, false, 4_500), None);
        // Repeating/switching after >= 90% upgrades the same event_uid to 'completed':
        let finalized = tracker
            .on_track_started(&t2)
            .expect("finalizes completed duration on track transition");
        assert_eq!(finalized.event_uid, done.event_uid);
        assert_eq!(finalized.outcome, rb_library::PLAY_OUTCOME_COMPLETED);
        assert_eq!(finalized.listened_ms, 10_000);
        assert!(!finalized.increment_track);

        let rep = tracker
            .advance_ms(PlaybackState::Playing, false, 5_000)
            .expect("repeat counts again");
        assert_eq!(rep.track_id, Some(TrackId(2)));
        assert_ne!(rep.event_uid, done.event_uid);

        // Radio ICY segment records on next metadata if listened >= 30s:
        let mut radio = Track::new_stream(
            std::path::PathBuf::from("https://radio.example.com/live"),
            Some("Station"),
        );
        radio.id = TrackId(99);
        assert!(tracker.on_track_started(&radio).is_some()); // finalizes t2 repeat session
        radio.tags.set_single("ARTIST", "Alpha");
        radio.tags.set_single("TITLE", "First");
        // Switching away immediately (< 2s) discards placeholder:
        assert!(tracker.on_stream_metadata(&radio).is_none());
        assert_eq!(
            tracker.advance_ms(PlaybackState::Playing, false, 35_000),
            None
        );
        radio.tags.set_single("ARTIST", "Beta");
        radio.tags.set_single("TITLE", "Second");
        let seg = tracker
            .on_stream_metadata(&radio)
            .expect("radio segment >= 30s recorded on switch");
        assert_eq!(seg.artist, "Alpha");
        assert_eq!(seg.title, "First");
        assert_eq!(seg.duration_ms, 35_000);
        assert_eq!(seg.listened_ms, 35_000);
        assert_eq!(seg.track_duration_ms, 0);
        assert_eq!(seg.outcome, rb_library::PLAY_OUTCOME_COMPLETED);
        assert_eq!(seg.codec.as_deref(), Some("Radio"));
        assert_eq!(seg.source, "radio");
        assert!(!seg.increment_track);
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
}
