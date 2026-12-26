use crate::library_catalog::{resolve_library_artists, resolve_track_artists};
use rb_core::{TagMap, Track, TrackId, format_duration_ms};
use serde::{Deserialize, Serialize};
use std::borrow::Borrow;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GridEntityMode {
    #[default]
    Albums,
    AlbumArtists,
    Artists,
}

impl GridEntityMode {
    pub const ALL: [Self; 3] = [Self::Albums, Self::AlbumArtists, Self::Artists];

    pub fn label(self) -> &'static str {
        match self {
            Self::Albums => crate::i18n::t("enums.grid_albums"),
            Self::AlbumArtists => crate::i18n::t("enums.grid_album_artists"),
            Self::Artists => crate::i18n::t("enums.grid_artists"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ArtistSortMode {
    #[default]
    Name,
    MostPlayed,
    MostAlbums,
    MostTracks,
    RecentlyAdded,
}

impl ArtistSortMode {
    pub const ALL: [Self; 5] = [
        Self::Name,
        Self::MostPlayed,
        Self::MostAlbums,
        Self::MostTracks,
        Self::RecentlyAdded,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Name => crate::i18n::t("enums.artist_sort_name"),
            Self::MostPlayed => crate::i18n::t("enums.artist_sort_most_played"),
            Self::MostAlbums => crate::i18n::t("enums.artist_sort_most_albums"),
            Self::MostTracks => crate::i18n::t("enums.artist_sort_most_tracks"),
            Self::RecentlyAdded => crate::i18n::t("enums.artist_sort_recently_added"),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ArtistCard {
    pub(crate) artist: String,
    pub(crate) artist_lower: String,
    pub(crate) initials: String,
    pub(crate) album_count: usize,
    pub(crate) sample_track_id: TrackId,
    pub(crate) sample_album_track_ids: Vec<TrackId>,
    pub(crate) track_ids: Vec<TrackId>,
    pub(crate) total_ms: u64,
    pub(crate) added_max: i64,
    pub(crate) play_count_sum: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AlbumSortMode {
    #[default]
    Artist,
    Album,
    YearDesc,
    RecentlyAdded,
    MostPlayed,
}

impl AlbumSortMode {
    pub const ALL: [Self; 5] = [
        Self::Artist,
        Self::Album,
        Self::YearDesc,
        Self::RecentlyAdded,
        Self::MostPlayed,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Artist => crate::i18n::t("enums.album_sort_artist"),
            Self::Album => crate::i18n::t("enums.album_sort_album"),
            Self::YearDesc => crate::i18n::t("enums.album_sort_year_desc"),
            Self::RecentlyAdded => crate::i18n::t("enums.album_sort_recently_added"),
            Self::MostPlayed => crate::i18n::t("enums.album_sort_most_played"),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct AlbumCard {
    pub(crate) artist: String,
    pub(crate) artists: Vec<String>,
    pub(crate) album: String,
    pub(crate) artist_lower: String,
    pub(crate) album_lower: String,
    pub(crate) year: String,
    pub(crate) sample_track_id: TrackId,
    pub(crate) track_ids: Vec<TrackId>,
    pub(crate) total_ms: u64,
    pub(crate) added_max: i64,
    pub(crate) play_count_sum: u32,
    pub(crate) codec: String,
    pub(crate) sub_label: String,
}

pub(crate) fn build_album_cards(tracks: &[impl Borrow<Track>]) -> Vec<AlbumCard> {
    let mut map: BTreeMap<(String, String), AlbumCard> = BTreeMap::new();
    let mut artist_buf = String::with_capacity(64);
    let mut album_buf = String::with_capacity(64);
    for t_item in tracks {
        let t = t_item.borrow();
        if !t.in_library {
            continue;
        }
        artist_buf.clear();
        rb_titlefmt::resolve_field_into("album artist", t, &mut artist_buf);
        album_buf.clear();
        rb_titlefmt::resolve_field_into("album", t, &mut album_buf);
        let album_str = if album_buf.is_empty() {
            "[Single Tracks]"
        } else {
            album_buf.as_str()
        };
        let artist_lower = artist_buf.to_ascii_lowercase();
        let album_lower = album_str.to_ascii_lowercase();
        let key = (artist_lower.clone(), album_lower.clone());
        let year = t.tags.get_first("DATE").unwrap_or("");
        let entry = map.entry(key).or_insert_with(|| AlbumCard {
            artist: artist_buf.clone(),
            artists: resolve_library_artists(t),
            album: album_str.to_string(),
            artist_lower,
            album_lower,
            year: year.to_string(),
            sample_track_id: t.id,
            track_ids: Vec::new(),
            total_ms: 0,
            added_max: t.added_unix_secs,
            play_count_sum: 0,
            codec: t.audio.codec.clone(),
            sub_label: String::new(),
        });
        if entry.year.is_empty() && !year.is_empty() {
            entry.year = year.to_string();
        }
        entry.track_ids.push(t.id);
        entry.total_ms = entry.total_ms.saturating_add(t.effective_duration_ms());
        entry.added_max = entry.added_max.max(t.added_unix_secs);
        entry.play_count_sum = entry.play_count_sum.saturating_add(t.play_count);
    }
    let mut cards: Vec<AlbumCard> = map.into_values().collect();
    for card in &mut cards {
        card.sub_label = if card.year.is_empty() {
            format!("{} · {}", card.artist, format_duration_ms(card.total_ms))
        } else {
            format!("{} · {}", card.artist, card.year)
        };
    }
    cards
}

/// Extracts up to two uppercase initials for artist monogram fallback badges.
pub(crate) fn artist_initials(name: &str) -> String {
    let mut out = String::with_capacity(2);
    for word in name.split(|c: char| !c.is_alphanumeric()) {
        if let Some(ch) = word.chars().next() {
            if let Some(up) = ch.to_uppercase().next() {
                out.push(up);
            }
            if out.chars().count() >= 2 {
                break;
            }
        }
    }
    if out.is_empty() {
        "?".to_string()
    } else {
        out
    }
}

#[allow(clippy::too_many_arguments)]
fn accumulate_artist_entry(
    map: &mut BTreeMap<String, ArtistCard>,
    seen_albums: &mut HashMap<String, HashSet<String>>,
    candidates: &[String],
    album_lower: &str,
    sample_track_id: TrackId,
    track_ids: &[TrackId],
    total_ms: u64,
    added_max: i64,
    play_count_sum: u32,
) {
    let mut seen_for_item: Vec<String> = Vec::new();
    for raw_name in candidates {
        let trimmed = raw_name.trim();
        let display_name = if trimmed.is_empty() || trimmed == "?" {
            "[Unknown Artist]"
        } else {
            trimmed
        };
        let key = display_name.to_ascii_lowercase();
        if seen_for_item.iter().any(|k| k == &key) {
            continue;
        }
        seen_for_item.push(key.clone());

        let entry = map.entry(key.clone()).or_insert_with(|| ArtistCard {
            artist: display_name.to_string(),
            artist_lower: key.clone(),
            initials: artist_initials(display_name),
            album_count: 0,
            sample_track_id,
            sample_album_track_ids: Vec::with_capacity(4),
            track_ids: Vec::new(),
            total_ms: 0,
            added_max,
            play_count_sum: 0,
        });
        if seen_albums
            .entry(key)
            .or_default()
            .insert(album_lower.to_string())
        {
            entry.album_count += 1;
            if entry.sample_album_track_ids.len() < 4
                && !entry.sample_album_track_ids.contains(&sample_track_id)
            {
                entry.sample_album_track_ids.push(sample_track_id);
            }
        }
        entry.track_ids.extend_from_slice(track_ids);
        entry.total_ms = entry.total_ms.saturating_add(total_ms);
        entry.added_max = entry.added_max.max(added_max);
        entry.play_count_sum = entry.play_count_sum.saturating_add(play_count_sum);
    }
}

/// Aggregates library `AlbumCard`s into per-album-artist cards (< 1 ms for typical libraries).
pub(crate) fn build_artist_cards(album_cards: &[AlbumCard]) -> Vec<ArtistCard> {
    let mut map: BTreeMap<String, ArtistCard> = BTreeMap::new();
    let mut seen_albums: HashMap<String, HashSet<String>> = HashMap::new();
    for alb in album_cards {
        let candidates = if alb.artists.is_empty() {
            std::slice::from_ref(&alb.artist)
        } else {
            alb.artists.as_slice()
        };
        accumulate_artist_entry(
            &mut map,
            &mut seen_albums,
            candidates,
            &alb.album_lower,
            alb.sample_track_id,
            &alb.track_ids,
            alb.total_ms,
            alb.added_max,
            alb.play_count_sum,
        );
    }
    map.into_values().collect()
}

/// Aggregates library tracks directly by track `ARTIST` (falling back to `ALBUM ARTIST` when empty).
pub(crate) fn build_track_artist_cards(tracks: &[impl Borrow<Track>]) -> Vec<ArtistCard> {
    let mut map: BTreeMap<String, ArtistCard> = BTreeMap::new();
    let mut seen_albums: HashMap<String, HashSet<String>> = HashMap::new();
    let mut album_buf = String::with_capacity(64);
    for t_item in tracks {
        let t = t_item.borrow();
        if !t.in_library {
            continue;
        }
        let artists = resolve_track_artists(t);
        album_buf.clear();
        rb_titlefmt::resolve_field_into("album", t, &mut album_buf);
        let album_lower = if album_buf.is_empty() {
            "[single tracks]".to_string()
        } else {
            album_buf.to_ascii_lowercase()
        };
        let tid = [t.id];
        accumulate_artist_entry(
            &mut map,
            &mut seen_albums,
            &artists,
            &album_lower,
            t.id,
            &tid,
            t.effective_duration_ms(),
            t.added_unix_secs,
            t.play_count,
        );
    }
    map.into_values().collect()
}

pub(crate) fn track_matches_album_filter_with_buf(
    t: &Track,
    artist: &str,
    album: Option<&str>,
    buf: &mut String,
) -> bool {
    buf.clear();
    rb_titlefmt::resolve_field_into("album artist", t, buf);
    let mut matches_art = buf.eq_ignore_ascii_case(artist);
    if !matches_art {
        let mut checked_album_artist = false;
        for key in ["ALBUM ARTIST", "ALBUMARTIST"] {
            let vals = t.tags.get_all(key);
            if !vals.is_empty() {
                checked_album_artist = true;
                if vals
                    .iter()
                    .flat_map(|v| TagMap::split_multi_value_iter(v))
                    .any(|part| part.eq_ignore_ascii_case(artist))
                {
                    matches_art = true;
                    break;
                }
            }
        }
        if !matches_art && !checked_album_artist {
            matches_art = t
                .tags
                .get_all("ARTIST")
                .iter()
                .flat_map(|v| TagMap::split_multi_value_iter(v))
                .any(|part| part.eq_ignore_ascii_case(artist));
        }
    }
    if !matches_art {
        return false;
    }
    if let Some(alb) = album {
        buf.clear();
        rb_titlefmt::resolve_field_into("album", t, buf);
        let eff_alb = if buf.is_empty() {
            "[Single Tracks]"
        } else {
            buf.as_str()
        };
        if !eff_alb.eq_ignore_ascii_case(alb) {
            return false;
        }
    }
    true
}

pub(crate) fn track_matches_track_artist(t: &Track, artist: &str) -> bool {
    let mut found_track_artist = false;
    for v in t.tags.get_all("ARTIST") {
        for part in TagMap::split_multi_value_iter(v) {
            let trimmed = part.trim();
            if !trimmed.is_empty() {
                found_track_artist = true;
                if trimmed.eq_ignore_ascii_case(artist) {
                    return true;
                }
            }
        }
    }
    if found_track_artist {
        return false;
    }
    let mut found_album_artist = false;
    for key in ["ALBUM ARTIST", "ALBUMARTIST"] {
        for v in t.tags.get_all(key) {
            for part in TagMap::split_multi_value_iter(v) {
                let trimmed = part.trim();
                if !trimmed.is_empty() {
                    found_album_artist = true;
                    if trimmed.eq_ignore_ascii_case(artist) {
                        return true;
                    }
                }
            }
        }
        if found_album_artist {
            return false;
        }
    }
    artist.eq_ignore_ascii_case("[Unknown Artist]")
}

pub(crate) fn tracks_matching_track_artist(
    tracks: &[impl Borrow<Track>],
    artist: &str,
) -> Vec<TrackId> {
    tracks
        .iter()
        .map(Borrow::borrow)
        .filter(|t| t.in_library && track_matches_track_artist(t, artist))
        .map(|t| t.id)
        .collect()
}

pub(crate) fn tracks_matching_album(
    tracks: &[impl Borrow<Track>],
    artist: &str,
    album: Option<&str>,
) -> Vec<TrackId> {
    let mut buf = String::with_capacity(64);
    tracks
        .iter()
        .map(Borrow::borrow)
        .filter(|t| t.in_library && track_matches_album_filter_with_buf(t, artist, album, &mut buf))
        .map(|t| t.id)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library_tree::tests::make_test_track;

    #[test]
    fn build_album_cards_aggregates_duration_and_counts() {
        let mut t1 = make_test_track(1, "Burial", "Untrue");
        t1.audio.duration_ms = 120_000;
        t1.play_count = 3;
        t1.tags.set_single("DATE", "2007");
        let mut t2 = make_test_track(2, "burial", "untrue");
        t2.audio.duration_ms = 180_000;
        t2.play_count = 2;
        let cards = build_album_cards(&[t1, t2]);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].track_ids, vec![TrackId(1), TrackId(2)]);
        assert_eq!(cards[0].total_ms, 300_000);
        assert_eq!(cards[0].play_count_sum, 5);
        assert_eq!(cards[0].year, "2007");
    }

    #[test]
    fn build_artist_cards_aggregates_albums_samples_and_initials() {
        assert_eq!(artist_initials("Daft Punk"), "DP");
        assert_eq!(artist_initials("Boards of Canada"), "BO");
        assert_eq!(artist_initials("Björk"), "B");

        let mut t1 = make_test_track(1, "Burial", "Untrue");
        t1.audio.duration_ms = 120_000;
        t1.play_count = 3;
        let mut t2 = make_test_track(2, "Burial", "Kindred");
        t2.audio.duration_ms = 240_000;
        t2.play_count = 4;
        let mut t3 = make_test_track(3, "Daft Punk", "Discovery");
        t3.audio.duration_ms = 300_000;

        let albums = build_album_cards(&[t1, t2, t3]);
        let artists = build_artist_cards(&albums);
        assert_eq!(artists.len(), 2);
        let burial = artists.iter().find(|a| a.artist == "Burial").unwrap();
        assert_eq!(burial.album_count, 2);
        assert_eq!(burial.track_ids.len(), 2);
        assert_eq!(burial.sample_album_track_ids.len(), 2);
        assert_eq!(burial.total_ms, 360_000);
        assert_eq!(burial.play_count_sum, 7);
        assert_eq!(burial.initials, "B");
    }

    #[test]
    fn build_artist_cards_splits_multi_value_and_preserves_comma_names() {
        let mut t_multi = make_test_track(1, "", "Auxcast");
        t_multi.tags.set_multi("ARTIST", "Method One; ASC; Indigo");
        t_multi.audio.duration_ms = 3_600_000;

        let mut t_semi = make_test_track(2, "Indigo; Consequence", "Auxcast");
        t_semi.audio.duration_ms = 1_800_000;

        let mut t_comma = make_test_track(3, "Tyler, The Creator", "IGOR");
        t_comma.audio.duration_ms = 240_000;

        let tracks = [t_multi, t_semi, t_comma];
        let albums = build_album_cards(&tracks);
        let artists = build_artist_cards(&albums);

        let names: Vec<&str> = artists.iter().map(|a| a.artist.as_str()).collect();
        assert_eq!(
            names,
            vec!["ASC", "Consequence", "Indigo", "Method One", "Tyler, The Creator"]
        );

        let indigo = artists.iter().find(|a| a.artist == "Indigo").unwrap();
        assert_eq!(indigo.album_count, 1);
        let mut indigo_ids = indigo.track_ids.clone();
        indigo_ids.sort_by_key(|id| id.0);
        assert_eq!(indigo_ids, vec![TrackId(1), TrackId(2)]);
        assert_eq!(indigo.total_ms, 5_400_000);

        assert_eq!(
            tracks_matching_album(&tracks, "ASC", None),
            vec![TrackId(1)]
        );
        assert_eq!(
            tracks_matching_album(&tracks, "Indigo", None),
            vec![TrackId(1), TrackId(2)]
        );
        assert_eq!(
            tracks_matching_album(&tracks, "Tyler, The Creator", None),
            vec![TrackId(3)]
        );
    }

    #[test]
    fn build_track_artist_cards_uses_track_artist_even_when_album_artist_is_various() {
        let mut t1 = make_test_track(1, "", "Compilation");
        t1.tags.set_single("ALBUM ARTIST", "Various Artists");
        t1.tags.set_multi("ARTIST", "Method One; ASC");
        t1.audio.duration_ms = 240_000;

        let mut t2 = make_test_track(2, "", "Compilation");
        t2.tags.set_single("ALBUM ARTIST", "Various Artists");
        t2.tags.set_single("ARTIST", "Indigo");
        t2.audio.duration_ms = 180_000;

        let mut t3 = make_test_track(3, "", "Solo");
        t3.tags.set_single("ALBUM ARTIST", "Burial");
        t3.tags.set_single("ARTIST", "");
        t3.audio.duration_ms = 300_000;

        let tracks = [t1, t2, t3];
        let album_cards = build_album_cards(&tracks);
        let album_artists: Vec<String> = build_artist_cards(&album_cards)
            .into_iter()
            .map(|c| c.artist)
            .collect();
        assert_eq!(album_artists, vec!["Burial", "Various Artists"]);

        let track_artists = build_track_artist_cards(&tracks);
        let names: Vec<&str> = track_artists.iter().map(|c| c.artist.as_str()).collect();
        assert_eq!(names, vec!["ASC", "Burial", "Indigo", "Method One"]);

        assert_eq!(tracks_matching_track_artist(&tracks, "Indigo"), vec![TrackId(2)]);
        assert_eq!(tracks_matching_track_artist(&tracks, "ASC"), vec![TrackId(1)]);
        assert_eq!(tracks_matching_track_artist(&tracks, "Various Artists"), vec![]);
    }
}

