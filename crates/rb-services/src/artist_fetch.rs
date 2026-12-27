use crate::http::{ApiRateLimiter, build_http_agent, url_encode_component};
use rb_library::artist_art::normalize_artist_key;
use rb_library::cover_art::detect_image_mime;
use serde::Deserialize;
use std::io::Read;
use std::time::Duration;

const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;
const MB_USER_AGENT: &str = "Kassette/0.1.0 ( https://github.com/stargate91/kassette )";
const MB_MIN_REQUEST_INTERVAL: Duration = Duration::from_millis(1100);
const MB_MAX_ATTEMPTS: usize = 3;

static MB_RATE_LIMITER: ApiRateLimiter = ApiRateLimiter::new(MB_MIN_REQUEST_INTERVAL);

fn fetch_mb_json(agent: &ureq::Agent, url: &str, err_prefix: &str) -> Result<String, String> {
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
                if matches!(code, 429 | 500 | 502 | 503 | 504)
                    && attempt + 1 < MB_MAX_ATTEMPTS =>
            {
                let delay = Duration::from_millis(1200 * (1u64 << attempt.min(3)));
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
                let delay = Duration::from_millis(1200 * (1u64 << attempt.min(3)));
                tracing::warn!(
                    "MusicBrainz transient transport error ({err}) on attempt {}/{MB_MAX_ATTEMPTS}; retrying in {}ms",
                    attempt + 1,
                    delay.as_millis()
                );
                std::thread::sleep(delay);
            }
            Err(err) => return Err(format!("{err_prefix}: {err}")),
        }
    }
    Err(format!("{err_prefix}: exhausted retries"))
}

#[derive(Deserialize)]
struct DeezerSearchResp {
    #[serde(default)]
    data: Vec<DeezerArtist>,
}

#[derive(Deserialize)]
struct DeezerArtist {
    #[serde(default)]
    name: String,
    #[serde(default)]
    picture_xl: String,
    #[serde(default)]
    picture_big: String,
    #[serde(default)]
    picture_medium: String,
}

#[derive(Deserialize)]
struct MbArtistSearchResp {
    #[serde(default)]
    artists: Vec<MbArtistHit>,
}

#[derive(Deserialize)]
struct MbArtistHit {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct MbArtistDetailResp {
    #[serde(default)]
    relations: Vec<MbRelation>,
}

#[derive(Deserialize)]
struct MbRelation {
    #[serde(rename = "type", default)]
    rel_type: String,
    url: Option<MbRelationUrl>,
}

#[derive(Deserialize)]
struct MbRelationUrl {
    #[serde(default)]
    resource: String,
}

fn valid_deezer_pic_url(url: &str) -> bool {
    let trimmed = url.trim();
    !trimmed.is_empty()
        && (trimmed.starts_with("https://") || trimmed.starts_with("http://"))
        && !trimmed.contains("/artist//")
        && !trimmed.ends_with("/artist/d41d8cd98f00b204e9800998ecf8427e-1000x1000-000000-80-0-0.jpg")
}

pub fn extract_deezer_artist_image_url(json_body: &str, target_artist: &str) -> Option<String> {
    let resp: DeezerSearchResp = match serde_json::from_str(json_body) {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!("Failed parsing Deezer artist search JSON for '{target_artist}': {e}");
            return None;
        }
    };
    let target_key = normalize_artist_key(target_artist);
    if target_key.is_empty() {
        return None;
    }
    let matched = resp
        .data
        .iter()
        .find(|a| normalize_artist_key(&a.name) == target_key)?;

    [&matched.picture_xl, &matched.picture_big, &matched.picture_medium]
        .into_iter()
        .find(|u| valid_deezer_pic_url(u))
        .cloned()
}

pub fn extract_mb_artist_id(json_body: &str, target_artist: &str) -> Option<String> {
    let resp: MbArtistSearchResp = match serde_json::from_str(json_body) {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!("Failed parsing MusicBrainz artist search JSON for '{target_artist}': {e}");
            return None;
        }
    };
    let target_key = normalize_artist_key(target_artist);
    if target_key.is_empty() {
        return None;
    }
    resp.artists
        .into_iter()
        .find(|a| !a.id.trim().is_empty() && normalize_artist_key(&a.name) == target_key)
        .map(|a| a.id)
}

pub fn extract_wikidata_qid_from_mb(json_body: &str) -> Option<String> {
    let resp: MbArtistDetailResp = match serde_json::from_str(json_body) {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!("Failed parsing MusicBrainz artist relations JSON: {e}");
            return None;
        }
    };
    for rel in resp.relations {
        if rel.rel_type.eq_ignore_ascii_case("wikidata")
            && let Some(url) = rel.url
            && let Some(qid) = url.resource.trim().rsplit('/').next()
            && qid.starts_with('Q')
            && qid[1..].chars().all(|c| c.is_ascii_digit())
        {
            return Some(qid.to_string());
        }
    }
    None
}

pub fn extract_p18_filename_from_wikidata(json_body: &str, qid: &str) -> Option<String> {
    let root: serde_json::Value = match serde_json::from_str(json_body) {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!("Failed parsing Wikidata entity JSON for {qid}: {e}");
            return None;
        }
    };
    let claims = root.get("entities")?.get(qid)?.get("claims")?.get("P18")?.as_array()?;
    let filename = claims
        .first()?
        .get("mainsnak")?
        .get("datavalue")?
        .get("value")?
        .as_str()?
        .trim();
    if filename.is_empty() {
        None
    } else {
        Some(filename.to_string())
    }
}

