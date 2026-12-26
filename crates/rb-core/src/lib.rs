pub mod tools;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Unique identifier for a track in the library database.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct TrackId(pub i64);

/// Unique identifier for a playlist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PlaylistId(pub i64);

/// Audio stream technical properties.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioProperties {
    pub sample_rate: u32,
    pub channels: u16,
    pub bit_depth: Option<u8>,
    pub bitrate_kbps: Option<u32>,
    pub duration_ms: u64,
    pub codec: String,
}

/// ReplayGain loudness metadata (EBU R128 / ReplayGain 2.0).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ReplayGainInfo {
    pub track_gain_db: Option<f32>,
    pub track_peak: Option<f32>,
    pub album_gain_db: Option<f32>,
    pub album_peak: Option<f32>,
}

impl ReplayGainInfo {
    /// Computes the linear amplitude multiplier for the requested mode.
    pub fn linear_gain(&self, mode: ReplayGainMode, preamp_db: f32, prevent_clipping: bool) -> f32 {
        let (gain_db, peak) = match mode {
            ReplayGainMode::Off => return 1.0,
            ReplayGainMode::Track => (self.track_gain_db.or(self.album_gain_db), self.track_peak.or(self.album_peak)),
            ReplayGainMode::Album => (self.album_gain_db.or(self.track_gain_db), self.album_peak.or(self.track_peak)),
        };

        let Some(db) = gain_db else {
            return 1.0;
        };

        let mut linear = 10.0_f32.powf((db + preamp_db) / 20.0);
        if prevent_clipping
            && let Some(p) = peak
            && p > 0.0
            && linear * p > 1.0
        {
            linear = 1.0 / p;
        }
        linear
    }
}

/// Case-insensitive multi-value metadata tag store (foobar2000 style).
/// Keys are normalized to ASCII uppercase.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagMap {
    fields: BTreeMap<String, Vec<String>>,
}

