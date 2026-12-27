pub use rb_core::utc_year_start_unix;

use rb_core::{TagMap, Track, TrackId};
use rb_library::{
    LibraryDb, LibraryError, PLAY_OUTCOME_PARTIAL, PLAY_OUTCOME_SKIPPED, PlayHistoryEntry,
};
use std::borrow::Borrow;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InsightRange {
    #[default]
    AllTime,
    Last7Days,
    Last30Days,
    ThisYear,
}

impl InsightRange {
    pub const ALL: [Self; 4] = [
        Self::AllTime,
        Self::Last7Days,
        Self::Last30Days,
        Self::ThisYear,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::AllTime => "All Time",
            Self::Last7Days => "7 Days",
            Self::Last30Days => "30 Days",
            Self::ThisYear => "This Year",
        }
    }

    pub fn since_unix(self, now_unix: i64) -> Option<i64> {
        match self {
            Self::AllTime => None,
            Self::Last7Days => Some(now_unix.saturating_sub(7 * 86_400)),
            Self::Last30Days => Some(now_unix.saturating_sub(30 * 86_400)),
            Self::ThisYear => Some(utc_year_start_unix(now_unix)),
        }
    }
}

#[derive(Debug, Clone)]
pub struct InsightAlbum {
    pub artist: String,
    pub album: String,
    pub total_plays: u64,
    pub track_count: usize,
    pub sample_track_id: Option<TrackId>,
}

/// Aggregated statistics computed from `play_history` entries within an optional time window.
#[derive(Debug, Clone, Default)]
pub struct PlayHistorySummary {
    pub total_plays: u64,
    pub completed_plays: u64,
    pub partial_plays: u64,
    pub total_skips: u64,
    pub identified_plays: u64,
    pub total_listened_ms: u64,
    pub top_artists: Vec<(String, u64, Option<TrackId>)>,
    pub top_albums: Vec<(String, String, u64, Option<TrackId>)>,
    pub top_genres: Vec<(String, u64)>,
    pub quality_buckets: Vec<(String, u64, u64)>,
    pub most_skipped: Vec<(String, String, u64, Option<TrackId>)>,
    pub recent: Vec<PlayHistoryEntry>,
}

struct AlbumCountSlot {
    artist: String,
    album: String,
    plays: u64,
    sample_track_id: Option<TrackId>,
}

struct SkipCountSlot {
    artist: String,
    title: String,
    skips: u64,
    track_id: Option<TrackId>,
}

fn push_unique_ci(out: &mut Vec<String>, candidate: &str) {
    let trimmed = candidate.trim();
    if trimmed.is_empty() || out.iter().any(|s| s.eq_ignore_ascii_case(trimmed)) {
        return;
    }
    out.push(trimmed.to_string());
}

fn resolve_track_artist_names(track: &Track) -> Vec<String> {
    let mut out = Vec::new();
    for v in track.tags.get_all("ARTIST") {
        for part in TagMap::split_multi_value_iter(v) {
            push_unique_ci(&mut out, part);
        }
    }
    if !out.is_empty() {
        return out;
    }
    for key in ["ALBUM ARTIST", "ALBUMARTIST"] {
        for v in track.tags.get_all(key) {
            for part in TagMap::split_multi_value_iter(v) {
                push_unique_ci(&mut out, part);
            }
        }
        if !out.is_empty() {
            return out;
        }
    }
    out.push("Unknown Artist".to_string());
    out
}

fn resolve_history_artists(entry: &PlayHistoryEntry) -> Vec<String> {
    let mut out = Vec::new();
    for part in TagMap::split_multi_value_iter(entry.artist.trim()) {
        push_unique_ci(&mut out, part);
    }
    if out.is_empty()
        && let Some(aa) = entry.album_artist.as_deref()
    {
        for part in TagMap::split_multi_value_iter(aa.trim()) {
            push_unique_ci(&mut out, part);
        }
    }
    out
}

struct PlayHistoryAccumulator {
    recent_limit: usize,
    summary: PlayHistorySummary,
    artist_counts: HashMap<String, (String, u64, Option<TrackId>)>,
    album_counts: HashMap<(String, String), AlbumCountSlot>,
    genre_counts: HashMap<String, (String, u64)>,
    quality_counts: HashMap<String, (String, u64, u64)>,
    skip_counts: HashMap<(String, String), SkipCountSlot>,
}