fn download_image_bytes(agent: &ureq::Agent, url: &str) -> Result<Vec<u8>, String> {
    let mut resp = agent
        .get(url)
        .call()
        .map_err(|e| format!("Failed downloading artist image: {e}"))?;
    let mut bytes = Vec::with_capacity(64 * 1024);
    resp.body_mut()
        .as_reader()
        .take((MAX_IMAGE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Failed reading artist image body: {e}"))?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err("Artist image exceeds 8 MB limit".to_string());
    }
    if detect_image_mime(&bytes).is_none() {
        return Err("Downloaded artist image has unsupported format".to_string());
    }
    Ok(bytes)
}

fn try_deezer_artist_photo(agent: &ureq::Agent, artist: &str) -> Option<Vec<u8>> {
    let url = format!(
        "https://api.deezer.com/search/artist?q={}&limit=6",
        url_encode_component(artist)
    );
    let mut resp = match agent.get(&url).call() {
        Ok(r) => r,
        Err(e) => {
            tracing::debug!("Deezer artist search request failed for '{artist}': {e}");
            return None;
        }
    };
    let body = match resp.body_mut().read_to_string() {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!("Failed reading Deezer response body for '{artist}': {e}");
            return None;
        }
    };
    let pic_url = extract_deezer_artist_image_url(&body, artist)?;
    match download_image_bytes(agent, &pic_url) {
        Ok(bytes) => Some(bytes),
        Err(e) => {
            tracing::warn!("Deezer portrait download failed for '{artist}' ({pic_url}): {e}");
            None
        }
    }
}

fn try_mb_wikidata_artist_photo(artist: &str) -> Result<Option<Vec<u8>>, String> {
    let agent = build_http_agent(Duration::from_secs(10), MB_USER_AGENT);
    let search_url = format!(
        "https://musicbrainz.org/ws/2/artist/?query=artist:{}&fmt=json&limit=5",
        url_encode_component(&format!("\"{artist}\""))
    );
    let search_body = fetch_mb_json(&agent, &search_url, "MusicBrainz artist search failed")?;
    let Some(mbid) = extract_mb_artist_id(&search_body, artist) else {
        return Ok(None);
    };
    let rels_url = format!(
        "https://musicbrainz.org/ws/2/artist/{}?inc=url-rels&fmt=json",
        url_encode_component(&mbid)
    );
    let rels_body = fetch_mb_json(&agent, &rels_url, "MusicBrainz artist lookup failed")?;
    let Some(qid) = extract_wikidata_qid_from_mb(&rels_body) else {
        return Ok(None);
    };

    let wd_url = format!(
        "https://www.wikidata.org/wiki/Special:EntityData/{}.json",
        url_encode_component(&qid)
    );
    let mut wd_resp = agent
        .get(&wd_url)
        .call()
        .map_err(|e| format!("Wikidata lookup failed: {e}"))?;
    let wd_body = wd_resp
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("Failed reading Wikidata response: {e}"))?;
    let Some(filename) = extract_p18_filename_from_wikidata(&wd_body, &qid) else {
        return Ok(None);
    };

    let commons_url = format!(
        "https://commons.wikimedia.org/wiki/Special:FilePath/{}?width=1000",
        url_encode_component(&filename.replace(' ', "_"))
    );
    let bytes = download_image_bytes(&agent, &commons_url)?;
    Ok(Some(bytes))
}

/// Fetches an artist portrait from public APIs (Deezer primary, MusicBrainz+Wikidata fallback).
pub fn fetch_artist_image(artist: &str) -> Result<Option<Vec<u8>>, String> {
    let trimmed = artist.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let deezer_agent = build_http_agent(
        Duration::from_secs(8),
        "Kassette/0.1 (Desktop Audio Player)",
    );
    if let Some(bytes) = try_deezer_artist_photo(&deezer_agent, trimmed) {
        return Ok(Some(bytes));
    }
    try_mb_wikidata_artist_photo(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_deezer_exact_artist_photo_ignoring_tributes() {
        let json = r#"{
            "data": [
                {
                    "name": "Daft Punk Tribute Band",
                    "picture_xl": "https://cdn.example.com/tribute.jpg",
                    "picture_big": "",
                    "picture_medium": ""
                },
                {
                    "name": "Daft Punk",
                    "picture_xl": "https://cdn.example.com/daft_xl.jpg",
                    "picture_big": "https://cdn.example.com/daft_big.jpg",
                    "picture_medium": ""
                }
            ]
        }"#;
        assert_eq!(
            extract_deezer_artist_image_url(json, "Daft Punk").as_deref(),
            Some("https://cdn.example.com/daft_xl.jpg")
        );
        assert_eq!(extract_deezer_artist_image_url(json, "Unknown Artist"), None);
    }

    #[test]
    fn extracts_wikidata_qid_and_p18_filename() {
        let mb_search = r#"{"artists":[{"id":"abc-123","name":"Boards of Canada"}]}"#;
        assert_eq!(
            extract_mb_artist_id(mb_search, "Boards of Canada").as_deref(),
            Some("abc-123")
        );
        let mb_detail = r#"{
            "relations": [
                {"type": "discogs", "url": {"resource": "https://www.discogs.com/artist/1"}},
                {"type": "wikidata", "url": {"resource": "https://www.wikidata.org/wiki/Q207407"}}
            ]
        }"#;
        let qid = extract_wikidata_qid_from_mb(mb_detail).unwrap();
        assert_eq!(qid, "Q207407");

        let wd = r#"{
            "entities": {
                "Q207407": {
                    "claims": {
                        "P18": [{
                            "mainsnak": {
                                "datavalue": {
                                    "value": "Boards of Canada promo.jpg"
                                }
                            }
                        }]
                    }
                }
            }
        }"#;
        assert_eq!(
            extract_p18_filename_from_wikidata(wd, &qid).as_deref(),
            Some("Boards of Canada promo.jpg")
        );
    }
}