impl TagMap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn normalize_key(key: &str) -> String {
        key.trim().to_ascii_uppercase()
    }

    fn normalize_key_cow(key: &str) -> std::borrow::Cow<'_, str> {
        let trimmed = key.trim();
        if trimmed.bytes().all(|b| !b.is_ascii_lowercase()) {
            std::borrow::Cow::Borrowed(trimmed)
        } else {
            std::borrow::Cow::Owned(trimmed.to_ascii_uppercase())
        }
    }

    pub fn is_multi_value_key(key: &str) -> bool {
        let k = Self::normalize_key_cow(key);
        matches!(
            k.as_ref(),
            "ARTIST"
                | "ALBUM ARTIST"
                | "ALBUMARTIST"
                | "GENRE"
                | "COMPOSER"
                | "PERFORMER"
                | "CONDUCTOR"
                | "PRODUCER"
                | "REMIXER"
                | "STYLE"
                | "MOOD"
                | "MUSICBRAINZ_ARTISTID"
                | "MUSICBRAINZ_ALBUMARTISTID"
                | "ISRC"
        )
    }

    pub fn split_multi_value_iter(raw: &str) -> impl Iterator<Item = &str> {
        raw.split([';', '\0'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    pub fn split_multi_value(raw: &str) -> Vec<String> {
        Self::split_multi_value_iter(raw)
            .map(str::to_string)
            .collect()
    }

    pub fn add(&mut self, key: impl AsRef<str>, value: impl Into<String>) {
        let val = value.into();
        if val.is_empty() {
            return;
        }
        let k = Self::normalize_key(key.as_ref());
        self.fields.entry(k).or_default().push(val);
    }

    /// Adds tag value(s), splitting `;`/`\0` for multi-value keys (such as ARTIST/GENRE) without duplicates.
    pub fn add_multi(&mut self, key: impl AsRef<str>, value: &str) {
        let k = Self::normalize_key_cow(key.as_ref());
        if Self::is_multi_value_key(&k) {
            let mut parts = Self::split_multi_value_iter(value).peekable();
            if parts.peek().is_none() {
                return;
            }
            let entry = if let Some(v) = self.fields.get_mut(k.as_ref()) {
                v
            } else {
                self.fields.entry(k.into_owned()).or_default()
            };
            for part in parts {
                if !entry.iter().any(|existing| existing == part) {
                    entry.push(part.to_string());
                }
            }
        } else {
            self.add(k.as_ref(), value);
        }
    }

    pub fn set_single(&mut self, key: impl AsRef<str>, value: impl Into<String>) {
        let k = Self::normalize_key(key.as_ref());
        let val = value.into();
        if val.is_empty() {
            self.fields.remove(&k);
        } else {
            self.fields.insert(k, vec![val]);
        }
    }

    /// Replaces tag key from an edited UI string, splitting `;`/`\0` for multi-value keys.
    pub fn set_multi(&mut self, key: impl AsRef<str>, raw_value: &str) {
        let k = Self::normalize_key(key.as_ref());
        let trimmed = raw_value.trim();
        if trimmed.is_empty() {
            self.fields.remove(&k);
            return;
        }
        if Self::is_multi_value_key(&k) {
            let mut deduped = Vec::new();
            for part in Self::split_multi_value(trimmed) {
                if !deduped.contains(&part) {
                    deduped.push(part);
                }
            }
            if deduped.is_empty() {
                self.fields.remove(&k);
            } else {
                self.fields.insert(k, deduped);
            }
        } else {
            self.fields.insert(k, vec![trimmed.to_string()]);
        }
    }

    pub fn get_first(&self, key: &str) -> Option<&str> {
        let k = Self::normalize_key_cow(key);
        self.fields
            .get(k.as_ref())
            .and_then(|vals| vals.first())
            .map(String::as_str)
    }

    pub fn get_all(&self, key: &str) -> &[String] {
        let k = Self::normalize_key_cow(key);
        self.fields.get(k.as_ref()).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn joined(&self, key: &str, sep: &str) -> Option<String> {
        let vals = self.get_all(key);
        if vals.is_empty() {
            None
        } else {
            Some(vals.join(sep))
        }
    }

    pub fn joined_cow(&self, key: &str, sep: &str) -> Option<std::borrow::Cow<'_, str>> {
        let vals = self.get_all(key);
        match vals {
            [] => None,
            [single] => Some(std::borrow::Cow::Borrowed(single.as_str())),
            _ => Some(std::borrow::Cow::Owned(vals.join(sep))),
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &[String])> {
        self.fields.iter().map(|(k, v)| (k.as_str(), v.as_slice()))
    }

    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }
}

/// A single playable track (either a standalone file or a CUE sub-track).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: TrackId,
    pub path: PathBuf,
    pub subsong_index: Option<u32>,
    /// Start offset in ms for CUE/virtual sub-tracks.
    pub start_ms: Option<u64>,
    /// End offset in ms for CUE/virtual sub-tracks.
    pub end_ms: Option<u64>,
    pub file_size: u64,
    pub modified_unix_secs: i64,
    pub audio: AudioProperties,
    pub replay_gain: ReplayGainInfo,
    pub tags: TagMap,
    pub rating: Option<u8>,
    pub play_count: u32,
    pub added_unix_secs: i64,
    pub last_played_unix_secs: Option<i64>,
    pub in_library: bool,
}

impl Track {
    /// Constructs a non-library `Track` entry representing a live HTTP/HTTPS audio stream.
    pub fn new_stream(path: PathBuf, title: Option<&str>) -> Self {
        let mut tags = TagMap::new();
        let fallback = path.to_string_lossy();
        let resolved_title = title.filter(|s| !s.is_empty()).unwrap_or(&fallback);
        tags.set_single("TITLE", resolved_title);
        Self {
            id: TrackId(0),
            path,
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 0,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties {
                codec: "HTTP Stream".into(),
                ..Default::default()
            },
            replay_gain: ReplayGainInfo::default(),
            tags,
            rating: None,
            play_count: 0,
            in_library: false,
        }
    }

    /// Effective duration of this track (respecting CUE boundaries if set).
    pub fn effective_duration_ms(&self) -> u64 {
        match (self.start_ms, self.end_ms) {
            (Some(s), Some(e)) if e >= s => e - s,
            (Some(s), None) if self.audio.duration_ms >= s => self.audio.duration_ms - s,
            _ => self.audio.duration_ms,
        }
    }

    /// Returns true when the track points to a live HTTP/HTTPS radio stream.
    pub fn is_stream(&self) -> bool {
        self.path
            .to_str()
            .is_some_and(|s| s.starts_with("http://") || s.starts_with("https://"))
    }
}

/// Named playlist containing ordered track IDs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Playlist {
    pub id: PlaylistId,
    pub name: String,
    pub tracks: Vec<TrackId>,
    pub active_index: Option<usize>,
    /// If set, this playlist is an Autoplaylist driven by a query string.
    pub auto_query: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PlaybackState {
    #[default]
    Stopped,
    Playing,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ReplayGainMode {
    #[default]
    Off,
    Track,
    Album,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PlaybackOrder {
    #[default]
    Default,
    RepeatPlaylist,
    RepeatTrack,
    Random,
    ShuffleTracks,
    ShuffleAlbums,
    ShuffleFolders,
}

impl PlaybackOrder {
    pub const ALL: [Self; 7] = [
        Self::Default,
        Self::RepeatPlaylist,
        Self::RepeatTrack,
        Self::Random,
        Self::ShuffleTracks,
        Self::ShuffleAlbums,
        Self::ShuffleFolders,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::RepeatPlaylist => "Repeat (playlist)",
            Self::RepeatTrack => "Repeat (track)",
            Self::Random => "Random",
            Self::ShuffleTracks => "Shuffle (tracks)",
            Self::ShuffleAlbums => "Shuffle (albums)",
            Self::ShuffleFolders => "Shuffle (folders)",
        }
    }
}

/// Formats milliseconds as `[HH:]MM:SS` into `out`.
pub fn format_duration_ms_into(ms: u64, out: &mut String) {
    use std::fmt::Write;
    let total_secs = ms / 1000;
    let secs = total_secs % 60;
    let mins = (total_secs / 60) % 60;
    let hours = total_secs / 3600;
    if hours > 0 {
        let _ = write!(out, "{hours}:{mins:02}:{secs:02}");
    } else {
        let _ = write!(out, "{mins}:{secs:02}");
    }
}

/// Formats milliseconds as `[HH:]MM:SS`.
pub fn format_duration_ms(ms: u64) -> String {
    let mut out = String::with_capacity(8);
    format_duration_ms_into(ms, &mut out);
    out
}

/// Formats an integer with ASCII space thousands separators (e.g. `12 345 678`).
pub fn format_thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (idx, ch) in s.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            out.push(' ');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

/// Converts days since Unix epoch (`1970-01-01`) to `(year, month, day)` in UTC
/// using Howard Hinnant's civil-from-days algorithm.
pub fn utc_civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year, m as u32, d as u32)
}

