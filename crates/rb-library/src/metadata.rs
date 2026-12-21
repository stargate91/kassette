use crate::now_unix_secs;
use lofty::file::AudioFile;
use lofty::prelude::{Accessor, ItemKey, TaggedFileExt};
use rb_core::{AudioProperties, ReplayGainInfo, TagMap, Track, TrackId};
use std::path::Path;
use std::time::UNIX_EPOCH;

const AUDIO_EXTENSIONS: &[&str] = &[
    "flac", "mp3", "ogg", "oga", "m4a", "mp4", "aac", "alac", "wav", "aiff", "aif", "caf", "mkv",
    "mka", "webm", "wv", "ape", "opus",
];

pub fn is_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| AUDIO_EXTENSIONS.iter().any(|&a| ext.eq_ignore_ascii_case(a)))
}

/// Reads metadata and audio stream properties from a file using `lofty`.
pub fn read_track_metadata(path: &Path) -> Result<Track, Box<dyn std::error::Error + Send + Sync>> {
    let meta = std::fs::metadata(path)?;
    let file_size = meta.len();
    let modified_unix_secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    // Skip reading embedded cover art during library/folder scanning so multi-MB artwork
    // payloads aren't allocated and immediately discarded for every track.
    let tagged_file = lofty::probe::Probe::open(path)?
        .options(lofty::config::ParseOptions::new().read_cover_art(false))
        .read()?;
    let props = tagged_file.properties();
    let codec = format!("{:?}", tagged_file.file_type()).to_uppercase();

    let mut tags = TagMap::new();
    let mut rg = ReplayGainInfo::default();

    if let Some(tag) = tagged_file.primary_tag().or_else(|| tagged_file.first_tag()) {
        for item in tag.items() {
            if let Some(val) = item.value().text() {
                let key_owned: String;
                let key_str = match item.key() {
                    ItemKey::TrackTitle => "TITLE",
                    ItemKey::TrackArtist => "ARTIST",
                    ItemKey::AlbumTitle => "ALBUM",
                    ItemKey::AlbumArtist => "ALBUM ARTIST",
                    ItemKey::Genre => "GENRE",
                    ItemKey::RecordingDate | ItemKey::Year => "DATE",
                    ItemKey::TrackNumber => "TRACKNUMBER",
                    ItemKey::DiscNumber => "DISCNUMBER",
                    ItemKey::ReplayGainTrackGain => {
                        rg.track_gain_db = parse_rg_db(val);
                        "REPLAYGAIN_TRACK_GAIN"
                    }
                    ItemKey::ReplayGainTrackPeak => {
                        rg.track_peak = val.trim().parse::<f32>().ok();
                        "REPLAYGAIN_TRACK_PEAK"
                    }
                    ItemKey::ReplayGainAlbumGain => {
                        rg.album_gain_db = parse_rg_db(val);
                        "REPLAYGAIN_ALBUM_GAIN"
                    }
                    ItemKey::ReplayGainAlbumPeak => {
                        rg.album_peak = val.trim().parse::<f32>().ok();
                        "REPLAYGAIN_ALBUM_PEAK"
                    }
                    ItemKey::Composer => "COMPOSER",
                    ItemKey::Comment => "COMMENT",
                    ItemKey::Label => "PUBLISHER",
                    ItemKey::Conductor => "CONDUCTOR",
                    ItemKey::Lyrics | ItemKey::UnsyncLyrics => "LYRICS",
                    other => {
                        if let Some(mapped) = other.map_key(lofty::tag::TagType::VorbisComments) {
                            key_owned = mapped.to_ascii_uppercase();
                        } else {
                            key_owned = format!("{other:?}").to_ascii_uppercase();
                        }
                        key_owned.as_str()
                    }
                };
                tags.add_multi(key_str, val);
            }
        }

        if tags.get_all("TITLE").is_empty()
            && let Some(v) = tag.title()
        {
            tags.add("TITLE", v.as_ref());
        }
        if tags.get_all("ARTIST").is_empty()
            && let Some(v) = tag.artist()
        {
            tags.add_multi("ARTIST", v.as_ref());
        }
        if tags.get_all("ALBUM").is_empty()
            && let Some(v) = tag.album()
        {
            tags.add("ALBUM", v.as_ref());
        }
        if tags.get_all("GENRE").is_empty()
            && let Some(v) = tag.genre()
        {
            tags.add_multi("GENRE", v.as_ref());
        }
        if tags.get_all("DATE").is_empty()
            && let Some(y) = tag.date()
        {
            tags.add("DATE", y.year.to_string());
        }
        if tags.get_all("TRACKNUMBER").is_empty()
            && let Some(t) = tag.track()
        {
            tags.add("TRACKNUMBER", t.to_string());
        }
        if tags.get_all("DISCNUMBER").is_empty()
            && let Some(d) = tag.disk()
        {
            tags.add("DISCNUMBER", d.to_string());
        }
        if tags.get_all("ALBUM ARTIST").is_empty()
            && let Some(aa) = tag.get_string(ItemKey::AlbumArtist)
        {
            tags.add_multi("ALBUM ARTIST", aa);
        }
    }

    Ok(Track {
        id: TrackId(0),
        path: path.to_path_buf(),
        subsong_index: None,
        start_ms: None,
        end_ms: None,
        file_size,
        modified_unix_secs,
        added_unix_secs: now_unix_secs(),
        last_played_unix_secs: None,
        audio: AudioProperties {
            sample_rate: props.sample_rate().unwrap_or(0),
            channels: props.channels().unwrap_or(0) as u16,
            bit_depth: props.bit_depth(),
            bitrate_kbps: props.audio_bitrate(),
            duration_ms: props.duration().as_millis() as u64,
            codec,
        },
        replay_gain: rg,
        tags,
        rating: None,
        play_count: 0,
        in_library: false,
    })
}

fn parse_rg_db(s: &str) -> Option<f32> {
    s.split_whitespace().next()?.trim().parse::<f32>().ok()
}

