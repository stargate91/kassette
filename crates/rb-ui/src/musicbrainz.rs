use serde::Deserialize;
use std::time::Duration;

const MB_USER_AGENT: &str = "Kassette/0.1 (Desktop Audio Player; https://github.com/stargate91/kassette)";

#[derive(Debug, Clone)]
pub(crate) struct MbTrackInfo {
    pub(crate) number: String,
    pub(crate) disc: u32,
    pub(crate) title: String,
    pub(crate) length_ms: Option<u64>,
}

#[derive(Debug, Clone)]
pub(crate) struct MbReleaseCandidate {
    pub(crate) mbid: String,
    pub(crate) title: String,
    pub(crate) artist: String,
    pub(crate) date: String,
    pub(crate) country: String,
    pub(crate) label: String,
    pub(crate) track_count: usize,
    pub(crate) tracks: Vec<MbTrackInfo>,
}

#[derive(Deserialize)]
struct MbArtistCredit {
    #[serde(default)]
    name: String,
    #[serde(default)]
    joinphrase: String,
}

#[derive(Deserialize)]
struct MbLabelInfo {
    label: Option<MbNamed>,
}

#[derive(Deserialize)]
struct MbNamed {
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct MbMediaItem {
    #[serde(default)]
    position: u32,
    #[serde(rename = "track-count", default)]
    track_count: usize,
    #[serde(default)]
    tracks: Vec<MbTrackRaw>,
}

#[derive(Deserialize)]
struct MbTrackRaw {
    #[serde(default)]
    number: String,
    #[serde(default)]
    title: String,
    length: Option<u64>,
}

#[derive(Deserialize)]
struct MbReleaseRaw {
    #[serde(default)]
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    date: String,
    #[serde(default)]
    country: String,
    #[serde(rename = "track-count", default)]
    track_count: usize,
    #[serde(rename = "artist-credit", default)]
    artist_credit: Vec<MbArtistCredit>,
    #[serde(rename = "label-info", default)]
    label_info: Vec<MbLabelInfo>,
    #[serde(default)]
    media: Vec<MbMediaItem>,
}

#[derive(Deserialize)]
struct MbSearchResponse {
    #[serde(default)]
    releases: Vec<MbReleaseRaw>,
}

fn format_artist_credit(credits: &[MbArtistCredit]) -> String {
    let mut out = String::new();
    for c in credits {
        out.push_str(&c.name);
        out.push_str(&c.joinphrase);
    }
    out.trim().to_string()
}

fn convert_release_raw(r: MbReleaseRaw) -> MbReleaseCandidate {
    let artist = format_artist_credit(&r.artist_credit);
    let label = r
        .label_info
        .first()
        .and_then(|li| li.label.as_ref())
        .map(|l| l.name.trim().to_string())
        .unwrap_or_default();
    let mut tracks = Vec::new();
    let mut media_sum = 0_usize;
    for m in r.media {
        let disc = m.position.max(1);
        media_sum += m.track_count.max(m.tracks.len());
        for t in m.tracks {
            tracks.push(MbTrackInfo {
                number: t.number,
                disc,
                title: t.title,
                length_ms: t.length,
            });
        }
    }
    let track_count = r.track_count.max(media_sum).max(tracks.len());
    MbReleaseCandidate {
        mbid: r.id,
        title: r.title,
        artist,
        date: r.date,
        country: r.country,
        label,
        track_count,
        tracks,
    }
}

pub(crate) fn parse_mb_search_json(raw: &str) -> Result<Vec<MbReleaseCandidate>, String> {
    let resp: MbSearchResponse =
        serde_json::from_str(raw).map_err(|e| format!("Invalid MusicBrainz search JSON: {e}"))?;
    Ok(resp
        .releases
        .into_iter()
        .filter(|r| !r.id.is_empty() && !r.title.is_empty())
        .map(convert_release_raw)
        .collect())
}

pub(crate) fn parse_mb_release_detail_json(raw: &str) -> Result<MbReleaseCandidate, String> {
    let r: MbReleaseRaw =
        serde_json::from_str(raw).map_err(|e| format!("Invalid MusicBrainz release JSON: {e}"))?;
    if r.id.is_empty() {
        return Err("MusicBrainz release payload missing ID".into());
    }
    Ok(convert_release_raw(r))
}

fn url_encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

pub(crate) fn search_releases(artist: &str, album: &str) -> Result<Vec<MbReleaseCandidate>, String> {
    let a = artist.trim();
    let alb = album.trim();
    let query = match (a.is_empty(), alb.is_empty()) {
        (false, false) => format!("artist:\"{a}\" AND release:\"{alb}\""),
        (true, false) => format!("release:\"{alb}\""),
        (false, true) => format!("artist:\"{a}\""),
        (true, true) => return Err("Enter an artist or album name to search MusicBrainz.".into()),
    };

    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .user_agent(MB_USER_AGENT)
        .build()
        .new_agent();

    let url = format!(
        "https://musicbrainz.org/ws/2/release/?query={}&fmt=json&limit=12",
        url_encode_query(&query)
    );
    let mut resp = agent
        .get(&url)
        .call()
        .map_err(|e| format!("MusicBrainz request failed: {e}"))?;
    let body = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("Failed reading MusicBrainz response: {e}"))?;
    parse_mb_search_json(&body)
}

