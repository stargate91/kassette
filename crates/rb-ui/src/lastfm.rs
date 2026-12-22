use crate::lyrics_fetch::build_http_agent;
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
pub(crate) struct LastfmConfig {
    pub(crate) enabled: bool,
    pub(crate) send_now_playing: bool,
    pub(crate) scrobble_radio: bool,
    pub(crate) auto_love_5star: bool,
    pub(crate) threshold_pct: u8,
    pub(crate) ignored_path_patterns: String,
    pub(crate) username: Option<String>,
    pub(crate) session_key: Option<String>,
    pub(crate) custom_api_key: String,
    pub(crate) custom_api_secret: String,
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
    pub(crate) fn has_compile_time_keys() -> bool {
        COMPILE_TIME_API_KEY.is_some_and(|s| !s.trim().is_empty())
            && COMPILE_TIME_API_SECRET.is_some_and(|s| !s.trim().is_empty())
    }

    pub(crate) fn resolve_api_pair(&self) -> Option<(String, String)> {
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

    pub(crate) fn resolve_session(&self) -> Option<LastfmCredentials> {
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

    pub(crate) fn is_connected(&self) -> bool {
        self.resolve_session().is_some()
    }

    pub(crate) fn is_path_ignored(&self, path: &std::path::Path) -> bool {
        if self.ignored_path_patterns.trim().is_empty() {
            return false;
        }
        let lower_path = path.to_string_lossy().to_ascii_lowercase();
        self.ignored_path_patterns
            .split([',', ';', '\n'])
            .map(|p| p.trim().to_ascii_lowercase())
            .filter(|p| !p.is_empty())
            .any(|pat| lower_path.contains(&pat))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LastfmCredentials {
    pub(crate) api_key: String,
    pub(crate) api_secret: String,
    pub(crate) session_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScrobblePayload {
    pub(crate) artist: String,
    pub(crate) track: String,
    pub(crate) album: Option<String>,
    pub(crate) track_number: Option<u32>,
    pub(crate) duration_secs: Option<u32>,
    pub(crate) mbid: Option<String>,
}

impl ScrobblePayload {
    pub(crate) fn into_pending(self, timestamp_unix: i64) -> PendingScrobble {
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

#[derive(Debug, Clone, Default)]
pub(crate) struct LastfmUiStatus {
    pub(crate) pending_count: usize,
    pub(crate) last_scrobbled: Option<String>,
    pub(crate) recent_events: Vec<String>,
    pub(crate) last_error: Option<String>,
    pub(crate) auth_invalid: bool,
    pub(crate) auth_pending_url: Option<String>,
    pub(crate) auth_in_progress: bool,
    pub(crate) loved_cache: Option<(rb_core::TrackId, bool)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LastfmError {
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
pub(crate) enum AuthSessionPoll {
    Pending,
    Ready { username: String, session_key: String },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct BatchScrobbleReport {
    pub(crate) accepted_ids: Vec<i64>,
    pub(crate) accepted_labels: Vec<String>,
}

/// Extracts strictly the **first** `ARTIST` value (never falls back to `ALBUM ARTIST`,
/// never joins multiple artists, and preserves commas within a single artist name).
pub(crate) fn extract_primary_artist(track: &Track) -> Option<String> {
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
pub(crate) fn extract_scrobble_meta(track: &Track) -> Option<ScrobblePayload> {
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
        .or_else(|| track.tags.get_first("MUSICBRAINZ TRACK ID"))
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

pub(crate) fn sign_params(params: &BTreeMap<String, String>, secret: &str) -> String {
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

pub(crate) fn auth_get_token(api_key: &str, api_secret: &str) -> Result<(String, String), String> {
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

pub(crate) fn auth_get_session(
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

pub(crate) fn update_now_playing(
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

pub(crate) fn scrobble_batch(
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

pub(crate) fn parse_batch_scrobble_response(
    body: &str,
    items: &[PendingScrobble],
) -> Result<BatchScrobbleReport, LastfmError> {
    if let Err((code, msg)) = check_lastfm_api_error(body) {
        return Err(map_api_error(code, msg));
    }
    let v: serde_json::Value = serde_json::from_str(body)
        .map_err(|e| LastfmError::Transient(format!("Invalid track.scrobble JSON: {e}")))?;

    let mut report = BatchScrobbleReport::default();
    if let Some(scrobbles) = v.get("scrobbles") {
        let single_or_arr = scrobbles.get("scrobble");
        let entries: Vec<&serde_json::Value> = match single_or_arr {
            Some(serde_json::Value::Array(arr)) => arr.iter().collect(),
            Some(obj @ serde_json::Value::Object(_)) => vec![obj],
            _ => Vec::new(),
        };
        if entries.len() == items.len() {
            for (item, _) in items.iter().zip(entries) {
                report.accepted_ids.push(item.id);
                report
                    .accepted_labels
                    .push(format!("{} — {}", item.artist, item.track));
            }
            return Ok(report);
        }
    }
    // Fallback: API returned no error object, mark the sent slice accepted.
    for item in items {
        report.accepted_ids.push(item.id);
        report
            .accepted_labels
            .push(format!("{} — {}", item.artist, item.track));
    }
    Ok(report)
}

pub(crate) fn set_track_love(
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

/// Self-contained RFC 1321 MD5 digest formatted as lowercase 32-char hex (for Last.fm `api_sig`).
pub(crate) fn md5_hex(input: &[u8]) -> String {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];

    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity(input.len() + 72);
    msg.extend_from_slice(input);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());

    let mut a0: u32 = 0x6745_2301;
    let mut b0: u32 = 0xefcd_ab89;
    let mut c0: u32 = 0x98ba_dcfe;
    let mut d0: u32 = 0x1032_5476;

    for chunk in msg.as_chunks::<64>().0 {
        let mut m = [0_u32; 16];
        for (idx, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            m[idx] = u32::from_le_bytes(*word);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | (!b & d), i),
                16..=31 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let temp = d;
            d = c;
            c = b;
            let sum = a.wrapping_add(f).wrapping_add(K[i]).wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(S[i]));
            a = temp;
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }

    let mut digest = [0_u8; 16];
    digest[0..4].copy_from_slice(&a0.to_le_bytes());
    digest[4..8].copy_from_slice(&b0.to_le_bytes());
    digest[8..12].copy_from_slice(&c0.to_le_bytes());
    digest[12..16].copy_from_slice(&d0.to_le_bytes());

    let mut hex = String::with_capacity(32);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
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
    fn md5_hex_matches_rfc1321_vectors() {
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex(b"a"), "0cc175b9c0f1b6a831c399e269772661");
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            md5_hex(b"message digest"),
            "f96b697d7cb7938d525a2f31aaf161d0"
        );
        assert_eq!(
            md5_hex(b"abcdefghijklmnopqrstuvwxyz"),
            "c3fcd3d76192e4007dfb496cca67e13b"
        );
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
    }
}
