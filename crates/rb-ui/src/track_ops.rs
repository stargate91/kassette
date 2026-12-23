use crate::KassetteApp;
use crate::jobs::{DbWriteMsg, ScrobbleCmd};
use rb_core::TrackId;
use rb_services::lastfm;
use rb_services::play_tracker::CompletedPlay;

impl KassetteApp {
    fn enqueue_db_write(&self, msg: DbWriteMsg, op: &str) -> bool {
        let Some(tx) = self.db_writer_tx.as_ref() else {
            return false;
        };
        match tx.send(msg) {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!(
                    "DB background writer channel closed during {op}; falling back to synchronous write: {e}"
                );
                false
            }
        }
    }

    pub(crate) fn record_completed_play(&mut self, play: CompletedPlay) {
        if let Some(tid) = play.track_id
            && !self.catalog.contains(tid)
        {
            return;
        }
        let now_unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let inc_tid = play.increment_track.then_some(play.track_id).flatten();
        let event = rb_library::PlayHistoryRecord {
            event_uid: play.event_uid,
            track_id: play.track_id,
            artist: play.artist,
            album_artist: play.album_artist,
            title: play.title,
            album: play.album,
            genre: play.genre,
            recording_mbid: play.recording_mbid,
            release_mbid: play.release_mbid,
            artist_mbids: play.artist_mbids,
            isrc: play.isrc,
            duration_ms: play.duration_ms,
            listened_ms: play.listened_ms,
            track_duration_ms: play.track_duration_ms,
            outcome: play.outcome.to_string(),
            codec: play.codec,
            sample_rate: play.sample_rate,
            bit_depth: play.bit_depth,
            played_at_unix: now_unix,
            source: play.source.to_string(),
            increment_track: play.increment_track,
        };
        let queued = self.enqueue_db_write(
            DbWriteMsg::RecordPlay(Box::new(event.clone())),
            "play history record",
        );
        if !queued && let Err(e) = self.db.record_play_event(&event) {
            tracing::warn!("Failed to record play event: {e}");
            return;
        }
        if let Some(tid) = inc_tid {
            self.catalog.increment_play_count_in_memory(tid, now_unix);
            self.views.invalidate_play_stats();
            self.playlist.mark_all_autoplaylists_stale();
        } else {
            self.views.insights.invalidate();
        }
    }

    pub(crate) fn reset_tracks_play_count(&mut self, ids: &[TrackId]) {
        let valid_ids: Vec<TrackId> = ids
            .iter()
            .copied()
            .filter(|tid| self.catalog.contains(*tid))
            .collect();
        if valid_ids.is_empty() {
            return;
        }
        let queued = self.enqueue_db_write(
            DbWriteMsg::ResetTracksPlayCount(valid_ids.clone()),
            "play count reset",
        );
        if !queued && let Err(e) = self.db.reset_tracks_play_count_batch(&valid_ids) {
            tracing::error!(
                "Failed to reset play_count for {} track(s): {e}",
                valid_ids.len()
            );
            self.log(format!("DB error resetting play count: {e}"));
            return;
        }
        self.catalog.reset_play_count_in_memory(&valid_ids);
        self.views.invalidate_play_stats();
        self.refresh_autoplaylists();
        self.rebuild_visible_rows();
    }

    pub(crate) fn set_tracks_rating(&mut self, ids: &[TrackId], rating: Option<u8>) {
        let clamped = rating.map(|r| r.clamp(1, 5));
        let valid_ids: Vec<TrackId> = ids
            .iter()
            .copied()
            .filter(|tid| self.catalog.contains(*tid))
            .collect();
        if valid_ids.is_empty() {
            return;
        }
        let queued = self.enqueue_db_write(
            DbWriteMsg::SetTracksRating(valid_ids.clone(), clamped),
            "rating update",
        );
        if !queued && let Err(e) = self.db.set_tracks_rating_batch(&valid_ids, clamped) {
            tracing::error!(
                "Failed to update rating for {} track(s): {e}",
                valid_ids.len()
            );
            self.log(format!("DB error updating rating: {e}"));
            return;
        }
        self.catalog.apply_rating_in_memory(&valid_ids, clamped);
        self.views.insights.invalidate();
        if clamped == Some(5) && self.lastfm.enabled && self.lastfm.auto_love_5star {
            for &tid in &valid_ids {
                if let Some(t) = self.get_track(tid)
                    && let Some(meta) = lastfm::extract_scrobble_meta(t)
                    && let Some(ref tx) = self.scrobble_tx
                {
                    let _ = tx.send(ScrobbleCmd::SetLove {
                        track_id: tid,
                        artist: meta.artist,
                        track: meta.track,
                        loved: true,
                    });
                }
            }
        }
        self.refresh_autoplaylists();
        self.rebuild_visible_rows();
    }

    pub(crate) fn is_track_loved(&self, tid: TrackId) -> bool {
        self.lastfm_status
            .loved_cache
            .is_some_and(|(id, loved)| id == tid && loved)
    }

    pub(crate) fn toggle_track_love(&mut self, tid: TrackId) {
        if !self.lastfm.is_connected() {
            return;
        }
        let Some(t) = self.get_track(tid) else {
            return;
        };
        let Some(meta) = lastfm::extract_scrobble_meta(t) else {
            self.log("Cannot love track on Last.fm: missing ARTIST or TITLE tag.");
            return;
        };
        let next_loved = !self.is_track_loved(tid);
        if let Some(ref tx) = self.scrobble_tx {
            let _ = tx.send(ScrobbleCmd::SetLove {
                track_id: tid,
                artist: meta.artist,
                track: meta.track,
                loved: next_loved,
            });
        }
    }
}

