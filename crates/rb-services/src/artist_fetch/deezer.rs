use super::download_image_bytes;
use crate::http::url_encode_component;
use rb_library::artist_art::normalize_artist_key;
use rb_library::image_header::parse_image_dimensions;
use serde::Deserialize;

#[derive(Deserialize)]
struct DeezerSearchResp {
    #[serde(default)]
    data: Vec<DeezerArtist>,
    #[serde(default)]
    error: Option<DeezerApiError>,
}

#[derive(Deserialize)]
struct DeezerApiError {
    #[serde(default)]
    code: u64,
    #[serde(default)]
    message: String,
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

#[derive(Debug, Clone, PartialEq, Eq)]
struct DeezerPicPick {
    url: String,
    is_xl: bool,
}

pub(super) enum DeezerFetchResult {
    Xl(Vec<u8>),
    Big(Vec<u8>),
    None,
    TransientError(String),
}

fn valid_deezer_pic_url(url: &str) -> bool {
    let trimmed = url.trim();
    !trimmed.is_empty()
        && (trimmed.starts_with("https://") || trimmed.starts_with("http://"))
        && !trimmed.contains("/artist//")
        && !trimmed.ends_with("/artist/d41d8cd98f00b204e9800998ecf8427e-1000x1000-000000-80-0-0.jpg")
}

enum DeezerParseOutcome {
    Found(DeezerPicPick),
    NotFound,
    QuotaOrError(String),
}

fn parse_deezer_artist_image(json_body: &str, target_artist: &str) -> DeezerParseOutcome {
    let resp: DeezerSearchResp = match serde_json::from_str(json_body) {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!("Failed parsing Deezer artist search JSON for '{target_artist}': {e}");
            return DeezerParseOutcome::QuotaOrError(format!("Deezer parse error: {e}"));
        }
    };
    if let Some(err) = resp.error {
        return DeezerParseOutcome::QuotaOrError(format!(
            "Deezer API error {}: {}",
            err.code, err.message
        ));
    }
    let target_key = normalize_artist_key(target_artist);
    if target_key.is_empty() {
        return DeezerParseOutcome::NotFound;
    }
    let Some(matched) = resp
        .data
        .iter()
        .find(|a| normalize_artist_key(&a.name) == target_key)
    else {
        return DeezerParseOutcome::NotFound;
    };

    if valid_deezer_pic_url(&matched.picture_xl) {
        return DeezerParseOutcome::Found(DeezerPicPick {
            url: matched.picture_xl.clone(),
            is_xl: true,
        });
    }
    if valid_deezer_pic_url(&matched.picture_big) {
        return DeezerParseOutcome::Found(DeezerPicPick {
            url: matched.picture_big.clone(),
            is_xl: false,
        });
    }
    DeezerParseOutcome::NotFound
}

pub fn extract_deezer_artist_image_url(json_body: &str, target_artist: &str) -> Option<String> {
    match parse_deezer_artist_image(json_body, target_artist) {
        DeezerParseOutcome::Found(p) => Some(p.url),
        _ => None,
    }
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

pub(super) fn try_deezer_artist_photo(agent: &ureq::Agent, artist: &str) -> DeezerFetchResult {
    let url = format!(
        "https://api.deezer.com/search/artist?q={}&limit=6",
        url_encode_component(artist)
    );
    let mut picked: Option<DeezerPicPick> = None;
    let mut last_transient: Option<String> = None;

    for attempt in 0..2 {
        let mut resp = match agent.get(&url).call() {
            Ok(r) => r,
            Err(ureq::Error::StatusCode(code @ (429 | 503))) if attempt == 0 => {
                tracing::debug!("Deezer HTTP {code} for '{artist}'; backing off 1.5s");
                last_transient = Some(format!("Deezer HTTP {code}"));
                std::thread::sleep(std::time::Duration::from_millis(1500));
                continue;
            }
            Err(e) => {
                tracing::debug!("Deezer artist search request failed for '{artist}': {e}");
                return DeezerFetchResult::TransientError(format!("Deezer request failed: {e}"));
            }
        };
        let body = match resp.body_mut().read_to_string() {
            Ok(b) => b,
            Err(e) => {
                tracing::warn!("Failed reading Deezer response body for '{artist}': {e}");
                return DeezerFetchResult::TransientError(format!("Deezer body read failed: {e}"));
            }
        };
        match parse_deezer_artist_image(&body, artist) {
            DeezerParseOutcome::Found(pick) => {
                picked = Some(pick);
                break;
            }
            DeezerParseOutcome::NotFound => return DeezerFetchResult::None,
            DeezerParseOutcome::QuotaOrError(msg) => {
                tracing::debug!("{msg} for '{artist}' (attempt {})", attempt + 1);
                last_transient = Some(msg);
                if attempt == 0 {
                    std::thread::sleep(std::time::Duration::from_millis(1600));
                }
            }
        }
    }

    let Some(pick) = picked else {
        return DeezerFetchResult::TransientError(
            last_transient.unwrap_or_else(|| "Deezer quota/error".to_string()),
        );
    };
    let candidates = candidate_deezer_urls(&pick.url);
    let last_idx = candidates.len().saturating_sub(1);
    let mut last_cdn_err: Option<String> = None;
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
                last_cdn_err = Some(e);
            }
        }
    }
    match last_cdn_err {
        Some(err) => DeezerFetchResult::TransientError(format!(
            "Deezer CDN download failed for '{artist}': {err}"
        )),
        None => DeezerFetchResult::None,
    }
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
    fn treats_deezer_quota_json_as_transient_error_rather_than_not_found() {
        let quota_json =
            r#"{"error":{"type":"Exception","message":"Quota limit exceeded","code":4}}"#;
        assert!(matches!(
            parse_deezer_artist_image(quota_json, "Daft Punk"),
            DeezerParseOutcome::QuotaOrError(_)
        ));
    }
}

