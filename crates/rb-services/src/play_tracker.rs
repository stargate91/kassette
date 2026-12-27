use rb_core::{PlaybackState, Track, TrackId};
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

pub fn compute_play_count_threshold_ms(duration_ms: u64, is_stream: bool) -> u64 {
    if is_stream || duration_ms == 0 {
        return STREAM_PLAY_COUNT_WAIT_MS;
    }
    let half = duration_ms.saturating_mul(PLAY_COUNT_THRESHOLD_PCT) / 100;
    half.clamp(MIN_PLAY_COUNT_WAIT_MS.min(duration_ms), MAX_PLAY_COUNT_WAIT_MS)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletedPlay {
    pub event_uid: Option<String>,
    pub track_id: Option<TrackId>,
    pub artist: String,
    pub album_artist: Option<String>,
    pub title: String,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub recording_mbid: Option<String>,
    pub release_mbid: Option<String>,
    pub artist_mbids: Option<String>,
    pub isrc: Option<String>,
    pub duration_ms: u64,
    pub listened_ms: u64,
    pub track_duration_ms: u64,
    pub outcome: &'static str,
    pub codec: Option<String>,
    pub sample_rate: Option<u32>,
    pub bit_depth: Option<u8>,
    pub source: &'static str,
    pub increment_track: bool,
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

fn joined_tag_ids(tags: &rb_core::TagMap, key: &str) -> Option<String> {
    let mut ids: Vec<String> = Vec::new();
    for raw in tags.get_all(key) {
        for part in rb_core::TagMap::split_multi_value_iter(raw) {
            if !ids.iter().any(|existing| existing == part) {
                ids.push(part.to_string());
            }
        }
    }
    (!ids.is_empty()).then(|| ids.join(";"))
}

fn joined_multi_tags(tags: &rb_core::TagMap, keys: &[&str]) -> Option<String> {
    for &key in keys {
        let vals = tags.get_all(key);
        if !vals.is_empty() {
            let parts: Vec<&str> = vals
                .iter()
                .flat_map(|v| rb_core::TagMap::split_multi_value_iter(v))
                .collect();
            if !parts.is_empty() {
                return Some(parts.join("; "));
            }
        }
    }
    None
}

fn build_session(track: &Track, is_stream: bool) -> ActivePlaySession {
    let duration_ms = track.effective_duration_ms();
    let artist = joined_multi_tags(
        &track.tags,
        &["ARTIST", "ALBUM ARTIST", "ALBUMARTIST", "COMPOSER", "PERFORMER"],
    )
    .unwrap_or_default();
    let album_artist = joined_multi_tags(&track.tags, &["ALBUM ARTIST", "ALBUMARTIST"])
        .filter(|aa| aa != artist.trim());
    let title = rb_titlefmt::resolve_field("title", track).text;
    let album = non_empty_opt(&rb_titlefmt::resolve_field("album", track).text);
    let genre = joined_multi_tags(&track.tags, &["GENRE"]).unwrap_or_default();
    let recording_mbid = first_tag_opt(&track.tags, &["MUSICBRAINZ_TRACKID"]);
    let release_mbid = first_tag_opt(&track.tags, &["MUSICBRAINZ_ALBUMID"]);
    let artist_mbids = joined_tag_ids(&track.tags, "MUSICBRAINZ_ARTISTID");
    let isrc = joined_tag_ids(&track.tags, "ISRC");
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
pub struct PlayCountTracker {
    active: Option<ActivePlaySession>,
    last_tick: Option<Instant>,
}

impl PlayCountTracker {
    pub fn on_track_started(&mut self, track: &Track) -> Option<CompletedPlay> {
        let prev = self.finalize_active_session();
        self.last_tick = Some(Instant::now());
        // Finite-duration online clips (e.g. YouTube) count as discrete tracks rather than continuous radio.
        let is_live_radio = track.is_stream() && track.effective_duration_ms() == 0;
        self.active = Some(build_session(track, is_live_radio));
        prev
    }

    pub fn on_stream_metadata(&mut self, track: &Track) -> Option<CompletedPlay> {
        let prev = self.finalize_active_session();
        self.last_tick = Some(Instant::now());
        self.active = Some(build_session(track, true));
        prev
    }

    pub fn tick(&mut self, state: PlaybackState, abx_active: bool) -> Option<CompletedPlay> {
        let now = Instant::now();
        let dt_ms = self
            .last_tick
            .replace(now)
            .map(|prev| now.saturating_duration_since(prev).as_millis() as u64)
            .unwrap_or(0)
            .min(1000);
        self.advance_ms(state, abx_active, dt_ms)
    }

    pub fn advance_ms(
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

    pub fn on_stop_or_clear(&mut self) -> Option<CompletedPlay> {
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

#[cfg(test)]
mod tests {
    use super::*;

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

        // Finite-duration YouTube clip increments play_count just like a discrete local track:
        let mut yt = Track::new_stream(
            std::path::PathBuf::from("https://www.youtube.com/watch?v=qDvdxlJsRKQ"),
            Some("Clip Title"),
        );
        yt.id = TrackId(100);
        yt.audio.duration_ms = 10_000;
        yt.audio.codec = "YOUTUBE".into();
        let _ = tracker.on_track_started(&yt);
        let yt_done = tracker
            .advance_ms(PlaybackState::Playing, false, 5_500)
            .expect("finite YouTube clip increments play_count");
        assert!(yt_done.increment_track);
        assert_eq!(yt_done.codec.as_deref(), Some("YOUTUBE"));
        let mut tags = rb_core::TagMap::new();
        tags.add_multi("ARTIST", "Ay Yola; Alsou");
        tags.set_single("ALBUM ARTIST", "Ay Yola");
        tags.set_single("TITLE", "Ay, Bylbylym");
        let mut multi_trk = Track {
            id: TrackId(101),
            path: std::path::PathBuf::from("/music/101.flac"),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 1000,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: rb_core::AudioProperties {
                duration_ms: 10_000,
                ..Default::default()
            },
            replay_gain: rb_core::ReplayGainInfo::default(),
            tags,
            rating: None,
            play_count: 0,
            in_library: true,
        };
        let _ = tracker.on_track_started(&multi_trk);
        let multi_done = tracker
            .advance_ms(PlaybackState::Playing, false, 5_500)
            .expect("multi-artist track reaches threshold");
        assert_eq!(multi_done.artist, "Ay Yola; Alsou");
        assert_eq!(multi_done.album_artist.as_deref(), Some("Ay Yola"));

        multi_trk.tags.set_single("ARTIST", "Tyler, The Creator");
        multi_trk.tags.set_single("ALBUM ARTIST", "Tyler, The Creator");
        let _ = tracker.on_track_started(&multi_trk);
        let comma_done = tracker
            .advance_ms(PlaybackState::Playing, false, 5_500)
            .expect("comma artist name reaches threshold");
        assert_eq!(comma_done.artist, "Tyler, The Creator");
        assert_eq!(comma_done.album_artist, None);
    }
}

