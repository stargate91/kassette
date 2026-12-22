use rb_core::{Track, TrackId};
use rb_library::{PlayHistoryEntry, PlayHistorySummary};
use std::borrow::Borrow;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum InsightRange {
    #[default]
    AllTime,
    Last7Days,
    Last30Days,
    ThisYear,
}

impl InsightRange {
    pub(crate) const ALL: [Self; 4] = [
        Self::AllTime,
        Self::Last7Days,
        Self::Last30Days,
        Self::ThisYear,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::AllTime => "All Time",
            Self::Last7Days => "7 Days",
            Self::Last30Days => "30 Days",
            Self::ThisYear => "This Year",
        }
    }

    pub(crate) fn since_unix(self, now_unix: i64) -> Option<i64> {
        match self {
            Self::AllTime => None,
            Self::Last7Days => Some(now_unix.saturating_sub(7 * 86_400)),
            Self::Last30Days => Some(now_unix.saturating_sub(30 * 86_400)),
            Self::ThisYear => Some(utc_year_start_unix(now_unix)),
        }
    }
}

/// Computes Unix timestamp of Jan 1 00:00:00 UTC for the year containing `unix_secs`.
pub(crate) fn utc_year_start_unix(unix_secs: i64) -> i64 {
    let days = unix_secs.div_euclid(86_400);
    // Howard Hinnant civil-from-days algorithm
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);

    // Days from epoch to (year, 1, 1)
    let y_adj = year - 1;
    let era2 = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
    let yoe2 = (y_adj - era2 * 400) as u64;
    let doy2 = 306_u64; // March 1..Jan 1 offset when m = 1 -> (153*10+2)/5 = 306
    let doe2 = yoe2 * 365 + yoe2 / 4 - yoe2 / 100 + doy2;
    let days_jan1 = era2 * 146_097 + doe2 as i64 - 719_468;
    days_jan1 * 86_400
}

#[derive(Debug, Clone)]
pub(crate) struct InsightAlbum {
    pub(crate) artist: String,
    pub(crate) album: String,
    pub(crate) total_plays: u64,
    pub(crate) track_count: usize,
    pub(crate) sample_track_id: Option<TrackId>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ListeningInsights {
    pub(crate) range: InsightRange,
    pub(crate) total_tracks: usize,
    pub(crate) identified_tracks: usize,
    pub(crate) total_plays: u64,
    pub(crate) completed_plays: u64,
    pub(crate) partial_plays: u64,
    pub(crate) total_skips: u64,
    pub(crate) identified_plays: u64,
    pub(crate) total_listened_ms: u64,
    pub(crate) rated_tracks: usize,
    pub(crate) top_albums: Vec<InsightAlbum>,
    pub(crate) top_artists: Vec<(String, u64, usize)>,
    pub(crate) top_genres: Vec<(String, u64)>,
    pub(crate) quality_buckets: Vec<(String, u64, u64)>,
    pub(crate) most_skipped: Vec<(String, String, u64, Option<TrackId>)>,
    pub(crate) recent_plays: Vec<PlayHistoryEntry>,
    pub(crate) forgotten_favorites: Vec<TrackId>,
    pub(crate) recently_added: Vec<TrackId>,
}

fn track_has_identifier(t: &Track, linked_track_ids: Option<&HashSet<TrackId>>) -> bool {
    linked_track_ids.is_some_and(|set| set.contains(&t.id))
        || t.tags
            .get_first("MUSICBRAINZ_TRACKID")
            .is_some_and(|s| !s.trim().is_empty())
        || t.tags
            .get_first("MUSICBRAINZ TRACK ID")
            .is_some_and(|s| !s.trim().is_empty())
        || t.tags
            .get_first("ISRC")
            .is_some_and(|s| !s.trim().is_empty())
}

pub(crate) fn compute_listening_insights(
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
    let mut artist_map: HashMap<String, (u64, usize)> = HashMap::new();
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

        artist_buf.clear();
        rb_titlefmt::resolve_field_into("album artist", t, &mut artist_buf);
        let artist_key = if artist_buf.trim().is_empty() {
            "Unknown Artist".to_string()
        } else {
            artist_buf.clone()
        };
        *artist_track_counts
            .entry(artist_key.to_ascii_lowercase())
            .or_insert(0) += 1;
        if range == InsightRange::AllTime {
            let a_entry = artist_map.entry(artist_key.clone()).or_insert((0, 0));
            a_entry.0 += plays;
            a_entry.1 += 1;
        }

        if let Some(alb) = t.tags.get_first("ALBUM").map(str::trim).filter(|s| !s.is_empty()) {
            *album_track_counts
                .entry((artist_key.to_ascii_lowercase(), alb.to_ascii_lowercase()))
                .or_insert(0) += 1;
            if range == InsightRange::AllTime {
                let entry = album_map
                    .entry((artist_key, alb.to_string()))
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
            .into_iter()
            .filter(|(_, (plays, _))| *plays > 0)
            .map(|(name, (plays, cnt))| (name, plays, cnt))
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
}

