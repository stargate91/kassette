use crate::tags::TagMap;
use serde::{Deserialize, Serialize};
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

    /// Returns explicit `track.rating` if set, otherwise parses the track's `RATING` metadata tag.
    pub fn effective_rating(&self) -> Option<u8> {
        self.rating
            .or_else(|| self.tags.get_first("RATING").and_then(parse_rating_tag))
    }

    /// Effective duration of this track (respecting CUE boundaries if set).
    pub fn effective_duration_ms(&self) -> u64 {
        match (self.start_ms, self.end_ms) {
            (Some(s), Some(e)) if e >= s => e - s,
            (Some(s), Some(e)) => {
                tracing::warn!(
                    "Invalid CUE bounds (end_ms {e} < start_ms {s}) for {}; falling back to audio duration",
                    self.path.display()
                );
                self.audio.duration_ms
            }
            (Some(s), None) if self.audio.duration_ms >= s => self.audio.duration_ms - s,
            (Some(s), None) => {
                tracing::warn!(
                    "CUE start_ms {s} exceeds audio duration {} ms for {}; falling back to audio duration",
                    self.audio.duration_ms,
                    self.path.display()
                );
                self.audio.duration_ms
            }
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

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn parses_rating_tag_scales_and_falls_back_in_effective_rating() {
        assert_eq!(parse_rating_tag("4"), Some(4));
        assert_eq!(parse_rating_tag("4.0"), Some(4));
        assert_eq!(parse_rating_tag("4/5"), Some(4));
        assert_eq!(parse_rating_tag("80"), Some(4));
        assert_eq!(parse_rating_tag("196"), Some(4));
        assert_eq!(parse_rating_tag("★★★★★"), Some(5));
        assert_eq!(parse_rating_tag("0"), None);

        let mut trk = Track::new_stream(PathBuf::from("https://example.com/a"), Some("T"));
        trk.tags.set_single("RATING", "80");
        assert_eq!(trk.rating, None);
        assert_eq!(trk.effective_rating(), Some(4));
        trk.rating = Some(2);
        assert_eq!(trk.effective_rating(), Some(2));
    }
}

/// Maps an ID3v2 `POPM` byte (`0..=255`) to 1..=5 stars (`0` = unrated).
pub fn popm_byte_to_stars(byte: u8) -> Option<u8> {
    match byte {
        0 => None,
        1..=31 => Some(1),
        32..=95 => Some(2),
        96..=159 => Some(3),
        160..=223 => Some(4),
        224..=255 => Some(5),
    }
}

/// Maps 1..=5 stars to canonical Windows/foobar2000/Mp3tag ID3v2 `POPM` byte values.
pub fn stars_to_popm_byte(stars: u8) -> u8 {
    match stars {
        0 => 0,
        1 => 1,
        2 => 64,
        3 => 128,
        4 => 196,
        _ => 255,
    }
}

/// Parses common rating tag formats (`"1"`..`"5"`, `"4.0"`, `"4/5"`, `20..=100` pct, `1..=255` POPM, or `"★★★★"`)
/// into normalized 1..=5 stars.
pub fn parse_rating_tag(raw: &str) -> Option<u8> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let stars_count = trimmed.chars().filter(|&c| c == '★').count();
    if stars_count > 0 {
        return Some((stars_count as u8).clamp(1, 5));
    }
    if let Some((num_s, den_s)) = trimmed.split_once('/') {
        if let (Ok(num), Ok(den)) = (num_s.trim().parse::<f32>(), den_s.trim().parse::<f32>())
            && num.is_finite()
            && den.is_finite()
            && den > 0.0
        {
            if num <= 0.0 {
                return None;
            }
            return Some(((num / den) * 5.0).round().clamp(1.0, 5.0) as u8);
        }
        tracing::debug!("Ignoring unparseable fractional RATING tag: {trimmed:?}");
        return None;
    }
    let Ok(v) = trimmed.parse::<f32>() else {
        tracing::debug!("Ignoring non-numeric RATING tag: {trimmed:?}");
        return None;
    };
    if !v.is_finite() || v < 0.0 {
        tracing::debug!("Ignoring invalid negative/non-finite RATING tag: {trimmed:?}");
        return None;
    }
    if v == 0.0 {
        return None;
    }
    if v <= 5.0 {
        Some(v.round().clamp(1.0, 5.0) as u8)
    } else if v <= 10.0 {
        Some((v / 2.0).round().clamp(1.0, 5.0) as u8)
    } else if v <= 100.0 {
        Some((v / 20.0).round().clamp(1.0, 5.0) as u8)
    } else if v <= 255.0 {
        popm_byte_to_stars(v.round() as u8)
    } else {
        tracing::debug!("Ignoring out-of-range RATING tag value: {trimmed:?}");
        None
    }
}

