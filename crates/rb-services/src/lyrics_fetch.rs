use crate::http::build_http_agent;
use serde::Deserialize;
use std::time::Duration;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LrclibEntry {
    #[serde(default)]
    track_name: Option<String>,
    #[serde(default)]
    artist_name: Option<String>,
    #[serde(default)]
    duration: Option<f64>,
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
    extract_best_lyrics_from_search_matching(json_body, "", "", 0)
}

/// Validates LRCLIB `/api/search` candidates against the requested artist, track title
/// (including remix/version qualifiers), and duration so fuzzy search never returns
/// an unrelated original/remix with mismatched vocals or synced timestamps.
pub fn extract_best_lyrics_from_search_matching(
    json_body: &str,
    expected_artist: &str,
    expected_title: &str,
    expected_duration_secs: u64,
) -> Result<Option<String>, String> {
    let entries: Vec<LrclibEntry> =
        serde_json::from_str(json_body).map_err(|e| format!("LRCLIB search JSON error: {e}"))?;
    let mut best_plain: Option<String> = None;
    for entry in entries {
        if entry.instrumental {
            tracing::debug!("Skipping instrumental LRCLIB search entry");
            continue;
        }
        if !entry_matches_request(
            &entry,
            expected_artist,
            expected_title,
            expected_duration_secs,
        ) {
            tracing::debug!(
                "Skipping mismatched LRCLIB search entry {:?} - {:?} ({:?}s) for {:?} - {:?} ({expected_duration_secs}s)",
                entry.artist_name,
                entry.track_name,
                entry.duration,
                expected_artist,
                expected_title
            );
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

fn entry_matches_request(
    entry: &LrclibEntry,
    expected_artist: &str,
    expected_title: &str,
    expected_duration_secs: u64,
) -> bool {
    let exp_title = expected_title.trim();
    if !exp_title.is_empty()
        && let Some(ref cand_title) = entry.track_name
        && !titles_compatible(exp_title, cand_title)
    {
        return false;
    }

    let exp_artist = expected_artist.trim();
    if !exp_artist.is_empty()
        && let Some(ref cand_artist) = entry.artist_name
        && !artists_compatible(exp_artist, cand_artist)
    {
        return false;
    }

    if expected_duration_secs > 0
        && let Some(cand_dur) = entry.duration
        && cand_dur > 0.0
    {
        let diff = (cand_dur - expected_duration_secs as f64).abs();
        if diff > 15.0 {
            return false;
        }
    }

    true
}

fn normalize_words(s: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    for ch in s.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                cur.push(lc);
            }
        } else if !cur.is_empty() {
            words.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

fn is_version_qualifier(segment: &str) -> bool {
    const VERSION_WORDS: &[&str] = &[
        "remix",
        "mix",
        "vip",
        "edit",
        "version",
        "dub",
        "bootleg",
        "rework",
        "refix",
        "mashup",
        "flip",
        "live",
        "acoustic",
        "demo",
        "instrumental",
        "karaoke",
        "radio",
        "club",
        "extended",
        "unplugged",
    ];
    let words = normalize_words(segment);
    words.iter().any(|w| VERSION_WORDS.contains(&w.as_str()))
}

/// Splits a track title into `(base_title_without_noise_or_version, version_qualifiers)`.
fn split_title_and_versions(title: &str) -> (String, Vec<String>) {
    let mut cur = clean_track_title(title);
    let mut versions = Vec::new();
    loop {
        let mut next: Option<(String, String)> = None;
        {
            let s = cur.trim();
            for (open, close) in [('(', ')'), ('[', ']')] {
                if s.ends_with(close)
                    && let Some(start) = s.rfind(open)
                {
                    let inner = s[start + 1..s.len() - 1].trim();
                    let prefix = s[..start].trim();
                    if !prefix.is_empty() && is_version_qualifier(inner) {
                        next = Some((prefix.to_string(), inner.to_string()));
                        break;
                    }
                }
            }
            if next.is_none()
                && let Some(dash_idx) = s.rfind(" - ")
            {
                let suffix = s[dash_idx + 3..].trim();
                let prefix = s[..dash_idx].trim();
                if !prefix.is_empty() && is_version_qualifier(suffix) {
                    next = Some((prefix.to_string(), suffix.to_string()));
                }
            }
        }
        let Some((prefix, ver)) = next else {
            break;
        };
        versions.push(normalize_words(&ver).join(" "));
        cur = prefix;
    }
    versions.reverse();
    (normalize_words(&cur).join(" "), versions)
}

fn titles_compatible(expected: &str, candidate: &str) -> bool {
    let (exp_base, exp_vers) = split_title_and_versions(expected);
    let (cand_base, cand_vers) = split_title_and_versions(candidate);
    if exp_base.is_empty() || cand_base.is_empty() || exp_base != cand_base {
        return false;
    }
    // If the user asked for a specific remix/version (e.g. "Pendulum Remix"), never fall back
    // to the original track (no version tag) or a different remix.
    if !exp_vers.is_empty() {
        return exp_vers
            .iter()
            .all(|ev| cand_vers.iter().any(|cv| cv == ev));
    }
    // If the user asked for an original track, reject remixes / alternate versions.
    cand_vers.is_empty()
}

fn artists_compatible(expected: &str, candidate: &str) -> bool {
    let exp_clean = clean_artist_name(expected);
    let cand_clean = clean_artist_name(candidate);
    let exp_norm = normalize_words(&exp_clean).join(" ");
    let cand_norm = normalize_words(&cand_clean).join(" ");
    if exp_norm.is_empty() || cand_norm.is_empty() {
        return false;
    }
    exp_norm == cand_norm || cand_norm.contains(&exp_norm) || exp_norm.contains(&cand_norm)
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

const SAME_RECORDING_NOISE_PHRASES: &[&[&str]] = &[
    &["feat"],
    &["ft"],
    &["featuring"],
    &["remaster"],
    &["remastered"],
    &["deluxe"],
    &["deluxe", "edition"],
    &["expanded", "edition"],
    &["special", "edition"],
    &["anniversary", "edition"],
    &["collectors", "edition"],
    &["collector", "s", "edition"],
    &["bonus", "track"],
    &["bonus", "tracks"],
    &["explicit"],
    &["mono"],
    &["stereo"],
];

fn contains_noise_keyword(s: &str) -> bool {
    if is_version_qualifier(s) {
        return false;
    }
    let words = normalize_words(s);
    if words.is_empty() {
        return false;
    }
    SAME_RECORDING_NOISE_PHRASES.iter().any(|phrase| {
        words
            .windows(phrase.len())
            .any(|win| win.iter().map(String::as_str).eq(phrase.iter().copied()))
    })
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

fn lrclib_search(
    agent: &ureq::Agent,
    artist: &str,
    title: &str,
    expected_artist: &str,
    expected_title: &str,
    duration_secs: u64,
) -> Result<Option<String>, String> {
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
            extract_best_lyrics_from_search_matching(
                &body,
                expected_artist,
                expected_title,
                duration_secs,
            )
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
        concat!("Sonde/", env!("CARGO_PKG_VERSION"), " (https://github.com/stargate91/sonde)"),
    );

    if let Some(found) = lrclib_get(&agent, raw_artist, raw_title, raw_album, duration_secs)? {
        return Ok(Some(found));
    }
    if let Some(found) = lrclib_search(
        &agent,
        raw_artist,
        raw_title,
        raw_artist,
        raw_title,
        duration_secs,
    )? {
        return Ok(Some(found));
    }

    let cleaned_title = clean_track_title(raw_title);
    let cleaned_artist = clean_artist_name(raw_artist);
    if cleaned_title != raw_title || cleaned_artist != raw_artist {
        if let Some(found) = lrclib_get(&agent, &cleaned_artist, &cleaned_title, "", duration_secs)?
        {
            return Ok(Some(found));
        }
        if let Some(found) = lrclib_search(
            &agent,
            &cleaned_artist,
            &cleaned_title,
            raw_artist,
            &cleaned_title,
            duration_secs,
        )? {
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
                return extract_best_lyrics_from_search_matching(
                    &body,
                    raw_artist,
                    &cleaned_title,
                    duration_secs,
                );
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

        // Remixes, mixes, edits, and version tags must NEVER be stripped to the original title,
        // and substrings like "edit" in "Credit" or "live" in "Alive" must not false-match.
        assert_eq!(
            clean_track_title("Voodoo People (Pendulum Remix)"),
            "Voodoo People (Pendulum Remix)"
        );
        assert_eq!(
            clean_track_title("Smack My Bitch Up (Sub Focus Remix)"),
            "Smack My Bitch Up (Sub Focus Remix)"
        );
        assert_eq!(
            clean_track_title("Track (Club Mix) (2020 Remaster)"),
            "Track (Club Mix)"
        );
        assert_eq!(
            clean_track_title("Track (Pendulum Remix) [feat. MC]"),
            "Track (Pendulum Remix)"
        );
        assert_eq!(clean_track_title("Song (Credit Mix)"), "Song (Credit Mix)");
        assert_eq!(clean_track_title("Song (Credit Check)"), "Song (Credit Check)");
        assert_eq!(clean_track_title("Song (Stay Alive)"), "Song (Stay Alive)");
    }

    #[test]
    fn search_matcher_rejects_original_or_wrong_remix_and_mismatched_duration() {
        let search = r#"[
            {"trackName":"Voodoo People","artistName":"The Prodigy","duration":387.0,"syncedLyrics":"[00:10.00]Original","plainLyrics":"Original","instrumental":false},
            {"trackName":"Voodoo People (Other Remix)","artistName":"The Prodigy","duration":307.0,"syncedLyrics":"[00:12.00]Other","plainLyrics":"Other","instrumental":false},
            {"trackName":"Voodoo People (Pendulum Remix)","artistName":"The Prodigy","duration":307.0,"syncedLyrics":"[00:25.00]Pendulum","plainLyrics":"Pendulum","instrumental":false}
        ]"#;
        assert_eq!(
            extract_best_lyrics_from_search_matching(
                search,
                "The Prodigy",
                "Voodoo People (Pendulum Remix)",
                307
            )
            .unwrap()
            .as_deref(),
            Some("[00:25.00]Pendulum")
        );

        let only_original = r#"[
            {"trackName":"Smack My Bitch Up","artistName":"The Prodigy","duration":342.0,"syncedLyrics":"[00:15.00]Original","plainLyrics":"Original","instrumental":false}
        ]"#;
        assert_eq!(
            extract_best_lyrics_from_search_matching(
                only_original,
                "The Prodigy",
                "Smack My Bitch Up (Sub Focus Remix)",
                310
            )
            .unwrap(),
            None
        );

        // Even with matching title, reject wildly mismatched durations (>15s off)
        let wrong_dur = r#"[
            {"trackName":"Voodoo People (Pendulum Remix)","artistName":"The Prodigy","duration":180.0,"syncedLyrics":"[00:05.00]Wrong cut","plainLyrics":null,"instrumental":false}
        ]"#;
        assert_eq!(
            extract_best_lyrics_from_search_matching(
                wrong_dur,
                "The Prodigy",
                "Voodoo People (Pendulum Remix)",
                307
            )
            .unwrap(),
            None
        );
    }
}
