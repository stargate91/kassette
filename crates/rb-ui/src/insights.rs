use rb_core::{Track, TrackId};
use std::borrow::Borrow;
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub(crate) struct InsightAlbum {
    pub(crate) artist: String,
    pub(crate) album: String,
    pub(crate) total_plays: u64,
    pub(crate) track_count: usize,
    pub(crate) sample_track_id: TrackId,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ListeningInsights {
    pub(crate) total_tracks: usize,
    pub(crate) total_plays: u64,
    pub(crate) total_listened_ms: u64,
    pub(crate) rated_tracks: usize,
    pub(crate) top_albums: Vec<InsightAlbum>,
    pub(crate) top_artists: Vec<(String, u64, usize)>,
    pub(crate) forgotten_favorites: Vec<TrackId>,
    pub(crate) recently_added: Vec<TrackId>,
}

pub(crate) fn compute_listening_insights(tracks: &[impl Borrow<Track>]) -> ListeningInsights {
    let mut out = ListeningInsights::default();

    let mut album_map: HashMap<(String, String), (u64, usize, TrackId)> = HashMap::new();
    let mut artist_map: HashMap<String, (u64, usize)> = HashMap::new();
    let mut forgotten: Vec<(i64, u32, TrackId)> = Vec::new();
    let mut recent: Vec<(i64, TrackId)> = Vec::new();
    let mut artist_buf = String::with_capacity(64);

    for t in tracks.iter().map(Borrow::borrow).filter(|t| t.in_library) {
        out.total_tracks += 1;
        let plays = t.play_count as u64;
        out.total_plays += plays;
        out.total_listened_ms = out
            .total_listened_ms
            .saturating_add(plays.saturating_mul(t.effective_duration_ms()));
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
        let a_entry = artist_map.entry(artist_key.clone()).or_insert((0, 0));
        a_entry.0 += plays;
        a_entry.1 += 1;

        if let Some(alb) = t.tags.get_first("ALBUM").map(str::trim).filter(|s| !s.is_empty()) {
            let entry = album_map
                .entry((artist_key, alb.to_string()))
                .or_insert((0, 0, t.id));
            entry.0 += plays;
            entry.1 += 1;
        }

        if (t.rating.unwrap_or(0) >= 4 || t.play_count >= 3) && t.last_played_unix_secs.is_some() {
            forgotten.push((t.last_played_unix_secs.unwrap_or(0), t.play_count, t.id));
        }
        if t.added_unix_secs > 0 {
            recent.push((t.added_unix_secs, t.id));
        }
    }

    let mut albums: Vec<InsightAlbum> = album_map
        .into_iter()
        .filter(|(_, (plays, _, _))| *plays > 0)
        .map(|((artist, album), (total_plays, track_count, sample_track_id))| InsightAlbum {
            artist,
            album,
            total_plays,
            track_count,
            sample_track_id,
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
    fn compute_listening_insights_ranks_albums_and_totals() {
        let make_track = |id: i64, artist: &str, album: &str, plays: u32, rating: Option<u8>, last: Option<i64>| {
            let mut tags = rb_core::TagMap::new();
            tags.set_single("ARTIST", artist);
            tags.set_single("ALBUM", album);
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
        let ins = compute_listening_insights(&tracks);
        assert_eq!(ins.total_tracks, 3);
        assert_eq!(ins.total_plays, 12);
        assert_eq!(ins.total_listened_ms, 12 * 60_000);
        assert_eq!(ins.rated_tracks, 2);
        assert_eq!(ins.top_albums[0].album, "Album One");
        assert_eq!(ins.top_albums[0].total_plays, 9);
        assert_eq!(ins.forgotten_favorites[0], TrackId(3));
    }
}