/// Computes Unix timestamp of Jan 1 00:00:00 UTC for the year containing `unix_secs`.
pub fn utc_year_start_unix(unix_secs: i64) -> i64 {
    let (year, _, _) = utc_civil_from_days(unix_secs.div_euclid(86_400));
    let y_adj = year - 1;
    let era = y_adj.div_euclid(400);
    let yoe = (y_adj - era * 400) as u64;
    let doy = 306_u64; // March 1..Jan 1 offset when m = 1 -> (153*10+2)/5 = 306
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days_jan1 = era * 146_097 + doe as i64 - 719_468;
    days_jan1 * 86_400
}

/// Formats a Unix timestamp (seconds) as `YYYY-MM-DD HH:MM:SS UTC`.
pub fn format_utc_datetime(unix_secs: i64) -> String {
    let secs = unix_secs.max(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    let ss = rem % 60;
    let (year, month, day) = utc_civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02} {hh:02}:{mm:02}:{ss:02} UTC")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::borrow::Cow;

    #[test]
    fn utc_calendar_and_number_formatting_helpers() {
        assert_eq!(format_thousands(0), "0");
        assert_eq!(format_thousands(1_234_567), "1 234 567");
        assert_eq!(utc_year_start_unix(1_718_409_600), 1_704_067_200);
        assert_eq!(utc_year_start_unix(1_735_689_600), 1_735_689_600);
        assert_eq!(utc_year_start_unix(1_735_689_599), 1_704_067_200);
        assert_eq!(format_utc_datetime(1_704_067_200), "2024-01-01 00:00:00 UTC");
    }

    #[test]
    fn tag_map_add_multi_deduplicates_and_joined_cow_borrows_single() {
        let mut tags = TagMap::new();
        tags.add_multi("ARTIST", "  ; ");
        assert!(tags.is_empty());

        tags.add_multi("artist", "Aphex Twin; ");
        assert!(matches!(tags.joined_cow("ARTIST", ", "), Some(Cow::Borrowed("Aphex Twin"))));

        tags.add_multi("ARTIST", "Aphex Twin; Squarepusher");
        assert_eq!(tags.get_all("ARTIST"), &["Aphex Twin", "Squarepusher"]);
        assert!(matches!(
            tags.joined_cow("ARTIST", ", "),
            Some(Cow::Owned(ref s)) if s == "Aphex Twin, Squarepusher"
        ));
    }

    #[test]
    fn new_stream_sets_non_library_http_stream_defaults() {
        let with_title = Track::new_stream(PathBuf::from("https://ice.example.com/radio"), Some("SomaFM"));
        assert!(with_title.is_stream());
        assert!(!with_title.in_library);
        assert_eq!(with_title.audio.codec, "HTTP Stream");
        assert_eq!(with_title.tags.get_first("TITLE"), Some("SomaFM"));

        let fallback = Track::new_stream(PathBuf::from("http://example.com/live"), Some(""));
        assert_eq!(fallback.tags.get_first("TITLE"), Some("http://example.com/live"));
    }
}