impl PlayHistoryAccumulator {
    fn new(recent_limit: usize) -> Self {
        Self {
            recent_limit,
            summary: PlayHistorySummary::default(),
            artist_counts: HashMap::new(),
            album_counts: HashMap::new(),
            genre_counts: HashMap::new(),
            quality_counts: HashMap::new(),
            skip_counts: HashMap::new(),
        }
    }

    fn push(&mut self, entry: PlayHistoryEntry) {
        if entry.outcome == PLAY_OUTCOME_SKIPPED {
            self.summary.total_skips += 1;
            let a = entry.artist.trim();
            let t = entry.title.trim();
            if !a.is_empty() && !t.is_empty() {
                let s_key = (a.to_ascii_lowercase(), t.to_ascii_lowercase());
                let slot = self.skip_counts.entry(s_key).or_insert_with(|| SkipCountSlot {
                    artist: a.to_string(),
                    title: t.to_string(),
                    skips: 0,
                    track_id: entry.track_id,
                });
                slot.skips += 1;
                if slot.track_id.is_none() {
                    slot.track_id = entry.track_id;
                }
            }
            return;
        }
        self.summary.total_plays += 1;
        if entry.outcome == PLAY_OUTCOME_PARTIAL {
            self.summary.partial_plays += 1;
        } else {
            self.summary.completed_plays += 1;
        }
        if entry.recording_mbid.is_some() || entry.isrc.is_some() {
            self.summary.identified_plays += 1;
        }
        let effective_ms = if entry.listened_ms > 0 {
            entry.listened_ms
        } else {
            entry.duration_ms
        };
        self.summary.total_listened_ms =
            self.summary.total_listened_ms.saturating_add(effective_ms);

        if let Some(q_lbl) = format_quality_bucket(
            &entry.source,
            entry.codec.as_deref(),
            entry.sample_rate,
            entry.bit_depth,
        ) {
            let q_slot = self
                .quality_counts
                .entry(q_lbl.to_ascii_lowercase())
                .or_insert_with(|| (q_lbl, 0, 0));
            q_slot.1 += 1;
            q_slot.2 = q_slot.2.saturating_add(effective_ms);
        }

        for artist_name in resolve_history_artists(&entry) {
            let a_key = artist_name.to_ascii_lowercase();
            let a_slot = self
                .artist_counts
                .entry(a_key)
                .or_insert_with(|| (artist_name, 0, entry.track_id));
            a_slot.1 += 1;
            if a_slot.2.is_none() {
                a_slot.2 = entry.track_id;
            }
        }

        let album_artist_raw = entry
            .album_artist
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(entry.artist.trim());
        let album_artist = TagMap::split_multi_value_iter(album_artist_raw)
            .next()
            .unwrap_or(album_artist_raw)
            .trim();
        if !album_artist.is_empty()
            && let Some(alb) = entry.album.as_deref().map(str::trim).filter(|s| !s.is_empty())
        {
            let alb_key = (album_artist.to_ascii_lowercase(), alb.to_ascii_lowercase());
            let alb_slot = self.album_counts.entry(alb_key).or_insert_with(|| AlbumCountSlot {
                artist: album_artist.to_string(),
                album: alb.to_string(),
                plays: 0,
                sample_track_id: entry.track_id,
            });
            alb_slot.plays += 1;
            if alb_slot.sample_track_id.is_none() {
                alb_slot.sample_track_id = entry.track_id;
            }
        }

        if let Some(genre_raw) = entry.genre.as_deref() {
            for g in TagMap::split_multi_value_iter(genre_raw) {
                let g_key = g.to_ascii_lowercase();
                let g_slot = self
                    .genre_counts
                    .entry(g_key)
                    .or_insert_with(|| (g.to_string(), 0));
                g_slot.1 += 1;
            }
        }

        if self.summary.recent.len() < self.recent_limit {
            self.summary.recent.push(entry);
        }
    }

