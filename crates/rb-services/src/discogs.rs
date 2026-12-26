use crate::http::{build_http_agent, url_encode_component};
use rb_core::Track;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const DISCOGS_USER_AGENT: &str = "Kassette/0.1.0 +https://github.com/stargate91/kassette";
const DISCOGS_MIN_INTERVAL: Duration = Duration::from_millis(1050);

static DISCOGS_NEXT_ALLOWED_AT: Mutex<Option<Instant>> = Mutex::new(None);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DiscogsConfig {
    pub token: String,
}

impl DiscogsConfig {
    pub fn has_token(&self) -> bool {
        !self.token.trim().is_empty()
    }
}

#[derive(Debug, Clone)]
pub struct DiscogsTrackInfo {
    pub position: String,
    pub title: String,
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct DiscogsReleaseSummary {
    pub id: u64,
    pub title: String,
    pub artist: String,
    pub year: String,
    pub country: String,
    pub label: String,
    pub catno: String,
    pub format: String,
}

#[derive(Debug, Clone)]
pub struct DiscogsReleaseDetail {
    pub id: u64,
    pub title: String,
    pub artist: String,
    pub year: String,
    pub country: String,
    pub label: String,
    pub catno: String,
    pub format: String,
    pub genres: Vec<String>,
    pub styles: Vec<String>,
    pub tracks: Vec<DiscogsTrackInfo>,
    pub cover_url: Option<String>,
}

fn wait_for_rate_limit() {
    let sleep_for = {
        let mut guard = DISCOGS_NEXT_ALLOWED_AT
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let now = Instant::now();
        let allowed = guard.map_or(now, |next| next.max(now));
        *guard = Some(allowed + DISCOGS_MIN_INTERVAL);
        allowed.saturating_duration_since(now)
    };
    if !sleep_for.is_zero() {
        std::thread::sleep(sleep_for);
    }
}

fn fetch_discogs_json(
    agent: &ureq::Agent,
    url: &str,
    token: &str,
    err_prefix: &str,
) -> Result<String, String> {
    wait_for_rate_limit();
    let req = agent
        .get(url)
        .header("Authorization", &format!("Discogs token={}", token.trim()));
    match req.call() {
        Ok(mut resp) => resp
            .body_mut()
            .read_to_string()
            .map_err(|e| format!("Failed reading Discogs response: {e}")),
        Err(ureq::Error::StatusCode(401)) => Err(
            "Discogs HTTP 401 Unauthorized: check your Personal Access Token in Preferences -> Tools -> Discogs."
                .to_string(),
        ),
        Err(ureq::Error::StatusCode(429)) => {
            Err("Discogs HTTP 429 rate limit exceeded; please wait a moment and try again.".into())
        }
        Err(e) => Err(format!("{err_prefix}: {e}")),
    }
}

fn parse_discogs_duration_ms(raw: &str) -> Option<u64> {
    let mut parts = raw.trim().split(':');
    let a = parts.next()?.parse::<u64>().ok()?;
    let b = parts.next()?.parse::<u64>().ok()?;
    if let Some(c) = parts.next() {
        let sec = c.parse::<u64>().ok()?;
        Some((a * 3600 + b * 60 + sec) * 1000)
    } else {
        Some((a * 60 + b) * 1000)
    }
}

/// Strips Discogs disambiguation suffixes such as `"Noisia (2)" -> "Noisia"`.
pub fn clean_discogs_artist(name: &str) -> String {
    let trimmed = name.trim();
    if let Some(idx) = trimmed.rfind(" (")
        && trimmed.ends_with(')')
    {
        let inside = &trimmed[idx + 2..trimmed.len() - 1];
        if !inside.is_empty() && inside.chars().all(|c| c.is_ascii_digit()) {
            return trimmed[..idx].trim_end().to_string();
        }
    }
    trimmed.to_string()
}

pub fn search_releases(
    cfg: &DiscogsConfig,
    artist: &str,
    query: &str,
) -> Result<Vec<DiscogsReleaseSummary>, String> {
    if !cfg.has_token() {
        return Err(
            "Discogs Personal Access Token missing. Configure it in Preferences -> Tools -> Discogs."
                .to_string(),
        );
    }
    let a = artist.trim();
    let q = query.trim();
    if a.is_empty() && q.is_empty() {
        return Ok(Vec::new());
    }

    let mut params = vec!["type=release".to_string(), "per_page=20".to_string()];
    if !a.is_empty() {
        params.push(format!("artist={}", url_encode_component(a)));
    }
    if !q.is_empty() {
        params.push(format!("release_title={}", url_encode_component(q)));
    }
    let url = format!("https://api.discogs.com/database/search?{}", params.join("&"));
    let agent = build_http_agent(std::time::Duration::from_secs(12), DISCOGS_USER_AGENT);
    let body = fetch_discogs_json(&agent, &url, &cfg.token, "Discogs search failed")?;
    parse_search_response(&body)
}

pub fn parse_search_response(json_text: &str) -> Result<Vec<DiscogsReleaseSummary>, String> {
    #[derive(Deserialize)]
    struct SearchPayload {
        #[serde(default)]
        results: Vec<SearchItem>,
    }
    #[derive(Deserialize)]
    struct SearchItem {
        id: u64,
        #[serde(default)]
        title: String,
        #[serde(default)]
        year: Option<String>,
        #[serde(default)]
        country: Option<String>,
        #[serde(default)]
        label: Vec<String>,
        #[serde(default)]
        catno: Option<String>,
        #[serde(default)]
        format: Vec<String>,
    }

    let parsed: SearchPayload =
        serde_json::from_str(json_text).map_err(|e| format!("Discogs search parse error: {e}"))?;
    let mut out = Vec::with_capacity(parsed.results.len());
    for item in parsed.results {
        let (artist, title) = match item.title.split_once(" - ") {
            Some((art, rel)) => (clean_discogs_artist(art), rel.trim().to_string()),
            None => (String::new(), item.title.trim().to_string()),
        };
        out.push(DiscogsReleaseSummary {
            id: item.id,
            title,
            artist,
            year: item.year.unwrap_or_default(),
            country: item.country.unwrap_or_default(),
            label: item.label.into_iter().next().unwrap_or_default(),
            catno: item.catno.unwrap_or_default(),
            format: item.format.join(", "),
        });
    }
    Ok(out)
}

pub fn fetch_release_details_and_cover(
    cfg: &DiscogsConfig,
    release_id: u64,
    fetch_cover: bool,
) -> Result<(DiscogsReleaseDetail, Option<Vec<u8>>), String> {
    if !cfg.has_token() {
        return Err(
            "Discogs Personal Access Token missing. Configure it in Preferences -> Tools -> Discogs."
                .to_string(),
        );
    }
    let agent = build_http_agent(std::time::Duration::from_secs(14), DISCOGS_USER_AGENT);
    let url = format!("https://api.discogs.com/releases/{release_id}");
    let body = fetch_discogs_json(&agent, &url, &cfg.token, "Discogs release lookup failed")?;
    let detail = parse_release_detail(&body)?;

    let cover_bytes = if fetch_cover && let Some(ref cov_url) = detail.cover_url {
        wait_for_rate_limit();
        match agent
            .get(cov_url)
            .header("Authorization", &format!("Discogs token={}", cfg.token.trim()))
            .call()
        {
            Ok(resp) => match resp.into_body().with_config().limit(15 * 1024 * 1024).read_to_vec() {
                Ok(bytes) if !bytes.is_empty() => Some(bytes),
                Ok(_) => None,
                Err(e) => {
                    tracing::warn!("Discogs cover download read error for #{release_id}: {e}");
                    None
                }
            },
            Err(e) => {
                tracing::warn!("Discogs cover download failed for #{release_id}: {e}");
                None
            }
        }
    } else {
        None
    };

    Ok((detail, cover_bytes))
}

pub fn parse_release_detail(json_text: &str) -> Result<DiscogsReleaseDetail, String> {
    #[derive(Deserialize)]
    struct ReleasePayload {
        id: u64,
        #[serde(default)]
        title: String,
        #[serde(default)]
        year: Option<u32>,
        #[serde(default)]
        released: Option<String>,
        #[serde(default)]
        country: Option<String>,
        #[serde(default)]
        artists: Vec<ArtistEntry>,
        #[serde(default)]
        labels: Vec<LabelEntry>,
        #[serde(default)]
        formats: Vec<FormatEntry>,
        #[serde(default)]
        genres: Vec<String>,
        #[serde(default)]
        styles: Vec<String>,
        #[serde(default)]
        tracklist: Vec<TrackEntry>,
        #[serde(default)]
        images: Vec<ImageEntry>,
    }
    #[derive(Deserialize)]
    struct ArtistEntry {
        name: String,
        #[serde(default)]
        join: Option<String>,
    }
    #[derive(Deserialize)]
    struct LabelEntry {
        name: String,
        #[serde(default)]
        catno: Option<String>,
    }
    #[derive(Deserialize)]
    struct FormatEntry {
        name: String,
        #[serde(default)]
        qty: Option<String>,
        #[serde(default)]
        descriptions: Vec<String>,
    }
    #[derive(Deserialize)]
    struct TrackEntry {
        #[serde(default)]
        position: String,
        #[serde(default)]
        title: String,
        #[serde(default)]
        duration: Option<String>,
        #[serde(default, rename = "type_")]
        kind: Option<String>,
    }
    #[derive(Deserialize)]
    struct ImageEntry {
        #[serde(default)]
        uri: String,
        #[serde(default, rename = "type")]
        kind: Option<String>,
    }

    let raw: ReleasePayload =
        serde_json::from_str(json_text).map_err(|e| format!("Discogs release parse error: {e}"))?;

    let mut artist = String::new();
    for (idx, a) in raw.artists.iter().enumerate() {
        if idx > 0 {
            let joiner = a.join.as_deref().unwrap_or(", ").trim();
            if joiner.is_empty() {
                artist.push_str(", ");
            } else {
                artist.push(' ');
                artist.push_str(joiner);
                artist.push(' ');
            }
        }
        artist.push_str(&clean_discogs_artist(&a.name));
    }

    let year = raw
        .released
        .filter(|s| !s.trim().is_empty())
        .or_else(|| raw.year.filter(|&y| y > 0).map(|y| y.to_string()))
        .unwrap_or_default();

    let (label, catno) = raw
        .labels
        .into_iter()
        .next()
        .map(|l| (clean_discogs_artist(&l.name), l.catno.unwrap_or_default()))
        .unwrap_or_default();

    let format = raw
        .formats
        .into_iter()
        .map(|f| {
            let mut parts = Vec::new();
            if let Some(q) = f.qty.filter(|q| q != "1" && !q.is_empty()) {
                parts.push(format!("{q}x{}", f.name));
            } else {
                parts.push(f.name);
            }
            for d in f.descriptions {
                parts.push(d);
            }
            parts.join(", ")
        })
        .collect::<Vec<_>>()
        .join(" + ");

    let tracks = raw
        .tracklist
        .into_iter()
        .filter(|t| t.kind.as_deref() != Some("heading"))
        .map(|t| DiscogsTrackInfo {
            position: t.position.trim().to_string(),
            title: t.title.trim().to_string(),
            duration_ms: t.duration.as_deref().and_then(parse_discogs_duration_ms),
        })
        .collect();

    let cover_url = raw
        .images
        .iter()
        .find(|img| img.kind.as_deref() == Some("primary") && !img.uri.is_empty())
        .or_else(|| raw.images.iter().find(|img| !img.uri.is_empty()))
        .map(|img| img.uri.clone());

    Ok(DiscogsReleaseDetail {
        id: raw.id,
        title: raw.title,
        artist,
        year,
        country: raw.country.unwrap_or_default(),
        label,
        catno,
        format,
        genres: raw.genres,
        styles: raw.styles,
        tracks,
        cover_url,
    })
}

/// Applies Discogs metadata fields onto a local track matched at `track_idx`.
pub fn apply_discogs_release_to_track(
    track: &mut Track,
    release: &DiscogsReleaseDetail,
    track_idx: usize,
    normalize_vinyl_pos: bool,
) {
    if !release.artist.is_empty() {
        track.tags.set_single("ALBUM ARTIST", release.artist.clone());
        if track.tags.get_first("ARTIST").is_none() {
            track.tags.set_single("ARTIST", release.artist.clone());
        }
    }
    if !release.title.is_empty() {
        track.tags.set_single("ALBUM", release.title.clone());
    }
    if !release.year.is_empty() {
        track.tags.set_single("DATE", release.year.clone());
    }
    if !release.label.is_empty() {
        track.tags.set_single("PUBLISHER", release.label.clone());
    }
    if !release.catno.is_empty() {
        track.tags.set_single("CATALOGNUMBER", release.catno.clone());
    }
    if !release.format.is_empty() {
        track.tags.set_single("MEDIATYPE", release.format.clone());
    }

    let mut genre_list = release.genres.clone();
    for s in &release.styles {
        if !genre_list.iter().any(|g| g.eq_ignore_ascii_case(s)) {
            genre_list.push(s.clone());
        }
    }
    if !genre_list.is_empty() {
        track.tags.set_single("GENRE", "");
        for g in &genre_list {
            track.tags.add("GENRE", g.clone());
        }
    }
    if !release.styles.is_empty() {
        track.tags.set_single("STYLE", "");
        for s in &release.styles {
            track.tags.add("STYLE", s.clone());
        }
    }
    track
        .tags
        .set_single("DISCOGS_RELEASE_ID", release.id.to_string());

    if let Some(dtrack) = release.tracks.get(track_idx) {
        if !dtrack.title.is_empty() {
            track.tags.set_single("TITLE", dtrack.title.clone());
        }
        let num_val = if normalize_vinyl_pos || dtrack.position.is_empty() {
            (track_idx + 1).to_string()
        } else {
            dtrack.position.clone()
        };
        track.tags.set_single("TRACKNUMBER", num_val);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap, TrackId};
    use std::path::PathBuf;

    #[test]
    fn parses_discogs_search_and_vinyl_release_detail() {
        let search_json = r#"{
            "results": [
                {
                    "id": 987654,
                    "title": "Noisia (2) - Shellshock EP",
                    "year": "2010",
                    "country": "UK",
                    "label": ["Vision Recordings"],
                    "catno": "VSN009",
                    "format": ["Vinyl", "12\"", "45 RPM"]
                }
            ]
        }"#;
        let items = parse_search_response(search_json).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].artist, "Noisia");
        assert_eq!(items[0].title, "Shellshock EP");
        assert_eq!(items[0].catno, "VSN009");

        let detail_json = r#"{
            "id": 987654,
            "title": "Shellshock EP",
            "released": "2010-03-15",
            "country": "UK",
            "artists": [{ "name": "Noisia (2)" }],
            "labels": [{ "name": "Vision Recordings", "catno": "VSN009" }],
            "formats": [{ "name": "Vinyl", "qty": "1", "descriptions": ["12\"", "45 RPM"] }],
            "genres": ["Electronic"],
            "styles": ["Drum n Bass", "Neurofunk"],
            "tracklist": [
                { "position": "A", "title": "Shellshock", "duration": "3:52" },
                { "position": "B", "title": "Block Control VIP", "duration": "4:40" }
            ],
            "images": [
                { "type": "primary", "uri": "https://img.discogs.com/shellshock.jpg" }
            ]
        }"#;
        let detail = parse_release_detail(detail_json).unwrap();
        assert_eq!(detail.artist, "Noisia");
        assert_eq!(detail.label, "Vision Recordings");
        assert_eq!(detail.catno, "VSN009");
        assert_eq!(detail.tracks.len(), 2);
        assert_eq!(detail.tracks[0].position, "A");
        assert_eq!(detail.tracks[0].duration_ms, Some(232_000));

        let mut track = Track {
            id: TrackId(1),
            path: PathBuf::from("/music/01.flac"),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 0,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties::default(),
            replay_gain: ReplayGainInfo::default(),
            tags: TagMap::new(),
            rating: None,
            play_count: 0,
            in_library: true,
        };
        apply_discogs_release_to_track(&mut track, &detail, 1, true);
        assert_eq!(track.tags.get_first("TITLE"), Some("Block Control VIP"));
        assert_eq!(track.tags.get_first("TRACKNUMBER"), Some("2"));
        assert_eq!(track.tags.get_first("CATALOGNUMBER"), Some("VSN009"));
        assert_eq!(track.tags.get_first("PUBLISHER"), Some("Vision Recordings"));
        assert_eq!(track.tags.get_first("DISCOGS_RELEASE_ID"), Some("987654"));
    }
}
