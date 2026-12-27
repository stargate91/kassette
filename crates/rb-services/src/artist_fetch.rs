use crate::http::{ApiRateLimiter, build_http_agent, url_encode_component};
use rb_library::artist_art::normalize_artist_key;
use rb_library::cover_art::detect_image_mime;
use serde::Deserialize;
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;
const COMMONS_REQUEST_WIDTH: u32 = 2560;
const MIN_ARTIST_IMAGE_SIDE: u32 = 400;
const MB_USER_AGENT: &str = "Kassette/0.1.0 ( https://github.com/stargate91/kassette )";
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

fn mb_in_cooldown() -> bool {
    unix_now_secs() < MB_COOLDOWN_UNTIL_UNIX.load(Ordering::Relaxed)
}

fn trip_mb_cooldown() {
    let until = unix_now_secs().saturating_add(MB_BUSY_COOLDOWN_SECS);
    MB_COOLDOWN_UNTIL_UNIX.fetch_max(until, Ordering::Relaxed);
}

fn fetch_mb_json(agent: &ureq::Agent, url: &str, err_prefix: &str) -> Result<String, String> {
    if mb_in_cooldown() {
        return Err(format!("{err_prefix}: MusicBrainz cooldown active"));
    }
    for attempt in 0..MB_MAX_ATTEMPTS {
        MB_RATE_LIMITER.wait();
        if mb_in_cooldown() {
            return Err(format!("{err_prefix}: MusicBrainz cooldown active"));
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
                std::thread::sleep(Duration::from_millis(800));
            }
            Err(ureq::Error::Timeout(_) | ureq::Error::ConnectionFailed)
                if attempt + 1 < MB_MAX_ATTEMPTS =>
            {
                std::thread::sleep(Duration::from_millis(800));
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

#[derive(Debug, Clone, PartialEq, Eq)]
struct DeezerPicPick {
    url: String,
    is_xl: bool,
}

fn pick_deezer_artist_image(json_body: &str, target_artist: &str) -> Option<DeezerPicPick> {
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

    if valid_deezer_pic_url(&matched.picture_xl) {
        return Some(DeezerPicPick {
            url: matched.picture_xl.clone(),
            is_xl: true,
        });
    }
    if valid_deezer_pic_url(&matched.picture_big) {
        return Some(DeezerPicPick {
            url: matched.picture_big.clone(),
            is_xl: false,
        });
    }
    None
}

pub fn extract_deezer_artist_image_url(json_body: &str, target_artist: &str) -> Option<String> {
    pick_deezer_artist_image(json_body, target_artist).map(|p| p.url)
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
    extract_p18_filenames_from_wikidata(json_body, qid)
        .into_iter()
        .next()
}

pub fn extract_p18_filenames_from_wikidata(json_body: &str, qid: &str) -> Vec<String> {
    let root: serde_json::Value = match serde_json::from_str(json_body) {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!("Failed parsing Wikidata entity JSON for {qid}: {e}");
            return Vec::new();
        }
    };
    let Some(claims) = root
        .get("entities")
        .and_then(|e| e.get(qid))
        .and_then(|e| e.get("claims"))
        .and_then(|c| c.get("P18"))
        .and_then(|a| a.as_array())
    else {
        return Vec::new();
    };
    claims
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
        .collect()
}

/// Parses `(width, height)` from PNG, JPEG, or WebP headers without decoding full pixels.
pub fn parse_image_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    // PNG IHDR
    if bytes.len() >= 24 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" && &bytes[12..16] == b"IHDR" {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return (w > 0 && h > 0).then_some((w, h));
    }

    // WebP RIFF container
    if bytes.len() >= 30 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        match &bytes[12..16] {
            b"VP8 " => {
                let w = (u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3FFF) as u32;
                let h = (u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3FFF) as u32;
                return (w > 0 && h > 0).then_some((w, h));
            }
            b"VP8L" if bytes.len() >= 25 => {
                let bits = u32::from_le_bytes([bytes[21], bytes[22], bytes[23], bytes[24]]);
                let w = (bits & 0x3FFF) + 1;
                let h = ((bits >> 14) & 0x3FFF) + 1;
                return Some((w, h));
            }
            b"VP8X" => {
                let w = 1 + u32::from_le_bytes([bytes[24], bytes[25], bytes[26], 0]);
                let h = 1 + u32::from_le_bytes([bytes[27], bytes[28], bytes[29], 0]);
                return Some((w, h));
            }
            _ => {}
        }
    }

    // JPEG SOF markers
    if bytes.len() >= 4 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        let mut i = 2_usize;
        while i + 3 < bytes.len() {
            if bytes[i] != 0xFF {
                i += 1;
                continue;
            }
            while i < bytes.len() && bytes[i] == 0xFF {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let marker = bytes[i];
            i += 1;
            if marker == 0x00 || marker == 0x01 || (0xD0..=0xD9).contains(&marker) {
                continue;
            }
            if marker == 0xDA {
                break;
            }
            if i + 1 >= bytes.len() {
                break;
            }
            let seg_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
            if seg_len < 2 || i + seg_len > bytes.len() {
                break;
            }
            let is_sof = matches!(
                marker,
                0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
            );
            if is_sof && seg_len >= 7 && i + 7 <= bytes.len() {
                let h = u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]) as u32;
                let w = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
                return (w > 0 && h > 0).then_some((w, h));
            }
            i += seg_len;
        }
    }

    None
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
        return Err(format!("Artist image exceeds {} MB limit", MAX_IMAGE_BYTES / (1024 * 1024)));
    }
    if detect_image_mime(&bytes).is_none() {
        return Err("Downloaded artist image has unsupported format".to_string());
    }
    if let Some((w, h)) = parse_image_dimensions(&bytes)
        && w.max(h) < MIN_ARTIST_IMAGE_SIDE
    {
        return Err(format!(
            "Downloaded artist image too small ({w}x{h} < {MIN_ARTIST_IMAGE_SIDE}px)"
        ));
    }
    Ok(bytes)
}

