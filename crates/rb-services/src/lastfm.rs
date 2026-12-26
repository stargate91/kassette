pub use crate::md5::md5_hex;
use crate::http::build_http_agent;
use rb_core::{TagMap, Track};
use rb_library::PendingScrobble;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;

const LASTFM_ENDPOINT: &str = "https://ws.audioscrobbler.com/2.0/";
const LASTFM_USER_AGENT: &str = "Kassette/0.1 (Desktop Audio Player; https://github.com/stargate91/kassette)";

const COMPILE_TIME_API_KEY: Option<&str> = option_env!("KASSETTE_LASTFM_API_KEY");
const COMPILE_TIME_API_SECRET: Option<&str> = option_env!("KASSETTE_LASTFM_API_SECRET");

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct LastfmConfig {
    pub enabled: bool,
    pub send_now_playing: bool,
    pub scrobble_radio: bool,
    pub auto_love_5star: bool,
    pub threshold_pct: u8,
    pub ignored_path_patterns: String,
    pub username: Option<String>,
    pub session_key: Option<String>,
    pub custom_api_key: String,
    pub custom_api_secret: String,
}

impl Default for LastfmConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            send_now_playing: true,
            scrobble_radio: true,
            auto_love_5star: false,
            threshold_pct: 50,
            ignored_path_patterns: String::new(),
            username: None,
            session_key: None,
            custom_api_key: String::new(),
            custom_api_secret: String::new(),
        }
    }
}

impl LastfmConfig {
    pub fn has_compile_time_keys() -> bool {
        COMPILE_TIME_API_KEY.is_some_and(|s| !s.trim().is_empty())
            && COMPILE_TIME_API_SECRET.is_some_and(|s| !s.trim().is_empty())
    }

    pub fn resolve_api_pair(&self) -> Option<(String, String)> {
        let k = self.custom_api_key.trim();
        let s = self.custom_api_secret.trim();
        if !k.is_empty() && !s.is_empty() {
            return Some((k.to_string(), s.to_string()));
        }
        let ck = COMPILE_TIME_API_KEY?.trim();
        let cs = COMPILE_TIME_API_SECRET?.trim();
        if !ck.is_empty() && !cs.is_empty() {
            Some((ck.to_string(), cs.to_string()))
        } else {
            None
        }
    }

    pub fn resolve_session(&self) -> Option<LastfmCredentials> {
        let (api_key, api_secret) = self.resolve_api_pair()?;
        let session_key = self
            .session_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())?
            .to_string();
        Some(LastfmCredentials {
            api_key,
            api_secret,
            session_key,
        })
    }

    pub fn is_connected(&self) -> bool {
        self.resolve_session().is_some()
    }

    pub fn is_path_ignored(&self, path: &std::path::Path) -> bool {
        if self.ignored_path_patterns.trim().is_empty() {
            return false;
        }
        let norm_path = path.to_string_lossy().to_ascii_lowercase().replace('\\', "/");
        self.ignored_path_patterns
            .split([',', ';', '\n'])
            .map(|p| p.trim().to_ascii_lowercase().replace('\\', "/"))
            .filter(|p| !p.is_empty())
            .any(|pat| {
                if pat.contains('*') || pat.contains('?') {
                    glob_match(&pat, &norm_path)
                } else {
                    norm_path.contains(&pat)
                }
            })
    }
}

fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0_usize, 0_usize);
    let (mut star_pi, mut star_ti) = (None::<usize>, 0_usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastfmCredentials {
    pub api_key: String,
    pub api_secret: String,
    pub session_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScrobblePayload {
    pub artist: String,
    pub track: String,
    pub album: Option<String>,
    pub track_number: Option<u32>,
    pub duration_secs: Option<u32>,
    pub mbid: Option<String>,
}

impl ScrobblePayload {
    pub fn into_pending(self, timestamp_unix: i64) -> PendingScrobble {
        PendingScrobble {
            id: 0,
            artist: self.artist,
            track: self.track,
            album: self.album,
            track_number: self.track_number,
            duration_secs: self.duration_secs,
            mbid: self.mbid,
            timestamp_unix,
            attempts: 0,
            last_error: None,
            last_attempt_unix: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LastfmError {
    AuthInvalid(String),
    Transient(String),
    Rejected(String),
}

impl std::fmt::Display for LastfmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AuthInvalid(m) | Self::Transient(m) | Self::Rejected(m) => f.write_str(m),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthSessionPoll {
    Pending,
    Ready { username: String, session_key: String },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchScrobbleReport {
    pub accepted_ids: Vec<i64>,
    pub accepted_labels: Vec<String>,
    pub ignored_ids: Vec<i64>,
}

/// Extracts strictly the **first** `ARTIST` value (never falls back to `ALBUM ARTIST`,
/// never joins multiple artists, and preserves commas within a single artist name).
pub fn extract_primary_artist(track: &Track) -> Option<String> {
    for raw in track.tags.get_all("ARTIST") {
        for part in TagMap::split_multi_value_iter(raw) {
            if !part.is_empty() {
                return Some(part.to_string());
            }
        }
    }
    None
}

/// Builds Last.fm metadata for a track. Never emits or falls back to `ALBUM ARTIST`.
pub fn extract_scrobble_meta(track: &Track) -> Option<ScrobblePayload> {
    let artist = extract_primary_artist(track)?;
    let title = track
        .tags
        .get_first("TITLE")
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();

    let album = if track.is_stream() {
        None
    } else {
        track
            .tags
            .get_first("ALBUM")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };

    let track_number = track.tags.get_first("TRACKNUMBER").and_then(|raw| {
        let head = raw.split('/').next().unwrap_or(raw).trim();
        head.parse::<u32>().ok().filter(|&n| n > 0)
    });

    let dur_ms = track.effective_duration_ms();
    let duration_secs = (dur_ms >= 1000).then_some((dur_ms / 1000) as u32);

    let mbid = track
        .tags
        .get_first("MUSICBRAINZ_TRACKID")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    Some(ScrobblePayload {
        artist,
        track: title,
        album,
        track_number,
        duration_secs,
        mbid,
    })
}

pub fn sign_params(params: &BTreeMap<String, String>, secret: &str) -> String {
    let mut raw = String::new();
    for (k, v) in params {
        if k == "format" || k == "callback" {
            continue;
        }
        raw.push_str(k);
        raw.push_str(v);
    }
    raw.push_str(secret);
    md5_hex(raw.as_bytes())
}

fn call_lastfm(
    params: BTreeMap<String, String>,
    secret: &str,
    post: bool,
) -> Result<String, LastfmError> {
    let sig = sign_params(&params, secret);
    let agent = build_http_agent(Duration::from_secs(10), LASTFM_USER_AGENT);

    let resp = if post {
        let mut form: Vec<(&str, &str)> = Vec::with_capacity(params.len() + 2);
        for (k, v) in &params {
            form.push((k.as_str(), v.as_str()));
        }
        form.push(("api_sig", &sig));
        form.push(("format", "json"));
        agent.post(LASTFM_ENDPOINT).send_form(form)
    } else {
        let mut req = agent.get(LASTFM_ENDPOINT);
        for (k, v) in &params {
            req = req.query(k.as_str(), v.as_str());
        }
        req = req.query("api_sig", &sig).query("format", "json");
        req.call()
    };

    match resp {
        Ok(mut ok) => ok
            .body_mut()
            .read_to_string()
            .map_err(|e| LastfmError::Transient(format!("Failed reading Last.fm response: {e}"))),
        Err(ureq::Error::StatusCode(code)) => {
            if code == 403 || code == 401 {
                Err(LastfmError::AuthInvalid(format!("Last.fm auth HTTP {code}")))
            } else if code >= 500 || code == 429 {
                Err(LastfmError::Transient(format!("Last.fm temporary HTTP {code}")))
            } else {
                Err(LastfmError::Rejected(format!("Last.fm HTTP {code}")))
            }
        }
        Err(e) => Err(LastfmError::Transient(format!("Last.fm request failed: {e}"))),
    }
}

#[derive(Deserialize)]
struct LastfmErrPayload {
    error: Option<u32>,
    message: Option<String>,
}

fn check_lastfm_api_error(body: &str) -> Result<(), (u32, String)> {
    if let Ok(err) = serde_json::from_str::<LastfmErrPayload>(body)
        && let Some(code) = err.error
    {
        return Err((code, err.message.unwrap_or_else(|| format!("Last.fm error {code}"))));
    }
    Ok(())
}

fn map_api_error(code: u32, msg: String) -> LastfmError {
    match code {
        4 | 9 | 10 | 26 => LastfmError::AuthInvalid(format!("{msg} (error {code})")),
        11 | 16 | 29 | 8 => LastfmError::Transient(format!("{msg} (error {code})")),
        _ => LastfmError::Rejected(format!("{msg} (error {code})")),
    }
}

#[derive(Deserialize)]
struct TokenResp {
    token: Option<String>,
}

pub fn auth_get_token(api_key: &str, api_secret: &str) -> Result<(String, String), String> {
    let mut params = BTreeMap::new();
    params.insert("method".into(), "auth.getToken".into());
    params.insert("api_key".into(), api_key.to_string());
    let body = call_lastfm(params, api_secret, false).map_err(|e| e.to_string())?;
    if let Err((code, msg)) = check_lastfm_api_error(&body) {
        return Err(format!("{msg} (error {code})"));
    }
    let parsed: TokenResp =
        serde_json::from_str(&body).map_err(|e| format!("Invalid auth.getToken JSON: {e}"))?;
    let token = parsed
        .token
        .filter(|t| !t.trim().is_empty())
        .ok_or_else(|| "Last.fm returned empty auth token".to_string())?;
    let url = format!("https://www.last.fm/api/auth/?api_key={api_key}&token={token}");
    Ok((token, url))
}

#[derive(Deserialize)]
struct SessionResp {
    session: Option<SessionBody>,
}

#[derive(Deserialize)]
struct SessionBody {
    name: String,
    key: String,
}

pub fn auth_get_session(
    api_key: &str,
    api_secret: &str,
    token: &str,
) -> Result<AuthSessionPoll, LastfmError> {
    let mut params = BTreeMap::new();
    params.insert("method".into(), "auth.getSession".into());
    params.insert("api_key".into(), api_key.to_string());
    params.insert("token".into(), token.to_string());
    let body = call_lastfm(params, api_secret, false)?;
    if let Err((code, msg)) = check_lastfm_api_error(&body) {
        // Error 14: "This token has not been authorized yet"
        if code == 14 {
            return Ok(AuthSessionPoll::Pending);
        }
        return Err(map_api_error(code, msg));
    }
    let parsed: SessionResp = serde_json::from_str(&body)
        .map_err(|e| LastfmError::Rejected(format!("Invalid auth.getSession JSON: {e}")))?;
    let sess = parsed
        .session
        .ok_or_else(|| LastfmError::Rejected("Last.fm session missing in response".into()))?;
    Ok(AuthSessionPoll::Ready {
        username: sess.name,
        session_key: sess.key,
    })
}

pub fn update_now_playing(
    creds: &LastfmCredentials,
    payload: &ScrobblePayload,
) -> Result<(), LastfmError> {
    let mut params = BTreeMap::new();
    params.insert("method".into(), "track.updateNowPlaying".into());
    params.insert("api_key".into(), creds.api_key.clone());
    params.insert("sk".into(), creds.session_key.clone());
    params.insert("artist".into(), payload.artist.clone());
    params.insert("track".into(), payload.track.clone());
    if let Some(ref album) = payload.album {
        params.insert("album".into(), album.clone());
    }
    if let Some(tn) = payload.track_number {
        params.insert("trackNumber".into(), tn.to_string());
    }
    if let Some(dur) = payload.duration_secs {
        params.insert("duration".into(), dur.to_string());
    }
    if let Some(ref mbid) = payload.mbid {
        params.insert("mbid".into(), mbid.clone());
    }

    let body = call_lastfm(params, &creds.api_secret, true)?;
    if let Err((code, msg)) = check_lastfm_api_error(&body) {
        return Err(map_api_error(code, msg));
    }
    Ok(())
}

pub fn scrobble_batch(
    creds: &LastfmCredentials,
    items: &[PendingScrobble],
) -> Result<BatchScrobbleReport, LastfmError> {
    if items.is_empty() {
        return Ok(BatchScrobbleReport::default());
    }
    let slice = &items[..items.len().min(50)];
    let mut params = BTreeMap::new();
    params.insert("method".into(), "track.scrobble".into());
    params.insert("api_key".into(), creds.api_key.clone());
    params.insert("sk".into(), creds.session_key.clone());

    for (idx, item) in slice.iter().enumerate() {
        params.insert(format!("artist[{idx}]"), item.artist.clone());
        params.insert(format!("track[{idx}]"), item.track.clone());
        params.insert(
            format!("timestamp[{idx}]"),
            item.timestamp_unix.to_string(),
        );
        if let Some(ref album) = item.album {
            params.insert(format!("album[{idx}]"), album.clone());
        }
        if let Some(tn) = item.track_number {
            params.insert(format!("trackNumber[{idx}]"), tn.to_string());
        }
        if let Some(dur) = item.duration_secs {
            params.insert(format!("duration[{idx}]"), dur.to_string());
        }
        if let Some(ref mbid) = item.mbid {
            params.insert(format!("mbid[{idx}]"), mbid.clone());
        }
    }

    let body = call_lastfm(params, &creds.api_secret, true)?;
    parse_batch_scrobble_response(&body, slice)
}

pub fn parse_batch_scrobble_response(
    body: &str,
    items: &[PendingScrobble],
) -> Result<BatchScrobbleReport, LastfmError> {
    if let Err((code, msg)) = check_lastfm_api_error(body) {
        return Err(map_api_error(code, msg));
    }
    let v: serde_json::Value = serde_json::from_str(body)
        .map_err(|e| LastfmError::Transient(format!("Invalid track.scrobble JSON: {e}")))?;

    let mut report = BatchScrobbleReport::default();
    let scrobbles = v.get("scrobbles").ok_or_else(|| {
        LastfmError::Transient("Unexpected Last.fm track.scrobble JSON: missing 'scrobbles'".into())
    })?;
    let single_or_arr = scrobbles.get("scrobble");
    let entries: Vec<&serde_json::Value> = match single_or_arr {
        Some(serde_json::Value::Array(arr)) => arr.iter().collect(),
        Some(obj @ serde_json::Value::Object(_)) => vec![obj],
        _ => Vec::new(),
    };
    if entries.len() != items.len() {
        return Err(LastfmError::Transient(format!(
            "Unexpected Last.fm scrobble response count: expected {}, got {}",
            items.len(),
            entries.len()
        )));
    }
    for (item, entry) in items.iter().zip(entries) {
        let ignored_code = entry
            .get("ignoredMessage")
            .and_then(|im| im.get("code"))
            .and_then(|c| c.as_str().or_else(|| c.as_i64().map(|_| "")))
            .unwrap_or("0");
        let code_num = entry
            .get("ignoredMessage")
            .and_then(|im| im.get("code"))
            .and_then(|c| c.as_i64().or_else(|| c.as_str().and_then(|s| s.parse().ok())))
            .unwrap_or(0);
        if code_num != 0 || (!ignored_code.is_empty() && ignored_code != "0") {
            let ignored_text = entry
                .get("ignoredMessage")
                .and_then(|im| im.get("#text"))
                .and_then(|t| t.as_str())
                .unwrap_or("");
            tracing::warn!(
                "Last.fm ignored scrobble '{} - {}' (code={code_num}): {ignored_text}",
                item.artist,
                item.track
            );
            report.ignored_ids.push(item.id);
        } else {
            report.accepted_ids.push(item.id);
            report
                .accepted_labels
                .push(format!("{} - {}", item.artist, item.track));
        }
    }
    Ok(report)
}

pub fn set_track_love(
    creds: &LastfmCredentials,
    artist: &str,
    track: &str,
    loved: bool,
) -> Result<(), LastfmError> {
    let mut params = BTreeMap::new();
    params.insert(
        "method".into(),
        if loved { "track.love" } else { "track.unlove" }.into(),
    );
    params.insert("api_key".into(), creds.api_key.clone());
    params.insert("sk".into(), creds.session_key.clone());
    params.insert("artist".into(), artist.to_string());
    params.insert("track".into(), track.to_string());
    let body = call_lastfm(params, &creds.api_secret, true)?;
    if let Err((code, msg)) = check_lastfm_api_error(&body) {
        return Err(map_api_error(code, msg));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rb_core::{AudioProperties, ReplayGainInfo, TrackId};
    use std::path::PathBuf;

    fn make_track() -> Track {
        Track {
            id: TrackId(1),
            path: PathBuf::from("/music/01.flac"),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 1000,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties {
                duration_ms: 215_000,
                ..Default::default()
            },
            replay_gain: ReplayGainInfo::default(),
            tags: TagMap::new(),
            rating: None,
            play_count: 0,
            in_library: true,
        }
    }

    #[test]
    fn sign_params_sorts_keys_skips_format_and_appends_secret() {
        let mut p = BTreeMap::new();
        p.insert("method".into(), "auth.getSession".into());
        p.insert("api_key".into(), "KEY123".into());
        p.insert("token".into(), "TOK".into());
        p.insert("format".into(), "json".into());
        let expected = md5_hex(b"api_keyKEY123methodauth.getSessiontokenTOKSECRET");
        assert_eq!(sign_params(&p, "SECRET"), expected);
    }

    #[test]
    fn extract_scrobble_meta_uses_only_first_artist_and_never_album_artist() {
        let mut t = make_track();
        t.tags.set_multi("ARTIST", "Four Tet; Burial; Thom Yorke");
        t.tags.set_single("ALBUM ARTIST", "Various Artists");
        t.tags.set_single("ALBUM", "Compilation Vol. 1");
        t.tags.set_single("TITLE", "Nova");
        t.tags.set_single("TRACKNUMBER", "02/10");

        let meta = extract_scrobble_meta(&t).expect("valid scrobble meta");
        assert_eq!(meta.artist, "Four Tet");
        assert_eq!(meta.track, "Nova");
        assert_eq!(meta.album.as_deref(), Some("Compilation Vol. 1"));
        assert_eq!(meta.track_number, Some(2));
        assert_eq!(meta.duration_secs, Some(215));

        // Comma inside a single artist name must not be split
        let mut t_comma = make_track();
        t_comma.tags.add("ARTIST", "Tyler, The Creator");
        t_comma.tags.add("ARTIST", "Kali Uchis");
        t_comma.tags.set_single("TITLE", "See You Again");
        let meta_comma = extract_scrobble_meta(&t_comma).unwrap();
        assert_eq!(meta_comma.artist, "Tyler, The Creator");

        // Missing ARTIST must NOT fall back to ALBUM ARTIST
        let mut t_no_artist = make_track();
        t_no_artist.tags.set_single("ALBUM ARTIST", "Album Artist Should Not Be Sent");
        t_no_artist.tags.set_single("TITLE", "Orphan Track");
        assert!(extract_scrobble_meta(&t_no_artist).is_none());
    }

    #[test]
    fn parse_batch_response_detects_auth_error_vs_accepted_batch() {
        let err_json = r#"{"error":9,"message":"Invalid session key - Please re-authenticate"}"#;
        let items = vec![PendingScrobble {
            id: 7,
            artist: "Autechre".into(),
            track: "Eutow".into(),
            album: None,
            track_number: None,
            duration_secs: Some(256),
            mbid: None,
            timestamp_unix: 1_700_000_000,
            attempts: 0,
            last_error: None,
            last_attempt_unix: None,
        }];
        let res = parse_batch_scrobble_response(err_json, &items);
        assert!(matches!(res, Err(LastfmError::AuthInvalid(_))));

        let ok_json = r##"{"scrobbles":{"@attr":{"accepted":1,"ignored":0},"scrobble":{"track":{"#text":"Eutow"}}}}"##;
        let ok_res = parse_batch_scrobble_response(ok_json, &items).unwrap();
        assert_eq!(ok_res.accepted_ids, vec![7]);
        assert!(ok_res.ignored_ids.is_empty());

        let ignored_json = r##"{"scrobbles":{"@attr":{"accepted":0,"ignored":1},"scrobble":{"ignoredMessage":{"code":"1","#text":"Artist ignored"}}}}"##;
        let ign_res = parse_batch_scrobble_response(ignored_json, &items).unwrap();
        assert!(ign_res.accepted_ids.is_empty());
        assert_eq!(ign_res.ignored_ids, vec![7]);

        let malformed_json = r#"{"unexpected":true}"#;
        assert!(matches!(
            parse_batch_scrobble_response(malformed_json, &items),
            Err(LastfmError::Transient(_))
        ));
    }
}

