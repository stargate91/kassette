use crate::KassetteApp;
use rb_audio::AudioCommand;
use rb_core::TrackId;

#[derive(Default)]
pub(crate) struct QueueActions {
    pub(crate) queue_flush: bool,
    pub(crate) queue_remove_ids: Vec<TrackId>,
    pub(crate) queue_remove_idx: Option<usize>,
    pub(crate) queue_move: Option<(usize, isize)>,
    pub(crate) queue_add: Option<(Vec<TrackId>, bool)>,
    pub(crate) queue_play_idx: Option<usize>,
    pub(crate) seek_ms: Option<u64>,
    pub(crate) play_or_add_stream: Option<(String, String, bool)>,
    pub(crate) play_tracks_ids: Option<(Vec<TrackId>, bool)>,
}

impl QueueActions {
    pub(crate) fn apply(self, app: &mut KassetteApp) {
        if self.queue_flush {
            app.flush_queue();
        }
        if !self.queue_remove_ids.is_empty() {
            app.remove_tracks_from_queue(&self.queue_remove_ids);
        }
        if let Some(idx) = self.queue_remove_idx
            && app.playback.remove_queue_index(idx)
        {
            app.queue_next_track();
        }
        if let Some((idx, delta)) = self.queue_move
            && app.playback.move_queue_item(idx, delta)
        {
            app.queue_next_track();
        }
        if let Some((tids, front)) = self.queue_add {
            app.enqueue_tracks(&tids, front);
        }
        if let Some(idx) = self.queue_play_idx
            && let Some(tid) = app.playback.take_queue_index(idx)
        {
            app.play_track_id(tid, None, true);
        }
        if let Some(ms) = self.seek_ms {
            app.audio.send(AudioCommand::SeekMs(ms));
        }
        if let Some((url, name, play_now)) = self.play_or_add_stream {
            app.add_or_insert_stream_track(&url, Some(&name), play_now);
        }
        if let Some((mut ids, shuffle)) = self.play_tracks_ids
            && !ids.is_empty()
        {
            if shuffle {
                app.playback.shuffle_slice(&mut ids);
            }
            app.play_library_tracks(&ids, None);
        }
    }
}