enum DeezerFetchResult {
    Xl(Vec<u8>),
    Big(Vec<u8>),
    None,
}

fn upgrade_deezer_image_url_to(url: &str, side: u32) -> Option<String> {
    let (prefix, file) = url.rsplit_once('/')?;
    let (dims, rest) = file.split_once('-')?;
    let (w_str, h_str) = dims.split_once('x')?;
    let w: u32 = w_str.parse().ok()?;
    let h: u32 = h_str.parse().ok()?;
    if w >= side && h >= side {
        return None;
    }
    Some(format!("{prefix}/{side}x{side}-{rest}"))
}

fn candidate_deezer_urls(url: &str) -> Vec<String> {
    let mut urls = Vec::with_capacity(4);
    for side in [1900_u32, 1400, 1200] {
        if let Some(upgraded) = upgrade_deezer_image_url_to(url, side)
            && !urls.contains(&upgraded)
        {
            urls.push(upgraded);
        }
    }
    urls.push(url.to_string());
    urls
}

fn classify_deezer_bytes(bytes: Vec<u8>, pick_is_xl: bool) -> DeezerFetchResult {
    let is_hires = match parse_image_dimensions(&bytes) {
        Some((w, h)) => w.max(h) >= 900,
        None => pick_is_xl,
    };
    if is_hires {
        DeezerFetchResult::Xl(bytes)
    } else {
        DeezerFetchResult::Big(bytes)
    }
}

