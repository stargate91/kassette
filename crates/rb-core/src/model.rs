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
}