pub(crate) fn fetch_release_details_and_cover(
    mbid: &str,
    fetch_cover: bool,
) -> Result<(MbReleaseCandidate, Option<Vec<u8>>), String> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(12)))
        .user_agent(MB_USER_AGENT)
        .build()
        .new_agent();

    let url = format!(
        "https://musicbrainz.org/ws/2/release/{}?inc=recordings+artists+labels&fmt=json",
        url_encode_query(mbid.trim())
    );
    let mut resp = agent
        .get(&url)
        .call()
        .map_err(|e| format!("MusicBrainz release lookup failed: {e}"))?;
    let body = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("Failed reading release details: {e}"))?;
    let release = parse_mb_release_detail_json(&body)?;

    let cover_bytes = if fetch_cover {
        let cover_url = format!(
            "https://coverartarchive.org/release/{}/front-500",
            url_encode_query(mbid.trim())
        );
        match agent.get(&cover_url).call() {
            Ok(mut r) => match r.body_mut().read_to_vec() {
                Ok(bytes) if rb_library::ops::detect_image_mime(&bytes).is_some() => Some(bytes),
                Ok(_) => {
                    tracing::warn!("Cover Art Archive returned unrecognized image bytes for {mbid}");
                    None
                }
                Err(e) => {
                    tracing::warn!("Failed reading Cover Art Archive body for {mbid}: {e}");
                    None
                }
            },
            Err(ureq::Error::StatusCode(404)) => None,
            Err(e) => {
                tracing::warn!("Cover Art Archive lookup failed for {mbid}: {e}");
                None
            }
        }
    } else {
        None
    };

    Ok((release, cover_bytes))
}

pub(crate) fn apply_release_to_track(
    track: &mut rb_core::Track,
    release: &MbReleaseCandidate,
    track_idx: usize,
) {
    if !release.artist.trim().is_empty() {
        track.tags.set_single("ARTIST", release.artist.trim());
        track.tags.set_single("ALBUM ARTIST", release.artist.trim());
    }
    if !release.title.trim().is_empty() {
        track.tags.set_single("ALBUM", release.title.trim());
    }
    if !release.date.trim().is_empty() {
        track.tags.set_single("DATE", release.date.trim());
    }
    if !release.label.trim().is_empty() {
        track.tags.set_single("PUBLISHER", release.label.trim());
    }
    if let Some(mb_trk) = release.tracks.get(track_idx) {
        if !mb_trk.title.trim().is_empty() {
            track.tags.set_single("TITLE", mb_trk.title.trim());
        }
        if !mb_trk.number.trim().is_empty() {
            track.tags.set_single("TRACKNUMBER", mb_trk.number.trim());
        }
        track
            .tags
            .set_single("DISCNUMBER", mb_trk.disc.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_musicbrainz_search_and_detail_payloads() {
        let search_json = r#"{
            "releases": [
                {
                    "id": "rel-123",
                    "title": "Music Has the Right to Children",
                    "date": "1998-04-20",
                    "country": "GB",
                    "track-count": 18,
                    "artist-credit": [{"name": "Boards of Canada", "joinphrase": ""}],
                    "label-info": [{"label": {"name": "Warp Records"}}]
                }
            ]
        }"#;
        let candidates = parse_mb_search_json(search_json).expect("search json");
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].mbid, "rel-123");
        assert_eq!(candidates[0].artist, "Boards of Canada");
        assert_eq!(candidates[0].label, "Warp Records");
        assert_eq!(candidates[0].track_count, 18);

        let detail_json = r#"{
            "id": "rel-123",
            "title": "Music Has the Right to Children",
            "date": "1998-04-20",
            "country": "GB",
            "artist-credit": [{"name": "Boards of Canada", "joinphrase": ""}],
            "media": [
                {
                    "position": 1,
                    "tracks": [
                        {"number": "1", "title": "Wildlife Analysis", "length": 75000},
                        {"number": "2", "title": "An Eagle in Your Mind", "length": 385000}
                    ]
                }
            ]
        }"#;
        let detail = parse_mb_release_detail_json(detail_json).expect("detail json");
        assert_eq!(detail.tracks.len(), 2);
        assert_eq!(detail.tracks[1].title, "An Eagle in Your Mind");
        assert_eq!(detail.tracks[1].disc, 1);

        let mut tags = rb_core::TagMap::new();
        tags.set_single("ARTIST", "Old");
        tags.set_single("ALBUM", "OldAlb");
        let mut trk = rb_core::Track {
            id: rb_core::TrackId(10),
            path: std::path::PathBuf::from("/music/10.flac"),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 100,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: rb_core::AudioProperties::default(),
            replay_gain: rb_core::ReplayGainInfo::default(),
            tags,
            rating: None,
            play_count: 0,
            in_library: true,
        };
        apply_release_to_track(&mut trk, &detail, 1);
        assert_eq!(trk.tags.get_first("ARTIST"), Some("Boards of Canada"));
        assert_eq!(trk.tags.get_first("ALBUM ARTIST"), Some("Boards of Canada"));
        assert_eq!(trk.tags.get_first("ALBUM"), Some("Music Has the Right to Children"));
        assert_eq!(trk.tags.get_first("DATE"), Some("1998-04-20"));
        assert_eq!(trk.tags.get_first("TITLE"), Some("An Eagle in Your Mind"));
        assert_eq!(trk.tags.get_first("TRACKNUMBER"), Some("2"));
        assert_eq!(trk.tags.get_first("DISCNUMBER"), Some("1"));
    }
}

