use serde::Deserialize;
use std::time::Duration;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LrclibEntry {
    synced_lyrics: Option<String>,
    plain_lyrics: Option<String>,
    #[serde(default)]
    instrumental: bool,
}

pub(crate) fn extract_best_lyrics_from_get(json_body: &str) -> Result<Option<String>, String> {
    let entry: LrclibEntry =
        serde_json::from_str(json_body).map_err(|e| format!("LRCLIB JSON error: {e}"))?;
    Ok(pick_entry_lyrics(entry))
}

pub(crate) fn extract_best_lyrics_from_search(json_body: &str) -> Result<Option<String>, String> {
    let entries: Vec<LrclibEntry> =
        serde_json::from_str(json_body).map_err(|e| format!("LRCLIB search JSON error: {e}"))?;
    let mut best_plain: Option<String> = None;
    for entry in entries {
        if entry.instrumental {
            continue;
        }
        if let Some(synced) = entry.synced_lyrics.filter(|s| !s.trim().is_empty()) {
            return Ok(Some(synced));
        }
        if best_plain.is_none()
            && let Some(plain) = entry.plain_lyrics.filter(|s| !s.trim().is_empty())
        {
            best_plain = Some(plain);
        }
    }
    Ok(best_plain)
}

fn pick_entry_lyrics(entry: LrclibEntry) -> Option<String> {
    if entry.instrumental {
        return None;
    }
    entry
        .synced_lyrics
        .filter(|s| !s.trim().is_empty())
        .or_else(|| entry.plain_lyrics.filter(|s| !s.trim().is_empty()))
}

pub(crate) fn build_http_agent(timeout: Duration, user_agent: &str) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .build();
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .timeout_connect(Some(Duration::from_secs(4)))
        .user_agent(user_agent)
        .tls_config(tls)
        .build()
        .new_agent()
}

pub(crate) fn fetch_lyrics_lrclib(
    artist: &str,
    title: &str,
    album: &str,
    duration_secs: u64,
) -> Result<Option<String>, String> {
    if title.trim().is_empty() {
        return Err("Track has no title metadata for LRCLIB lookup".into());
    }
    let agent = build_http_agent(
        Duration::from_secs(8),
        "Kassette/0.1.0 (https://github.com/stargate91/kassette)",
    );

    let mut req = agent
        .get("https://lrclib.net/api/get")
        .query("track_name", title.trim());
    if !artist.trim().is_empty() {
        req = req.query("artist_name", artist.trim());
    }
    if !album.trim().is_empty() {
        req = req.query("album_name", album.trim());
    }
    if duration_secs > 0 {
        req = req.query("duration", duration_secs.to_string());
    }

    match req.call() {
        Ok(mut resp) => {
            let body = resp
                .body_mut()
                .read_to_string()
                .map_err(|e| format!("Failed to read LRCLIB response: {e}"))?;
            if let Some(found) = extract_best_lyrics_from_get(&body)? {
                return Ok(Some(found));
            }
        }
        Err(ureq::Error::StatusCode(404)) => {}
        Err(e) => return Err(format!("LRCLIB request failed: {e}")),
    }

    // Fallback to /api/search when exact duration/album match returns 404.
    let mut sreq = agent
        .get("https://lrclib.net/api/search")
        .query("track_name", title.trim());
    if !artist.trim().is_empty() {
        sreq = sreq.query("artist_name", artist.trim());
    }
    match sreq.call() {
        Ok(mut resp) => {
            let body = resp
                .body_mut()
                .read_to_string()
                .map_err(|e| format!("Failed to read LRCLIB search response: {e}"))?;
            if let Some(found) = extract_best_lyrics_from_search(&body)? {
                return Ok(Some(found));
            }
        }
        Err(ureq::Error::StatusCode(404)) => {}
        Err(e) => return Err(format!("LRCLIB search failed: {e}")),
    }

    // Broad fallback query using primary artist + title if structured fields missed.
    let primary_artist = artist.split(',').next().unwrap_or("").trim();
    if !primary_artist.is_empty() {
        let q = format!("{primary_artist} {}", title.trim());
        match agent
            .get("https://lrclib.net/api/search")
            .query("q", q)
            .call()
        {
            Ok(mut resp) => {
                let body = resp
                    .body_mut()
                    .read_to_string()
                    .map_err(|e| format!("Failed to read LRCLIB query response: {e}"))?;
                return extract_best_lyrics_from_search(&body);
            }
            Err(ureq::Error::StatusCode(404)) => return Ok(None),
            Err(e) => return Err(format!("LRCLIB query failed: {e}")),
        }
    }

    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lrclib_parser_prefers_synced_over_plain_and_skips_instrumental() {
        let exact = r#"{"syncedLyrics":"[00:10.00]Hello","plainLyrics":"Hello","instrumental":false}"#;
        assert_eq!(
            extract_best_lyrics_from_get(exact).unwrap().as_deref(),
            Some("[00:10.00]Hello")
        );

        let search = r#"[
            {"syncedLyrics":null,"plainLyrics":"Inst","instrumental":true},
            {"syncedLyrics":null,"plainLyrics":"Plain only","instrumental":false},
            {"syncedLyrics":"[00:05.00]Synced hit","plainLyrics":"Plain","instrumental":false}
        ]"#;
        assert_eq!(
            extract_best_lyrics_from_search(search).unwrap().as_deref(),
            Some("[00:05.00]Synced hit")
        );
    }

    #[test]
    fn http_agent_explicitly_selects_native_tls_provider() {
        let agent = build_http_agent(Duration::from_secs(5), "KassetteTest/0.1");
        assert_eq!(
            agent.config().tls_config().provider(),
            ureq::tls::TlsProvider::NativeTls
        );
    }
}

