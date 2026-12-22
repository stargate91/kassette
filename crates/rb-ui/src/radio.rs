use serde::Deserialize;
use std::time::Duration;

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct RadioStation {
    #[serde(default)]
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) url_resolved: String,
    #[serde(default)]
    pub(crate) url: String,
    #[serde(default)]
    pub(crate) codec: String,
    #[serde(default)]
    pub(crate) bitrate: u32,
    #[serde(default)]
    pub(crate) countrycode: String,
    #[serde(default)]
    pub(crate) tags: String,
    #[serde(default)]
    pub(crate) votes: i64,
}

impl RadioStation {
    pub(crate) fn stream_url(&self) -> Option<&str> {
        let resolved = self.url_resolved.trim();
        if resolved.starts_with("http://") || resolved.starts_with("https://") {
            return Some(resolved);
        }
        let raw = self.url.trim();
        if raw.starts_with("http://") || raw.starts_with("https://") {
            return Some(raw);
        }
        None
    }
}

pub(crate) fn parse_radio_stations_json(raw: &str) -> Result<Vec<RadioStation>, String> {
    let mut stations: Vec<RadioStation> =
        serde_json::from_str(raw).map_err(|e| format!("Invalid Radio Browser JSON: {e}"))?;
    stations.retain(|s| !s.name.trim().is_empty() && s.stream_url().is_some());
    Ok(stations)
}

pub(crate) fn url_encode_component(s: &str) -> String {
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

pub(crate) fn normalize_country_code(raw: &str) -> Option<String> {
    let letters: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if letters.len() != 2 {
        return None;
    }
    if letters == "UK" {
        Some("GB".to_string())
    } else {
        Some(letters)
    }
}

pub(crate) fn build_search_query_string(query: &str, tag: &str, countrycode: &str) -> String {
    let mut params = vec![
        "hidebroken=true".to_string(),
        "order=votes".to_string(),
        "reverse=true".to_string(),
        "limit=60".to_string(),
    ];
    let q = query.trim();
    if !q.is_empty() {
        params.push(format!("name={}", url_encode_component(q)));
    }
    let t = tag.trim();
    if !t.is_empty() {
        params.push(format!("tag={}", url_encode_component(t)));
    }
    if let Some(cc) = normalize_country_code(countrycode) {
        params.push(format!("countrycode={}", url_encode_component(&cc)));
    }
    params.join("&")
}

pub(crate) fn search_radio_stations(
    query: &str,
    tag: &str,
    countrycode: &str,
) -> Result<Vec<RadioStation>, String> {
    let agent = crate::lyrics_fetch::build_http_agent(
        Duration::from_secs(8),
        "Kassette/0.1 (Desktop Audio Player)",
    );
    let qs = build_search_query_string(query, tag, countrycode);

    let mut last_err = String::from("No Radio Browser mirrors reachable");
    for host in [
        "https://de1.api.radio-browser.info",
        "https://fi1.api.radio-browser.info",
        "https://at1.api.radio-browser.info",
    ] {
        let url = format!("{host}/json/stations/search?{qs}");
        match agent.get(&url).call() {
            Ok(mut resp) => {
                let body = resp
                    .body_mut()
                    .read_to_string()
                    .map_err(|e| format!("Failed reading Radio Browser body: {e}"))?;
                return parse_radio_stations_json(&body);
            }
            Err(e) => {
                tracing::warn!("Radio Browser mirror {host} failed: {e}");
                last_err = e.to_string();
            }
        }
    }
    Err(last_err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_radio_browser_json_and_filters_invalid_urls() {
        let raw = r#"[
            {
                "name": "SomaFM Groove Salad",
                "url_resolved": "https://ice1.somafm.com/groovesalad-256-mp3",
                "url": "",
                "codec": "MP3",
                "bitrate": 256,
                "countrycode": "US",
                "tags": "ambient,chillout",
                "votes": 4200
            },
            {
                "name": "Broken Entry",
                "url_resolved": "ftp://invalid.example.com/stream",
                "url": "",
                "codec": "MP3",
                "bitrate": 128,
                "countrycode": "DE",
                "tags": "",
                "votes": 10
            }
        ]"#;
        let stations = parse_radio_stations_json(raw).expect("parse stations");
        assert_eq!(stations.len(), 1);
        assert_eq!(stations[0].name, "SomaFM Groove Salad");
        assert_eq!(
            stations[0].stream_url(),
            Some("https://ice1.somafm.com/groovesalad-256-mp3")
        );
    }

    #[test]
    fn builds_radio_search_query_with_normalized_countrycode() {
        assert_eq!(
            build_search_query_string("Record", "electronic", "ru"),
            "hidebroken=true&order=votes&reverse=true&limit=60&name=Record&tag=electronic&countrycode=RU"
        );
        assert_eq!(
            build_search_query_string("", "", "uk"),
            "hidebroken=true&order=votes&reverse=true&limit=60&countrycode=GB"
        );
        assert_eq!(
            build_search_query_string("", "jazz", "  "),
            "hidebroken=true&order=votes&reverse=true&limit=60&tag=jazz"
        );
    }
}