    fn finish(mut self) -> PlayHistorySummary {
        let mut artists: Vec<_> = self.artist_counts.into_values().collect();
        artists.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        artists.truncate(10);
        self.summary.top_artists = artists;

        let mut albums: Vec<_> = self
            .album_counts
            .into_values()
            .map(|s| (s.artist, s.album, s.plays, s.sample_track_id))
            .collect();
        albums.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
        albums.truncate(10);
        self.summary.top_albums = albums;

        let mut genres: Vec<_> = self.genre_counts.into_values().collect();
        genres.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        genres.truncate(8);
        self.summary.top_genres = genres;

        let mut quality: Vec<_> = self.quality_counts.into_values().collect();
        quality.sort_by(|a, b| {
            b.2.cmp(&a.2)
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| a.0.cmp(&b.0))
        });
        quality.truncate(8);
        self.summary.quality_buckets = quality;

        let mut skipped: Vec<_> = self
            .skip_counts
            .into_values()
            .map(|s| (s.artist, s.title, s.skips, s.track_id))
            .collect();
        skipped.sort_by(|a, b| {
            b.2.cmp(&a.2)
                .then_with(|| a.0.cmp(&b.0))
                .then_with(|| a.1.cmp(&b.1))
        });
        skipped.truncate(8);
        self.summary.most_skipped = skipped;

        self.summary
    }
}

fn format_quality_bucket(
    source: &str,
    codec: Option<&str>,
    sample_rate: Option<u32>,
    bit_depth: Option<u8>,
) -> Option<String> {
    if source.eq_ignore_ascii_case("radio") {
        return Some("Radio".to_string());
    }
    let raw_codec = codec.map(str::trim).filter(|s| !s.is_empty())?;
    if raw_codec.eq_ignore_ascii_case("Radio") {
        return Some("Radio".to_string());
    }
    let codec_upper = raw_codec.to_ascii_uppercase();
    let format_khz = |sr: u32| -> String {
        if sr.is_multiple_of(1000) {
            format!("{}", sr / 1000)
        } else {
            format!("{:.1}", sr as f32 / 1000.0)
        }
    };
    Some(
        match (bit_depth.filter(|&b| b > 0), sample_rate.filter(|&s| s > 0)) {
            (Some(bd), Some(sr)) => format!("{codec_upper} {bd}/{}", format_khz(sr)),
            (None, Some(sr)) => format!("{codec_upper} {}kHz", format_khz(sr)),
            _ => codec_upper,
        },
    )
}

/// Streams `play_history` rows from `db` and aggregates listening summary metrics.
pub fn summarize_play_history(
    db: &LibraryDb,
    since_unix: Option<i64>,
    recent_limit: usize,
) -> Result<PlayHistorySummary, LibraryError> {
    let mut acc = PlayHistoryAccumulator::new(recent_limit);
    db.visit_play_history_since(since_unix, |entry| acc.push(entry))?;
    Ok(acc.finish())
}

/// Computes `ListeningInsights` for `range` using `db` for play history and entity links.
pub fn compute_listening_insights_from_db(
    tracks: &[impl Borrow<Track>],
    db: &LibraryDb,
    range: InsightRange,
) -> ListeningInsights {
    let now_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let hist = match summarize_play_history(db, range.since_unix(now_unix), 35) {
        Ok(h) => Some(h),
        Err(e) => {
            tracing::warn!("Failed loading play history summary for Insights: {e}");
            None
        }
    };
    let linked_ids = match db.load_linked_track_ids() {
        Ok(ids) => Some(ids),
        Err(e) => {
            tracing::warn!("Failed loading linked track IDs for Insights: {e}");
            None
        }
    };
    compute_listening_insights(tracks, hist.as_ref(), linked_ids.as_ref(), range)
}

#[derive(Debug, Clone, Default)]
pub struct ListeningInsights {
    pub range: InsightRange,
    pub total_tracks: usize,
    pub identified_tracks: usize,
    pub total_plays: u64,
    pub completed_plays: u64,
    pub partial_plays: u64,
    pub total_skips: u64,
    pub identified_plays: u64,
    pub total_listened_ms: u64,
    pub rated_tracks: usize,
    pub top_albums: Vec<InsightAlbum>,
    pub top_artists: Vec<(String, u64, usize)>,
    pub top_genres: Vec<(String, u64)>,
    pub quality_buckets: Vec<(String, u64, u64)>,
    pub most_skipped: Vec<(String, String, u64, Option<TrackId>)>,
    pub recent_plays: Vec<PlayHistoryEntry>,
    pub forgotten_favorites: Vec<TrackId>,
    pub recently_added: Vec<TrackId>,
}

