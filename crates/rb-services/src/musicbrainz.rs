use crate::http::{ApiRateLimiter, build_http_agent, url_encode_component};
use serde::Deserialize;
use std::time::Duration;

pub const MB_USER_AGENT: &str = "Kassette/0.1.0 ( https://github.com/stargate91/kassette )";
const MB_MIN_REQUEST_INTERVAL: Duration = Duration::from_millis(1100);
const MB_MAX_ATTEMPTS: usize = 3;

static MB_RATE_LIMITER: ApiRateLimiter = ApiRateLimiter::new(MB_MIN_REQUEST_INTERVAL);

fn is_retryable_status(status: u16) -> bool {
    matches!(status, 429 | 500 | 502 | 503 | 504)
}

fn retry_backoff_duration(attempt: usize) -> Duration {
    Duration::from_millis(1200 * (1u64 << attempt.min(3)))
}

fn format_mb_error(err_prefix: &str, err: &ureq::Error) -> String {
    match err {
        ureq::Error::StatusCode(503) => format!(
            "{err_prefix}: http status: 503 (MusicBrainz rate-limiting or temporarily busy; please wait a moment and try again)"
        ),
        ureq::Error::StatusCode(429) => format!(
            "{err_prefix}: http status: 429 (MusicBrainz rate limit exceeded; please wait a moment and try again)"
        ),
        _ => format!("{err_prefix}: {err}"),
    }
}

pub fn fetch_mb_json(agent: &ureq::Agent, url: &str, err_prefix: &str) -> Result<String, String> {
    for attempt in 0..MB_MAX_ATTEMPTS {
        MB_RATE_LIMITER.wait();
        match agent.get(url).call() {
            Ok(mut resp) => {
                return resp
                    .body_mut()
                    .read_to_string()
                    .map_err(|e| format!("Failed reading MusicBrainz response: {e}"));
            }
            Err(ureq::Error::StatusCode(code))
                if is_retryable_status(code) && attempt + 1 < MB_MAX_ATTEMPTS =>
            {
                let delay = retry_backoff_duration(attempt);
                tracing::warn!(
                    "MusicBrainz returned HTTP {code} (attempt {}/{MB_MAX_ATTEMPTS}); retrying in {}ms",
                    attempt + 1,
                    delay.as_millis()
                );
                std::thread::sleep(delay);
            }
            Err(err @ (ureq::Error::Timeout(_) | ureq::Error::ConnectionFailed))
                if attempt + 1 < MB_MAX_ATTEMPTS =>
            {
                let delay = retry_backoff_duration(attempt);
                tracing::warn!(
                    "MusicBrainz transient transport error ({err}) on attempt {}/{MB_MAX_ATTEMPTS}; retrying in {}ms",
                    attempt + 1,
                    delay.as_millis()
                );
                std::thread::sleep(delay);
            }
            Err(err) => return Err(format_mb_error(err_prefix, &err)),
        }
    }
    Err(format!("{err_prefix}: exhausted retries"))
}

