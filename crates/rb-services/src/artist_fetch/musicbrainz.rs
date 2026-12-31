use super::download_image_bytes;
use crate::http::{ApiRateLimiter, build_http_agent, url_encode_component};
use rb_library::artist_art::normalize_artist_key;
use rb_library::image_header::parse_image_dimensions;
use serde::Deserialize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const COMMONS_REQUEST_WIDTH: u32 = 2560;
pub(crate) const MB_USER_AGENT: &str =
    concat!("Sonde/", env!("CARGO_PKG_VERSION"), " ( https://github.com/stargate91/sonde )");
const MB_MIN_REQUEST_INTERVAL: Duration = Duration::from_millis(1100);
const MB_MAX_ATTEMPTS: usize = 2;
const MB_BUSY_COOLDOWN_SECS: u64 = 30;

static MB_RATE_LIMITER: ApiRateLimiter = ApiRateLimiter::new(MB_MIN_REQUEST_INTERVAL);
static MB_COOLDOWN_UNTIL_UNIX: AtomicU64 = AtomicU64::new(0);

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn mb_cooldown_remaining_secs() -> u64 {
    MB_COOLDOWN_UNTIL_UNIX
        .load(Ordering::Relaxed)
        .saturating_sub(unix_now_secs())
}

fn trip_mb_cooldown() {
    let until = unix_now_secs().saturating_add(MB_BUSY_COOLDOWN_SECS);
    MB_COOLDOWN_UNTIL_UNIX.fetch_max(until, Ordering::Relaxed);
}