fn track_has_identifier(t: &Track, linked_track_ids: Option<&HashSet<TrackId>>) -> bool {
    linked_track_ids.is_some_and(|set| set.contains(&t.id))
        || t.tags
            .get_first("MUSICBRAINZ_TRACKID")
            .is_some_and(|s| !s.trim().is_empty())
        || t.tags
            .get_first("ISRC")
            .is_some_and(|s| !s.trim().is_empty())
}

pub fn compute_listening_insights(
    tracks: &[impl Borrow<Track>],
    history: Option<&PlayHistorySummary>,
    linked_track_ids: Option<&HashSet<TrackId>>,
    range: InsightRange,
) -> ListeningInsights {
    let mut out = ListeningInsights {
        range,
        ..ListeningInsights::default()
    };

    let mut album_map: HashMap<(String, String), (u64, usize, TrackId)> = HashMap::new();
    let mut artist_map: HashMap<String, (String, u64, usize)> = HashMap::new();
    let mut artist_track_counts: HashMap<String, usize> = HashMap::new();
    let mut album_track_counts: HashMap<(String, String), usize> = HashMap::new();
    let mut genre_fallback: HashMap<String, (String, u64)> = HashMap::new();
    let mut forgotten: Vec<(i64, u32, TrackId)> = Vec::new();
    let mut recent: Vec<(i64, TrackId)> = Vec::new();
    let mut artist_buf = String::with_capacity(64);

    for t in tracks.iter().map(Borrow::borrow).filter(|t| t.in_library) {
        out.total_tracks += 1;
        if track_has_identifier(t, linked_track_ids) {
            out.identified_tracks += 1;
        }
        let plays = t.play_count as u64;
        if range == InsightRange::AllTime {
            out.total_plays += plays;
            out.total_listened_ms = out
                .total_listened_ms
                .saturating_add(plays.saturating_mul(t.effective_duration_ms()));
        }
        if t.rating.is_some() {
            out.rated_tracks += 1;
        }

        for track_artist in resolve_track_artist_names(t) {
            let a_lower = track_artist.to_ascii_lowercase();
            *artist_track_counts.entry(a_lower.clone()).or_insert(0) += 1;
            if range == InsightRange::AllTime {
                let a_entry = artist_map
                    .entry(a_lower)
                    .or_insert_with(|| (track_artist, 0, 0));
                a_entry.1 += plays;
                a_entry.2 += 1;
            }
        }

        artist_buf.clear();
        rb_titlefmt::resolve_field_into("album artist", t, &mut artist_buf);
        let album_artist_key = if artist_buf.trim().is_empty() {
            "Unknown Artist".to_string()
        } else {
            artist_buf.clone()
        };

        if let Some(alb) = t.tags.get_first("ALBUM").map(str::trim).filter(|s| !s.is_empty()) {
            *album_track_counts
                .entry((album_artist_key.to_ascii_lowercase(), alb.to_ascii_lowercase()))
                .or_insert(0) += 1;
            if range == InsightRange::AllTime {
                let entry = album_map
                    .entry((album_artist_key, alb.to_string()))
                    .or_insert((0, 0, t.id));
                entry.0 += plays;
                entry.1 += 1;
            }
        }

        if range == InsightRange::AllTime && plays > 0 {
            for g_raw in t.tags.get_all("GENRE") {
                for g in rb_core::TagMap::split_multi_value_iter(g_raw) {
                    let slot = genre_fallback
                        .entry(g.to_ascii_lowercase())
                        .or_insert_with(|| (g.to_string(), 0));
                    slot.1 += plays;
                }
            }
        }

        if (t.rating.unwrap_or(0) >= 4 || t.play_count >= 3) && t.last_played_unix_secs.is_some() {
            forgotten.push((t.last_played_unix_secs.unwrap_or(0), t.play_count, t.id));
        }
        if t.added_unix_secs > 0 {
            recent.push((t.added_unix_secs, t.id));
        }
    }

    if range == InsightRange::AllTime {
        let mut albums: Vec<InsightAlbum> = album_map
            .into_iter()
            .filter(|(_, (plays, _, _))| *plays > 0)
            .map(|((artist, album), (total_plays, track_count, sample_track_id))| InsightAlbum {
                artist,
                album,
                total_plays,
                track_count,
                sample_track_id: Some(sample_track_id),
            })
            .collect();
        albums.sort_by(|a, b| b.total_plays.cmp(&a.total_plays).then_with(|| a.album.cmp(&b.album)));
        albums.truncate(10);
        out.top_albums = albums;

        let mut artists: Vec<(String, u64, usize)> = artist_map
            .into_values()
            .filter(|(_, plays, _)| *plays > 0)
            .collect();
        artists.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        artists.truncate(10);
        out.top_artists = artists;

        if let Some(h) = history {
            out.recent_plays = h.recent.clone();
            out.completed_plays = h.completed_plays;
            out.partial_plays = h.partial_plays;
            out.total_skips = h.total_skips;
            out.identified_plays = h.identified_plays;
            out.quality_buckets = h.quality_buckets.clone();
            out.most_skipped = h.most_skipped.clone();
            if !h.top_genres.is_empty() {
                out.top_genres = h.top_genres.clone();
            }
        }
        if out.top_genres.is_empty() {
            let mut gs: Vec<_> = genre_fallback.into_values().collect();
            gs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            gs.truncate(8);
            out.top_genres = gs;
        }
    } else if let Some(h) = history {
        out.total_plays = h.total_plays;
        out.completed_plays = h.completed_plays;
        out.partial_plays = h.partial_plays;
        out.total_skips = h.total_skips;
        out.identified_plays = h.identified_plays;
        out.total_listened_ms = h.total_listened_ms;
        out.quality_buckets = h.quality_buckets.clone();
        out.most_skipped = h.most_skipped.clone();
        out.top_albums = h
            .top_albums
            .iter()
            .map(|(artist, album, plays, sample_tid)| InsightAlbum {
                artist: artist.clone(),
                album: album.clone(),
                total_plays: *plays,
                track_count: album_track_counts
                    .get(&(artist.to_ascii_lowercase(), album.to_ascii_lowercase()))
                    .copied()
                    .unwrap_or(0),
                sample_track_id: *sample_tid,
            })
            .collect();
        out.top_artists = h
            .top_artists
            .iter()
            .map(|(artist, plays, _)| {
                (
                    artist.clone(),
                    *plays,
                    artist_track_counts
                        .get(&artist.to_ascii_lowercase())
                        .copied()
                        .unwrap_or(0),
                )
            })
            .collect();
        out.top_genres = h.top_genres.clone();
        out.recent_plays = h.recent.clone();
    }

    forgotten.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
    out.forgotten_favorites = forgotten.into_iter().take(12).map(|x| x.2).collect();

    recent.sort_by_key(|a| std::cmp::Reverse(a.0));
    out.recently_added = recent.into_iter().take(12).map(|x| x.1).collect();

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_year_start_unix_computes_exact_jan_1_boundaries() {
        // 2024-01-01 00:00:00 UTC = 1704067200; 2024-06-15 ~ 1718409600
        assert_eq!(utc_year_start_unix(1_718_409_600), 1_704_067_200);
        // 2025-01-01 00:00:00 UTC = 1735689600 (2024 was leap year)
        assert_eq!(utc_year_start_unix(1_735_689_600), 1_735_689_600);
        assert_eq!(utc_year_start_unix(1_735_689_599), 1_704_067_200);
    }

    #[test]
    fn compute_listening_insights_ranks_albums_and_totals() {
        let make_track = |id: i64, artist: &str, album: &str, plays: u32, rating: Option<u8>, last: Option<i64>| {
            let mut tags = rb_core::TagMap::new();
            tags.set_single("ARTIST", artist);
            tags.set_single("ALBUM", album);
            tags.set_single("GENRE", "Electronic");
            tags.set_single("TITLE", format!("Track {id}"));
            Track {
                id: TrackId(id),
                path: std::path::PathBuf::from(format!("t{id}.flac")),
                subsong_index: None,
                start_ms: None,
                end_ms: None,
                tags,
                audio: rb_core::AudioProperties {
                    duration_ms: 60_000,
                    ..Default::default()
                },
                replay_gain: rb_core::ReplayGainInfo::default(),
                file_size: 1000,
                modified_unix_secs: 0,
                added_unix_secs: 100 + id,
                last_played_unix_secs: last,
                play_count: plays,
                rating,
                in_library: true,
            }
        };
        let mut ext_track = make_track(99, "External", "AdHoc", 40, Some(5), Some(1));
        ext_track.in_library = false;
        let tracks = vec![
            make_track(1, "Artist A", "Album One", 5, Some(5), Some(50)),
            make_track(2, "Artist A", "Album One", 4, None, Some(80)),
            make_track(3, "Artist B", "Album Two", 3, Some(4), Some(10)),
            ext_track,
        ];
        let ins = compute_listening_insights(&tracks, None, None, InsightRange::AllTime);
        assert_eq!(ins.total_tracks, 3);
        assert_eq!(ins.identified_tracks, 0);
        assert_eq!(ins.total_plays, 12);
        assert_eq!(ins.total_listened_ms, 12 * 60_000);
        assert_eq!(ins.rated_tracks, 2);
        assert_eq!(ins.top_albums[0].album, "Album One");
        assert_eq!(ins.top_albums[0].total_plays, 9);
        assert_eq!(ins.forgotten_favorites[0], TrackId(3));
        assert_eq!(ins.top_genres[0], ("Electronic".to_string(), 12));

        let hist = PlayHistorySummary {
            total_plays: 2,
            completed_plays: 2,
            partial_plays: 0,
            total_skips: 1,
            identified_plays: 1,
            total_listened_ms: 240_000,
            top_artists: vec![("Artist B".into(), 2, Some(TrackId(3)))],
            top_albums: vec![("Artist B".into(), "Album Two".into(), 2, Some(TrackId(3)))],
            top_genres: vec![("Ambient".into(), 2)],
            quality_buckets: vec![("FLAC 24/96".into(), 2, 240_000)],
            most_skipped: vec![("Artist A".into(), "Track 1".into(), 1, Some(TrackId(1)))],
            recent: Vec::new(),
        };
        let linked = HashSet::from([TrackId(1)]);
        let win = compute_listening_insights(&tracks, Some(&hist), Some(&linked), InsightRange::Last7Days);
        assert_eq!(win.total_plays, 2);
        assert_eq!(win.total_skips, 1);
        assert_eq!(win.identified_tracks, 1);
        assert_eq!(win.identified_plays, 1);
        assert_eq!(win.quality_buckets[0].0, "FLAC 24/96");
        assert_eq!(win.most_skipped[0].1, "Track 1");
        assert_eq!(win.top_artists[0].0, "Artist B");
        assert_eq!(win.top_albums[0].track_count, 1);
    }

    #[test]
    fn summarize_play_history_aggregates_quality_buckets_genres_and_skips() {
        let mut db = LibraryDb::open_in_memory().unwrap();
        db.record_play_event(&rb_library::PlayHistoryRecord {
            event_uid: Some("u1".into()),
            artist: "Boards of Canada".into(),
            title: "Music Is Math".into(),
            genre: Some("Electronic; IDM".into()),
            duration_ms: 320_000,
            listened_ms: 318_000,
            track_duration_ms: 320_000,
            outcome: rb_library::PLAY_OUTCOME_COMPLETED.into(),
            codec: Some("FLAC".into()),
            sample_rate: Some(96_000),
            bit_depth: Some(24),
            played_at_unix: 1_700_001_000,
            source: "local".into(),
            ..Default::default()
        })
        .unwrap();
        db.record_play_event(&rb_library::PlayHistoryRecord {
            event_uid: Some("u2".into()),
            artist: "Skip Artist".into(),
            title: "Skipped Track".into(),
            duration_ms: 200_000,
            listened_ms: 4_500,
            track_duration_ms: 200_000,
            outcome: PLAY_OUTCOME_SKIPPED.into(),
            codec: Some("MP3".into()),
            sample_rate: Some(44_100),
            played_at_unix: 1_700_002_000,
            source: "local".into(),
            ..Default::default()
        })
        .unwrap();

        let summary = summarize_play_history(&db, None, 10).unwrap();
        assert_eq!(summary.total_plays, 1);
        assert_eq!(summary.completed_plays, 1);
        assert_eq!(summary.total_skips, 1);
        assert_eq!(
            summary.quality_buckets,
            vec![("FLAC 24/96".to_string(), 1, 318_000)]
        );
        assert_eq!(
            summary.most_skipped,
            vec![("Skip Artist".into(), "Skipped Track".into(), 1, None)]
        );
        assert_eq!(summary.top_genres.len(), 2);
        assert_eq!(summary.recent.len(), 1);
    }

    #[test]
    fn multi_artist_plays_credit_all_track_artists_without_album_artist_shadowing() {
        let mut db = LibraryDb::open_in_memory().unwrap();
        db.record_play_event(&rb_library::PlayHistoryRecord {
            event_uid: Some("m1".into()),
            artist: "Ay Yola; Alsou".into(),
            album_artist: Some("Ay Yola".into()),
            title: "Ay, Bylbylym".into(),
            album: Some("Ural Batyr".into()),
            duration_ms: 200_000,
            listened_ms: 200_000,
            track_duration_ms: 200_000,
            outcome: rb_library::PLAY_OUTCOME_COMPLETED.into(),
            played_at_unix: 1_700_001_000,
            source: "local".into(),
            ..Default::default()
        })
        .unwrap();
        db.record_play_event(&rb_library::PlayHistoryRecord {
            event_uid: Some("m2".into()),
            artist: "Tyler, The Creator; Kali Uchis".into(),
            album_artist: Some("Various Artists".into()),
            title: "See You Again".into(),
            album: Some("Compilation".into()),
            duration_ms: 180_000,
            listened_ms: 180_000,
            track_duration_ms: 180_000,
            outcome: rb_library::PLAY_OUTCOME_COMPLETED.into(),
            played_at_unix: 1_700_002_000,
            source: "local".into(),
            ..Default::default()
        })
        .unwrap();

        let summary = summarize_play_history(&db, None, 10).unwrap();
        let artist_plays: HashMap<&str, u64> = summary
            .top_artists
            .iter()
            .map(|(n, p, _)| (n.as_str(), *p))
            .collect();
        assert_eq!(artist_plays.get("Ay Yola"), Some(&1));
        assert_eq!(artist_plays.get("Alsou"), Some(&1));
        assert_eq!(artist_plays.get("Tyler, The Creator"), Some(&1));
        assert_eq!(artist_plays.get("Kali Uchis"), Some(&1));
        assert_eq!(artist_plays.get("Various Artists"), None);
        assert_eq!(summary.top_albums.len(), 2);

        let mut tags = rb_core::TagMap::new();
        tags.add_multi("ARTIST", "Ay Yola; Alsou");
        tags.set_single("ALBUM ARTIST", "Ay Yola");
        tags.set_single("ALBUM", "Ural Batyr");
        let t = Track {
            id: TrackId(1),
            path: std::path::PathBuf::from("1.flac"),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            tags,
            audio: rb_core::AudioProperties {
                duration_ms: 200_000,
                ..Default::default()
            },
            replay_gain: rb_core::ReplayGainInfo::default(),
            file_size: 1000,
            modified_unix_secs: 0,
            added_unix_secs: 100,
            last_played_unix_secs: None,
            play_count: 4,
            rating: None,
            in_library: true,
        };
        let all = compute_listening_insights(&[t.clone()], None, None, InsightRange::AllTime);
        let all_map: HashMap<&str, (u64, usize)> = all
            .top_artists
            .iter()
            .map(|(n, p, c)| (n.as_str(), (*p, *c)))
            .collect();
        assert_eq!(all_map.get("Ay Yola"), Some(&(4, 1)));
        assert_eq!(all_map.get("Alsou"), Some(&(4, 1)));
        assert_eq!(all.top_albums[0].artist, "Ay Yola");

        let win = compute_listening_insights(&[t], Some(&summary), None, InsightRange::Last7Days);
        let alsou = win.top_artists.iter().find(|(n, _, _)| n == "Alsou").unwrap();
        assert_eq!((alsou.1, alsou.2), (1, 1));
    }
}