#[derive(Debug, Clone)]
pub struct MbTrackInfo {
    pub number: String,
    pub disc: u32,
    pub title: String,
    pub length_ms: Option<u64>,
    pub recording_mbid: Option<String>,
    pub isrc: Option<String>,
    pub artist_mbids: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct MbReleaseCandidate {
    pub mbid: String,
    pub title: String,
    pub artist: String,
    pub artist_mbids: Vec<String>,
    pub date: String,
    pub country: String,
    pub label: String,
    pub track_count: usize,
    pub tracks: Vec<MbTrackInfo>,
}

#[derive(Deserialize)]
struct MbArtistRef {
    #[serde(default)]
    id: String,
}

#[derive(Deserialize)]
struct MbArtistCredit {
    #[serde(default)]
    name: String,
    #[serde(default)]
    joinphrase: String,
    artist: Option<MbArtistRef>,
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
struct MbRecordingRaw {
    #[serde(default)]
    id: String,
    #[serde(default)]
    isrcs: Vec<String>,
    #[serde(rename = "artist-credit", default)]
    artist_credit: Vec<MbArtistCredit>,
}

#[derive(Deserialize)]
struct MbTrackRaw {
    #[serde(default)]
    number: String,
    #[serde(default)]
    title: String,
    length: Option<u64>,
    recording: Option<MbRecordingRaw>,
    #[serde(rename = "artist-credit", default)]
    artist_credit: Vec<MbArtistCredit>,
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

fn collect_artist_mbids(credits: &[MbArtistCredit]) -> Vec<String> {
    let mut out = Vec::new();
    for c in credits {
        if let Some(id) = c
            .artist
            .as_ref()
            .map(|a| a.id.trim())
            .filter(|s| !s.is_empty())
            && !out.iter().any(|existing| existing == id)
        {
            out.push(id.to_string());
        }
    }
    out
}

fn convert_release_raw(r: MbReleaseRaw) -> MbReleaseCandidate {
    let artist = format_artist_credit(&r.artist_credit);
    let release_artist_mbids = collect_artist_mbids(&r.artist_credit);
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
            let rec_mbid = t
                .recording
                .as_ref()
                .map(|rec| rec.id.trim().to_string())
                .filter(|s| !s.is_empty());
            let isrc = t.recording.as_ref().and_then(|rec| {
                rec.isrcs
                    .iter()
                    .map(|s| s.trim())
                    .find(|s| !s.is_empty())
                    .map(str::to_string)
            });
            let mut trk_artist_mbids = collect_artist_mbids(&t.artist_credit);
            if trk_artist_mbids.is_empty()
                && let Some(rec) = t.recording.as_ref()
            {
                trk_artist_mbids = collect_artist_mbids(&rec.artist_credit);
            }
            tracks.push(MbTrackInfo {
                number: t.number,
                disc,
                title: t.title,
                length_ms: t.length,
                recording_mbid: rec_mbid,
                isrc,
                artist_mbids: trk_artist_mbids,
            });
        }
    }
    let track_count = r.track_count.max(media_sum).max(tracks.len());
    MbReleaseCandidate {
        mbid: r.id,
        title: r.title,
        artist,
        artist_mbids: release_artist_mbids,
        date: r.date,
        country: r.country,
        label,
        track_count,
        tracks,
    }
}

pub fn parse_mb_search_json(raw: &str) -> Result<Vec<MbReleaseCandidate>, String> {
    let resp: MbSearchResponse =
        serde_json::from_str(raw).map_err(|e| format!("Invalid MusicBrainz search JSON: {e}"))?;
    Ok(resp
        .releases
        .into_iter()
        .filter(|r| !r.id.is_empty() && !r.title.is_empty())
        .map(convert_release_raw)
        .collect())
}

pub fn parse_mb_release_detail_json(raw: &str) -> Result<MbReleaseCandidate, String> {
    let r: MbReleaseRaw =
        serde_json::from_str(raw).map_err(|e| format!("Invalid MusicBrainz release JSON: {e}"))?;
    if r.id.is_empty() {
        return Err("MusicBrainz release payload missing ID".into());
    }
    Ok(convert_release_raw(r))
}

pub fn search_releases(artist: &str, album: &str) -> Result<Vec<MbReleaseCandidate>, String> {
    let a = artist.trim();
    let alb = album.trim();
    let query = match (a.is_empty(), alb.is_empty()) {
        (false, false) => format!("artist:\"{a}\" AND release:\"{alb}\""),
        (true, false) => format!("release:\"{alb}\""),
        (false, true) => format!("artist:\"{a}\""),
        (true, true) => return Err("Enter an artist or album name to search MusicBrainz.".into()),
    };

    let agent = build_http_agent(Duration::from_secs(10), MB_USER_AGENT);

    let url = format!(
        "https://musicbrainz.org/ws/2/release/?query={}&fmt=json&limit=12",
        url_encode_component(&query)
    );
    let body = fetch_mb_json(&agent, &url, "MusicBrainz request failed")?;
    parse_mb_search_json(&body)
}

pub fn fetch_release_details_and_cover(
    mbid: &str,
    fetch_cover: bool,
) -> Result<(MbReleaseCandidate, Option<Vec<u8>>), String> {
    let agent = build_http_agent(Duration::from_secs(12), MB_USER_AGENT);

    let url = format!(
        "https://musicbrainz.org/ws/2/release/{}?inc=recordings+artists+labels+isrcs&fmt=json",
        url_encode_component(mbid.trim())
    );
    let body = fetch_mb_json(&agent, &url, "MusicBrainz release lookup failed")?;
    let release = parse_mb_release_detail_json(&body)?;

    let cover_bytes = if fetch_cover {
        let cover_url = format!(
            "https://coverartarchive.org/release/{}/front-500",
            url_encode_component(mbid.trim())
        );
        fetch_cover_art(&agent, &cover_url, mbid)
    } else {
        None
    };

    Ok((release, cover_bytes))
}

fn fetch_cover_art(agent: &ureq::Agent, cover_url: &str, mbid: &str) -> Option<Vec<u8>> {
    for attempt in 0..2 {
        match agent.get(cover_url).call() {
            Ok(mut r) => match r.body_mut().read_to_vec() {
                Ok(bytes) if rb_library::cover_art::detect_image_mime(&bytes).is_some() => {
                    return Some(bytes);
                }
                Ok(_) => {
                    tracing::warn!("Cover Art Archive returned unrecognized image bytes for {mbid}");
                    return None;
                }
                Err(e) => {
                    tracing::warn!("Failed reading Cover Art Archive body for {mbid}: {e}");
                    return None;
                }
            },
            Err(ureq::Error::StatusCode(404)) => return None,
            Err(ureq::Error::StatusCode(code)) if is_retryable_status(code) && attempt == 0 => {
                let delay = retry_backoff_duration(attempt);
                tracing::warn!(
                    "Cover Art Archive returned HTTP {code} for {mbid}; retrying in {}ms",
                    delay.as_millis()
                );
                std::thread::sleep(delay);
            }
            Err(e) => {
                tracing::warn!("Cover Art Archive lookup failed for {mbid}: {e}");
                return None;
            }
        }
    }
    None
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
            "artist-credit": [{"name": "Boards of Canada", "joinphrase": "", "artist": {"id": "art-boc"}}],
            "media": [
                {
                    "position": 1,
                    "tracks": [
                        {"number": "1", "title": "Wildlife Analysis", "length": 75000},
                        {
                            "number": "2",
                            "title": "An Eagle in Your Mind",
                            "length": 385000,
                            "recording": {
                                "id": "rec-eagle",
                                "isrcs": ["GBBPW9800002"]
                            }
                        }
                    ]
                }
            ]
        }"#;
        let detail = parse_mb_release_detail_json(detail_json).expect("detail json");
        assert_eq!(detail.tracks.len(), 2);
        assert_eq!(detail.tracks[1].title, "An Eagle in Your Mind");
        assert_eq!(detail.tracks[1].disc, 1);
    }

    #[test]
    fn retry_helpers_classify_transient_statuses_and_format_503() {
        assert!(is_retryable_status(503));
        assert!(is_retryable_status(429));
        assert!(is_retryable_status(502));
        assert!(!is_retryable_status(404));
        assert!(!is_retryable_status(400));

        assert_eq!(retry_backoff_duration(0), Duration::from_millis(1200));
        assert_eq!(retry_backoff_duration(1), Duration::from_millis(2400));

        let msg = format_mb_error("MusicBrainz request failed", &ureq::Error::StatusCode(503));
        assert!(msg.contains("503"));
        assert!(msg.contains("rate-limiting"));
    }
}

