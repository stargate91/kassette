use crate::http::build_http_agent;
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

pub fn extract_best_lyrics_from_get(json_body: &str) -> Result<Option<String>, String> {
    let entry: LrclibEntry =
        serde_json::from_str(json_body).map_err(|e| format!("LRCLIB JSON error: {e}"))?;
    Ok(pick_entry_lyrics(entry))
}

pub fn extract_best_lyrics_from_search(json_body: &str) -> Result<Option<String>, String> {
    let entries: Vec<LrclibEntry> =
        serde_json::from_str(json_body).map_err(|e| format!("LRCLIB search JSON error: {e}"))?;
    let mut best_plain: Option<String> = None;
    for entry in entries {
        if entry.instrumental {
            tracing::debug!("Skipping instrumental LRCLIB search entry");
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
        tracing::debug!("Skipping instrumental LRCLIB get entry");
        return None;
    }
    entry
        .synced_lyrics
        .filter(|s| !s.trim().is_empty())
        .or_else(|| entry.plain_lyrics.filter(|s| !s.trim().is_empty()))
}

const NOISE_KEYWORDS: &[&str] = &[
    "feat.",
    "feat ",
    "ft.",
    "ft ",
    "featuring",
    "remaster",
    "deluxe",
    "bonus",
    "radio edit",
    "single version",
    "album version",
    "explicit",
    "clean",
    "mono",
    "stereo",
    "live",
    "version",
    "mix",
    "edit",
    "acoustic",
    "demo",
];

fn contains_noise_keyword(s: &str) -> bool {
    let lower = s.trim().to_ascii_lowercase();
    NOISE_KEYWORDS.iter().any(|kw| lower.contains(kw))
}

/// Extracts the primary artist by stripping `feat.` / `ft.` / `featuring` and `,` / `;` collaborators.
pub fn clean_artist_name(artist: &str) -> String {
    let trimmed = artist.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_ascii_lowercase();
    let mut cut = trimmed.len();
    for sep in [" feat. ", " ft. ", " featuring ", " feat ", " ft ", ";"] {
        if let Some(idx) = lower.find(sep) {
            cut = cut.min(idx);
        }
    }
    if let Some(idx) = lower.find(',')
        && !lower[idx..].starts_with(", the ")
    {
        cut = cut.min(idx);
    }
    let out = trimmed[..cut].trim();
    if out.is_empty() {
        trimmed.to_string()
    } else {
        out.to_string()
    }
}

/// Strips trailing edition/remaster/feature noise tags from a track title while keeping genuine titles intact.
pub fn clean_track_title(title: &str) -> String {
    let original = title.trim();
    if original.is_empty() {
        return String::new();
    }
    let mut cur = original.to_string();
    loop {
        let mut next_cur: Option<String> = None;
        {
            let s = cur.trim();
            for (open, close) in [('(', ')'), ('[', ']')] {
                if s.ends_with(close)
                    && let Some(start) = s.rfind(open)
                {
                    let inner = &s[start + 1..s.len() - 1];
                    if contains_noise_keyword(inner) {
                        let prefix = s[..start].trim();
                        if !prefix.is_empty() {
                            next_cur = Some(prefix.to_string());
                            break;
                        }
                    }
                }
            }
            if next_cur.is_none()
                && let Some(dash_idx) = s.rfind(" - ")
            {
                let suffix = &s[dash_idx + 3..];
                if contains_noise_keyword(suffix) {
                    let prefix = s[..dash_idx].trim();
                    if !prefix.is_empty() {
                        next_cur = Some(prefix.to_string());
                    }
                }
            }
        }
        let Some(updated) = next_cur else {
            break;
        };
        cur = updated;
    }
    if cur.trim().is_empty() {
        original.to_string()
    } else {
        cur.trim().to_string()
    }
}

fn lrclib_get(
    agent: &ureq::Agent,
    artist: &str,
    title: &str,
    album: &str,
    duration_secs: u64,
) -> Result<Option<String>, String> {
    let mut req = agent
        .get("https://lrclib.net/api/get")
        .query("track_name", title);
    if !artist.is_empty() {
        req = req.query("artist_name", artist);
    }
    if !album.is_empty() {
        req = req.query("album_name", album);
    }
    if duration_secs > 0 {
        req = req.query("duration", duration_secs.to_string());
    }
    match req.call() {
        Ok(mut resp) => {
            let body = resp
                .body_mut()
                .read_to_string()
                .map_err(|e| format!("Failed to read LRCLIB response for {artist:?} - {title:?}: {e}"))?;
            extract_best_lyrics_from_get(&body)
        }
        Err(ureq::Error::StatusCode(404)) => {
            tracing::debug!("LRCLIB /api/get 404 miss for {artist:?} - {title:?}");
            Ok(None)
        }
        Err(e) => {
            tracing::warn!("LRCLIB /api/get failed for {artist:?} - {title:?}: {e}");
            Err(format!("LRCLIB request failed ({artist} - {title}): {e}"))
        }
    }
}

fn lrclib_search(agent: &ureq::Agent, artist: &str, title: &str) -> Result<Option<String>, String> {
    let mut req = agent
        .get("https://lrclib.net/api/search")
        .query("track_name", title);
    if !artist.is_empty() {
        req = req.query("artist_name", artist);
    }
    match req.call() {
        Ok(mut resp) => {
            let body = resp
                .body_mut()
                .read_to_string()
                .map_err(|e| format!("Failed to read LRCLIB search response for {artist:?} - {title:?}: {e}"))?;
            extract_best_lyrics_from_search(&body)
        }
        Err(ureq::Error::StatusCode(404)) => {
            tracing::debug!("LRCLIB /api/search 404 miss for {artist:?} - {title:?}");
            Ok(None)
        }
        Err(e) => {
            tracing::warn!("LRCLIB /api/search failed for {artist:?} - {title:?}: {e}");
            Err(format!("LRCLIB search failed ({artist} - {title}): {e}"))
        }
    }
}

pub fn fetch_lyrics_lrclib(
    artist: &str,
    title: &str,
    album: &str,
    duration_secs: u64,
) -> Result<Option<String>, String> {
    let raw_title = title.trim();
    let raw_artist = artist.trim();
    let raw_album = album.trim();
    if raw_title.is_empty() {
        return Err("Track has no title metadata for LRCLIB lookup".into());
    }
    let agent = build_http_agent(
        Duration::from_secs(8),
        "Kassette/0.1.0 (https://github.com/stargate91/kassette)",
    );

    if let Some(found) = lrclib_get(&agent, raw_artist, raw_title, raw_album, duration_secs)? {
        return Ok(Some(found));
    }
    if let Some(found) = lrclib_search(&agent, raw_artist, raw_title)? {
        return Ok(Some(found));
    }

    let cleaned_title = clean_track_title(raw_title);
    let cleaned_artist = clean_artist_name(raw_artist);
    if cleaned_title != raw_title || cleaned_artist != raw_artist {
        if let Some(found) = lrclib_get(&agent, &cleaned_artist, &cleaned_title, "", duration_secs)?
        {
            return Ok(Some(found));
        }
        if let Some(found) = lrclib_search(&agent, &cleaned_artist, &cleaned_title)? {
            return Ok(Some(found));
        }
    }

    if !cleaned_artist.is_empty() {
        let q = format!("{cleaned_artist} {cleaned_title}");
        match agent
            .get("https://lrclib.net/api/search")
            .query("q", &q)
            .call()
        {
            Ok(mut resp) => {
                let body = resp
                    .body_mut()
                    .read_to_string()
                    .map_err(|e| format!("Failed to read LRCLIB query response for {q:?}: {e}"))?;
                return extract_best_lyrics_from_search(&body);
            }
            Err(ureq::Error::StatusCode(404)) => {
                tracing::debug!("LRCLIB /api/search?q= 404 miss for {q:?}");
                return Ok(None);
            }
            Err(e) => {
                tracing::warn!("LRCLIB /api/search?q= failed for {q:?}: {e}");
                return Err(format!("LRCLIB query failed ({q}): {e}"));
            }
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
    fn cleans_feature_and_remaster_noise_without_mangling_real_titles() {
        assert_eq!(clean_artist_name("Daft Punk feat. Pharrell Williams"), "Daft Punk");
        assert_eq!(clean_artist_name("Artist A, Artist B; Artist C"), "Artist A");
        assert_eq!(clean_artist_name("Simon & Garfunkel"), "Simon & Garfunkel");

        assert_eq!(clean_track_title("Starboy (feat. Daft Punk)"), "Starboy");
        assert_eq!(clean_track_title("Midnight City (2013 Remaster)"), "Midnight City");
        assert_eq!(clean_track_title("Money [Deluxe Edition] - 2011 Remastered"), "Money");
        assert_eq!(clean_track_title("(Nice Dream)"), "(Nice Dream)");
        assert_eq!(clean_track_title("Song (Part 2)"), "Song (Part 2)");
    }
}