pub(crate) fn fetch_mb_json(agent: &ureq::Agent, url: &str, err_prefix: &str) -> Result<String, String> {
    let rem = mb_cooldown_remaining_secs();
    if rem > 0 {
        tracing::debug!("MusicBrainz cooldown active ({rem}s remaining); skipping {url}");
        return Err(format!("{err_prefix}: MusicBrainz cooldown active ({rem}s left)"));
    }
    for attempt in 0..MB_MAX_ATTEMPTS {
        MB_RATE_LIMITER.wait();
        let rem = mb_cooldown_remaining_secs();
        if rem > 0 {
            tracing::debug!("MusicBrainz cooldown active ({rem}s remaining); skipping {url}");
            return Err(format!("{err_prefix}: MusicBrainz cooldown active ({rem}s left)"));
        }
        match agent.get(url).call() {
            Ok(mut resp) => {
                return resp
                    .body_mut()
                    .read_to_string()
                    .map_err(|e| format!("Failed reading MusicBrainz response: {e}"));
            }
            Err(ureq::Error::StatusCode(code @ (429 | 503))) => {
                trip_mb_cooldown();
                tracing::debug!(
                    "MusicBrainz returned HTTP {code}; pausing MusicBrainz lookups for {MB_BUSY_COOLDOWN_SECS}s"
                );
                return Err(format!("{err_prefix}: MusicBrainz HTTP {code}"));
            }
            Err(ureq::Error::StatusCode(code))
                if matches!(code, 500 | 502 | 504) && attempt + 1 < MB_MAX_ATTEMPTS =>
            {
                tracing::debug!(
                    "MusicBrainz transient HTTP {code} (attempt {}/{}), retrying after 800ms: {url}",
                    attempt + 1,
                    MB_MAX_ATTEMPTS
                );
                std::thread::sleep(Duration::from_millis(800));
            }
            Err(err @ (ureq::Error::Timeout(_) | ureq::Error::ConnectionFailed))
                if attempt + 1 < MB_MAX_ATTEMPTS =>
            {
                tracing::debug!(
                    "MusicBrainz transient transport error ({err}, attempt {}/{}), retrying after 800ms",
                    attempt + 1,
                    MB_MAX_ATTEMPTS
                );
                std::thread::sleep(Duration::from_millis(800));
            }
            Err(err) => return Err(format!("{err_prefix}: {err}")),
        }
    }
    Err(format!("{err_prefix}: exhausted retries"))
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

pub fn extract_mb_artist_id(
    json_body: &str,
    target_artist: &str,
) -> Result<Option<String>, String> {
    let resp: MbArtistSearchResp = serde_json::from_str(json_body)
        .map_err(|e| format!("Failed parsing MusicBrainz artist search JSON for '{target_artist}': {e}"))?;
    let target_key = normalize_artist_key(target_artist);
    if target_key.is_empty() {
        return Ok(None);
    }
    Ok(resp
        .artists
        .into_iter()
        .find(|a| !a.id.trim().is_empty() && normalize_artist_key(&a.name) == target_key)
        .map(|a| a.id))
}

pub fn extract_wikidata_qid_from_mb(json_body: &str) -> Result<Option<String>, String> {
    let resp: MbArtistDetailResp = serde_json::from_str(json_body)
        .map_err(|e| format!("Failed parsing MusicBrainz artist relations JSON: {e}"))?;
    for rel in resp.relations {
        if rel.rel_type.eq_ignore_ascii_case("wikidata")
            && let Some(url) = rel.url
            && let Some(qid) = url.resource.trim().rsplit('/').next()
            && qid.starts_with('Q')
            && qid[1..].chars().all(|c| c.is_ascii_digit())
        {
            return Ok(Some(qid.to_string()));
        }
    }
    Ok(None)
}

pub fn extract_p18_filename_from_wikidata(
    json_body: &str,
    qid: &str,
) -> Result<Option<String>, String> {
    Ok(extract_p18_filenames_from_wikidata(json_body, qid)?
        .into_iter()
        .next())
}

pub fn extract_p18_filenames_from_wikidata(
    json_body: &str,
    qid: &str,
) -> Result<Vec<String>, String> {
    let root: serde_json::Value = serde_json::from_str(json_body)
        .map_err(|e| format!("Failed parsing Wikidata entity JSON for {qid}: {e}"))?;
    let Some(claims) = root
        .get("entities")
        .and_then(|e| e.get(qid))
        .and_then(|e| e.get("claims"))
        .and_then(|c| c.get("P18"))
        .and_then(|a| a.as_array())
    else {
        return Ok(Vec::new());
    };
    Ok(claims
        .iter()
        .filter_map(|c| {
            c.get("mainsnak")?
                .get("datavalue")?
                .get("value")?
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .collect())
}

fn image_quality_score(bytes: &[u8]) -> (bool, u32) {
    let Some((w, h)) = parse_image_dimensions(bytes) else {
        return (false, 0);
    };
    let is_landscape = w > h;
    (is_landscape, w.max(h))
}

pub(super) fn try_mb_wikidata_artist_photos(artist: &str) -> Result<Vec<Vec<u8>>, String> {
    let agent = build_http_agent(Duration::from_secs(10), MB_USER_AGENT);
    let search_url = format!(
        "https://musicbrainz.org/ws/2/artist/?query=artist:{}&fmt=json&limit=5",
        url_encode_component(&format!("\"{artist}\""))
    );
    let search_body = fetch_mb_json(&agent, &search_url, "MusicBrainz artist search failed")?;
    let Some(mbid) = extract_mb_artist_id(&search_body, artist)? else {
        tracing::debug!("MusicBrainz search found no exact artist match for '{artist}'");
        return Ok(Vec::new());
    };
    let rels_url = format!(
        "https://musicbrainz.org/ws/2/artist/{}?inc=url-rels&fmt=json",
        url_encode_component(&mbid)
    );
    let rels_body = fetch_mb_json(&agent, &rels_url, "MusicBrainz artist lookup failed")?;
    let Some(qid) = extract_wikidata_qid_from_mb(&rels_body)? else {
        tracing::debug!("MusicBrainz artist {mbid} ('{artist}') has no Wikidata QID link");
        return Ok(Vec::new());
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
    let filenames = extract_p18_filenames_from_wikidata(&wd_body, &qid)?;
    if filenames.is_empty() {
        tracing::debug!("Wikidata entity {qid} ('{artist}') has no P18 image claims");
        return Ok(Vec::new());
    }

    let mut collected: Vec<(Vec<u8>, (bool, u32))> = Vec::new();
    let mut last_err = None;
    for filename in filenames.into_iter().take(4) {
        let commons_url = format!(
            "https://commons.wikimedia.org/wiki/Special:FilePath/{}?width={COMMONS_REQUEST_WIDTH}",
            url_encode_component(&filename.replace(' ', "_"))
        );
        match download_image_bytes(&agent, &commons_url) {
            Ok(bytes) => {
                if collected.iter().any(|(existing, _)| existing == &bytes) {
                    continue;
                }
                let score = image_quality_score(&bytes);
                collected.push((bytes, score));
            }
            Err(e) => {
                tracing::debug!("Wikidata Commons download failed for '{filename}': {e}");
                last_err = Some(e);
            }
        }
    }
    if !collected.is_empty() {
        collected.sort_by(|a, b| b.1.cmp(&a.1));
        return Ok(collected.into_iter().map(|(b, _)| b).collect());
    }
    if let Some(e) = last_err {
        return Err(e);
    }
    Ok(Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_wikidata_qid_and_p18_filename() {
        let mb_search = r#"{"artists":[{"id":"abc-123","name":"Boards of Canada"}]}"#;
        assert_eq!(
            extract_mb_artist_id(mb_search, "Boards of Canada")
                .unwrap()
                .as_deref(),
            Some("abc-123")
        );
        let mb_detail = r#"{
            "relations": [
                {"type": "discogs", "url": {"resource": "https://www.discogs.com/artist/1"}},
                {"type": "wikidata", "url": {"resource": "https://www.wikidata.org/wiki/Q207407"}}
            ]
        }"#;
        let qid = extract_wikidata_qid_from_mb(mb_detail).unwrap().unwrap();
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
            extract_p18_filename_from_wikidata(wd, &qid)
                .unwrap()
                .as_deref(),
            Some("Boards of Canada promo.jpg")
        );
    }
}