fn try_deezer_artist_photo(agent: &ureq::Agent, artist: &str) -> DeezerFetchResult {
    let url = format!(
        "https://api.deezer.com/search/artist?q={}&limit=6",
        url_encode_component(artist)
    );
    let mut resp = match agent.get(&url).call() {
        Ok(r) => r,
        Err(e) => {
            tracing::debug!("Deezer artist search request failed for '{artist}': {e}");
            return DeezerFetchResult::None;
        }
    };
    let body = match resp.body_mut().read_to_string() {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!("Failed reading Deezer response body for '{artist}': {e}");
            return DeezerFetchResult::None;
        }
    };
    let Some(pick) = pick_deezer_artist_image(&body, artist) else {
        return DeezerFetchResult::None;
    };
    let candidates = candidate_deezer_urls(&pick.url);
    let last_idx = candidates.len().saturating_sub(1);
    for (idx, candidate_url) in candidates.into_iter().enumerate() {
        match download_image_bytes(agent, &candidate_url) {
            Ok(bytes) => return classify_deezer_bytes(bytes, pick.is_xl),
            Err(e) => {
                if idx == last_idx {
                    tracing::warn!(
                        "Deezer portrait download failed for '{artist}' ({candidate_url}): {e}"
                    );
                } else {
                    tracing::debug!(
                        "Deezer high-res download failed for '{artist}' ({candidate_url}): {e}; trying smaller tier"
                    );
                }
            }
        }
    }
    DeezerFetchResult::None
}

fn image_quality_score(bytes: &[u8]) -> (bool, u32) {
    let Some((w, h)) = parse_image_dimensions(bytes) else {
        return (false, 0);
    };
    let is_landscape = w > h;
    (is_landscape, w.max(h))
}

fn try_mb_wikidata_artist_photos(artist: &str) -> Result<Vec<Vec<u8>>, String> {
    let agent = build_http_agent(Duration::from_secs(10), MB_USER_AGENT);
    let search_url = format!(
        "https://musicbrainz.org/ws/2/artist/?query=artist:{}&fmt=json&limit=5",
        url_encode_component(&format!("\"{artist}\""))
    );
    let search_body = fetch_mb_json(&agent, &search_url, "MusicBrainz artist search failed")?;
    let Some(mbid) = extract_mb_artist_id(&search_body, artist) else {
        return Ok(Vec::new());
    };
    let rels_url = format!(
        "https://musicbrainz.org/ws/2/artist/{}?inc=url-rels&fmt=json",
        url_encode_component(&mbid)
    );
    let rels_body = fetch_mb_json(&agent, &rels_url, "MusicBrainz artist lookup failed")?;
    let Some(qid) = extract_wikidata_qid_from_mb(&rels_body) else {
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
    let filenames = extract_p18_filenames_from_wikidata(&wd_body, &qid);
    if filenames.is_empty() {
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

fn combine_fetched_artist_images(
    wikidata_imgs: Vec<Vec<u8>>,
    deezer_pick: DeezerFetchResult,
) -> Vec<Vec<u8>> {
    let mut out: Vec<Vec<u8>> = Vec::new();
    let mut push_unique = |bytes: Vec<u8>| {
        if !out.iter().any(|existing| existing == &bytes) {
            out.push(bytes);
        }
    };
    match deezer_pick {
        DeezerFetchResult::Xl(dz_bytes) => {
            // Put Deezer 1900x1900 square promo first (`artist.<ext>` portrait),
            // followed by all Wikidata 2560px landscape/gallery shots (`fanart_01..`).
            push_unique(dz_bytes);
            for wd in wikidata_imgs {
                push_unique(wd);
            }
        }
        DeezerFetchResult::Big(big_bytes) => {
            if wikidata_imgs.is_empty() {
                push_unique(big_bytes);
            } else {
                for wd in wikidata_imgs {
                    push_unique(wd);
                }
            }
        }
        DeezerFetchResult::None => {
            for wd in wikidata_imgs {
                push_unique(wd);
            }
        }
    }
    out
}

/// Fetches all available high-resolution artist images from Deezer (`1900x1900` upgraded from
/// `picture_xl`) and MusicBrainz+Wikidata (`2560px`) concurrently, delivering each source batch
/// to `on_batch` as soon as it arrives so UI updates in ~200ms without stalling on MusicBrainz.
pub fn fetch_artist_images_streaming(
    artist: &str,
    mut on_batch: impl FnMut(Vec<Vec<u8>>),
) -> Result<usize, String> {
    let trimmed = artist.trim();
    if trimmed.is_empty() {
        return Ok(0);
    }

    enum FetchSourceMsg {
        Deezer(DeezerFetchResult),
        Wikidata(Result<Vec<Vec<u8>>, String>),
    }

    let (tx, rx) = mpsc::channel::<FetchSourceMsg>();
    let mut emitted: Vec<Vec<u8>> = Vec::new();
    let mut pending_big: Option<Vec<u8>> = None;
    let mut mb_err: Option<String> = None;

    std::thread::scope(|s| {
        let tx_dz = tx.clone();
        s.spawn(move || {
            let deezer_agent = build_http_agent(
                Duration::from_secs(8),
                "Kassette/0.1 (Desktop Audio Player)",
            );
            let _ = tx_dz.send(FetchSourceMsg::Deezer(try_deezer_artist_photo(
                &deezer_agent,
                trimmed,
            )));
        });
        let tx_mb = tx;
        s.spawn(move || {
            let _ = tx_mb.send(FetchSourceMsg::Wikidata(try_mb_wikidata_artist_photos(
                trimmed,
            )));
        });

        for _ in 0..2 {
            let Ok(msg) = rx.recv() else { break };
            match msg {
                FetchSourceMsg::Deezer(DeezerFetchResult::Xl(dz_bytes)) => {
                    if !emitted.iter().any(|b| b == &dz_bytes) {
                        emitted.push(dz_bytes.clone());
                        on_batch(vec![dz_bytes]);
                    }
                }
                FetchSourceMsg::Deezer(DeezerFetchResult::Big(big_bytes)) => {
                    pending_big = Some(big_bytes);
                }
                FetchSourceMsg::Deezer(DeezerFetchResult::None) => {}
                FetchSourceMsg::Wikidata(Ok(wd_imgs)) => {
                    let mut fresh = Vec::new();
                    for bytes in wd_imgs {
                        if !emitted.iter().any(|b| b == &bytes) {
                            emitted.push(bytes.clone());
                            fresh.push(bytes);
                        }
                    }
                    if !fresh.is_empty() {
                        on_batch(fresh);
                    }
                }
                FetchSourceMsg::Wikidata(Err(e)) => {
                    mb_err = Some(e);
                }
            }
        }
    });

    if emitted.is_empty()
        && let Some(big) = pending_big
    {
        emitted.push(big.clone());
        on_batch(vec![big]);
    }

    if emitted.is_empty()
        && let Some(err) = mb_err
    {
        return Err(err);
    }
    Ok(emitted.len())
}

/// Fetches all available high-resolution artist images from MusicBrainz+Wikidata (up to 2560px)
/// and Deezer (`1900x1900` upgraded from `picture_xl`) in parallel without discarding one for the other.
pub fn fetch_artist_images(artist: &str) -> Result<Vec<Vec<u8>>, String> {
    let trimmed = artist.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let (mb_result, deezer_pick) = std::thread::scope(|s| {
        let mb_handle = s.spawn(|| try_mb_wikidata_artist_photos(trimmed));
        let dz_handle = s.spawn(|| {
            let deezer_agent = build_http_agent(
                Duration::from_secs(8),
                "Kassette/0.1 (Desktop Audio Player)",
            );
            try_deezer_artist_photo(&deezer_agent, trimmed)
        });
        let mb_res = match mb_handle.join() {
            Ok(res) => res,
            Err(_) => Err("MusicBrainz+Wikidata worker panicked".to_string()),
        };
        let dz_res = dz_handle.join().unwrap_or(DeezerFetchResult::None);
        (mb_res, dz_res)
    });

    match mb_result {
        Ok(wd_imgs) => Ok(combine_fetched_artist_images(wd_imgs, deezer_pick)),
        Err(err) => {
            let imgs = combine_fetched_artist_images(Vec::new(), deezer_pick);
            if !imgs.is_empty() {
                tracing::debug!("MusicBrainz+Wikidata lookup failed for '{trimmed}' ({err}); keeping Deezer photos");
                Ok(imgs)
            } else {
                Err(err)
            }
        }
    }
}

/// Fetches the primary high-resolution artist image (convenience wrapper over `fetch_artist_images`).
pub fn fetch_artist_image(artist: &str) -> Result<Option<Vec<u8>>, String> {
    Ok(fetch_artist_images(artist)?.into_iter().next())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_descending_deezer_cdn_candidates() {
        let base = "https://cdn-images.dzcdn.net/images/artist/3b6398ecc901c50cf139e1f7ea8322a7/500x500-000000-80-0-0.jpg";
        assert_eq!(
            candidate_deezer_urls(base),
            vec![
                "https://cdn-images.dzcdn.net/images/artist/3b6398ecc901c50cf139e1f7ea8322a7/1900x1900-000000-80-0-0.jpg",
                "https://cdn-images.dzcdn.net/images/artist/3b6398ecc901c50cf139e1f7ea8322a7/1400x1400-000000-80-0-0.jpg",
                "https://cdn-images.dzcdn.net/images/artist/3b6398ecc901c50cf139e1f7ea8322a7/1200x1200-000000-80-0-0.jpg",
                base,
            ]
        );
        assert_eq!(
            upgrade_deezer_image_url_to("https://cdn.example.com/1900x1900-000000-80-0-0.jpg", 1900),
            None
        );
    }

    #[test]
    fn combines_wikidata_and_deezer_xl_without_dropping_either() {
        let wd1 = b"wikidata-wide-1".to_vec();
        let wd2 = b"wikidata-wide-2".to_vec();
        let dz = b"deezer-xl-1900".to_vec();

        let combined = combine_fetched_artist_images(
            vec![wd1.clone(), wd2.clone(), dz.clone()],
            DeezerFetchResult::Xl(dz.clone()),
        );
        assert_eq!(combined, vec![dz.clone(), wd1.clone(), wd2.clone()]);

        // Big (500x500) is omitted when Wikidata already provided high-res images,
        // but kept when Wikidata had none.
        let big = b"deezer-big-500".to_vec();
        assert_eq!(
            combine_fetched_artist_images(vec![wd1.clone()], DeezerFetchResult::Big(big.clone())),
            vec![wd1]
        );
        assert_eq!(
            combine_fetched_artist_images(Vec::new(), DeezerFetchResult::Big(big.clone())),
            vec![big]
        );
    }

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

        let med_only = r#"{
            "data": [{
                "name": "Daft Punk",
                "picture_xl": "",
                "picture_big": "",
                "picture_medium": "https://cdn.example.com/daft_med_250.jpg"
            }]
        }"#;
        assert_eq!(extract_deezer_artist_image_url(med_only, "Daft Punk"), None);
    }

    #[test]
    fn parses_png_jpeg_and_webp_dimensions_from_headers() {
        // Minimal PNG header (1920x1080)
        let mut png = Vec::from(&b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR"[..]);
        png.extend_from_slice(&1920_u32.to_be_bytes());
        png.extend_from_slice(&1080_u32.to_be_bytes());
        assert_eq!(parse_image_dimensions(&png), Some((1920, 1080)));

        // Minimal JPEG SOF0 segment (2560x1440)
        let mut jpg = vec![0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x0B, 8];
        jpg.extend_from_slice(&1440_u16.to_be_bytes());
        jpg.extend_from_slice(&2560_u16.to_be_bytes());
        jpg.extend_from_slice(&[3, 1, 0x11, 0]);
        assert_eq!(parse_image_dimensions(&jpg), Some((2560, 1440)));

        // Minimal VP8X WebP (2000x2000)
        let mut webp = Vec::from(&b"RIFF\x00\x00\x00\x00WEBPVP8X\x0A\x00\x00\x00\x00\x00\x00\x00"[..]);
        let w_m1 = (2000_u32 - 1).to_le_bytes();
        let h_m1 = (2000_u32 - 1).to_le_bytes();
        webp.extend_from_slice(&w_m1[..3]);
        webp.extend_from_slice(&h_m1[..3]);
        assert_eq!(parse_image_dimensions(&webp), Some((2000, 2000)));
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

