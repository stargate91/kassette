use crate::http::{ApiRateLimiter, build_http_agent};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const ACOUSTID_ENDPOINT: &str = "https://api.acoustid.org/v2/lookup";
const ACOUSTID_USER_AGENT: &str = "Kassette/0.1 (Desktop Audio Player; https://github.com/stargate91/kassette)";
const ACOUSTID_MIN_INTERVAL: Duration = Duration::from_millis(350);
const ACOUSTID_MAX_ATTEMPTS: usize = 3;
const ACOUSTID_MIN_SCORE: f64 = 0.80;
const COMPILE_TIME_ACOUSTID_KEY: Option<&str> = option_env!("KASSETTE_ACOUSTID_API_KEY");

static ACOUSTID_RATE_LIMITER: ApiRateLimiter = ApiRateLimiter::new(ACOUSTID_MIN_INTERVAL);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct AcoustIdConfig {
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub fpcalc_path: String,
}

impl AcoustIdConfig {
    pub fn resolve_api_key(&self) -> Option<String> {
        let user_key = self.api_key.trim();
        if !user_key.is_empty() {
            return Some(user_key.to_string());
        }
        COMPILE_TIME_ACOUSTID_KEY
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }

    pub fn resolve_fpcalc_binary(&self) -> PathBuf {
        rb_core::tools::resolve_tool_binary("fpcalc", Some(&self.fpcalc_path))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AcoustIdMatch {
    pub acoustid_id: String,
    pub recording_id: String,
    pub release_id: Option<String>,
    pub artist_ids: Vec<String>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FpcalcError {
    MissingBinary(String),
    Failed(String),
}

#[derive(Deserialize)]
struct FpcalcJson {
    #[serde(default)]
    duration: f64,
    #[serde(default)]
    fingerprint: String,
}

pub fn parse_fpcalc_json(raw: &str) -> Result<(u64, String), String> {
    let parsed: FpcalcJson =
        serde_json::from_str(raw).map_err(|e| format!("Invalid fpcalc JSON output: {e}"))?;
    let fp = parsed.fingerprint.trim();
    if fp.is_empty() {
        return Err("fpcalc returned an empty fingerprint".into());
    }
    if !parsed.duration.is_finite() || parsed.duration < 1.0 {
        return Err("fpcalc returned invalid audio duration".into());
    }
    Ok((parsed.duration.round() as u64, fp.to_string()))
}

pub fn run_fpcalc(fpcalc_bin: &Path, audio_path: &Path) -> Result<(u64, String), FpcalcError> {
    let mut cmd = Command::new(fpcalc_bin);
    cmd.arg("-json").arg(audio_path);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let output = cmd.output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            FpcalcError::MissingBinary(format!(
                "Chromaprint binary '{}' not found (install fpcalc or set its path in Preferences -> Media Library).",
                fpcalc_bin.display()
            ))
        } else {
            FpcalcError::Failed(format!("Failed to run {}: {e}", fpcalc_bin.display()))
        }
    })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(FpcalcError::Failed(format!(
            "fpcalc exited with {}: {}",
            output.status,
            stderr.trim()
        )));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_fpcalc_json(&stdout).map_err(FpcalcError::Failed)
}

#[derive(Deserialize)]
struct AcoustIdLookupResponse {
    #[serde(default)]
    status: String,
    error: Option<AcoustIdErrObj>,
    #[serde(default)]
    results: Vec<AcoustIdResultRaw>,
}

#[derive(Deserialize)]
struct AcoustIdErrObj {
    message: Option<String>,
}

#[derive(Deserialize)]
struct AcoustIdResultRaw {
    #[serde(default)]
    id: String,
    #[serde(default)]
    score: f64,
    #[serde(default)]
    recordings: Vec<AcoustIdRecordingRaw>,
}

#[derive(Deserialize)]
struct AcoustIdRecordingRaw {
    #[serde(default)]
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    artists: Vec<AcoustIdIdRef>,
    #[serde(default)]
    releasegroups: Vec<AcoustIdReleaseGroupRaw>,
}

#[derive(Deserialize)]
struct AcoustIdReleaseGroupRaw {
    #[serde(default)]
    title: String,
    #[serde(default)]
    releases: Vec<AcoustIdReleaseRaw>,
}

#[derive(Deserialize)]
struct AcoustIdReleaseRaw {
    #[serde(default)]
    id: String,
    #[serde(default)]
    title: String,
}

#[derive(Deserialize)]
struct AcoustIdIdRef {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
}

pub fn parse_acoustid_response(raw: &str) -> Result<Option<AcoustIdMatch>, String> {
    let resp: AcoustIdLookupResponse =
        serde_json::from_str(raw).map_err(|e| format!("Invalid AcoustID JSON: {e}"))?;
    if resp.status != "ok" {
        let msg = resp
            .error
            .and_then(|e| e.message)
            .unwrap_or_else(|| format!("AcoustID status '{}'", resp.status));
        return Err(msg);
    }
    let mut best: Option<AcoustIdMatch> = None;
    for r in resp.results {
        if r.score < ACOUSTID_MIN_SCORE {
            continue;
        }
        let Some(rec) = r.recordings.into_iter().find(|rc| !rc.id.trim().is_empty()) else {
            continue;
        };
        let mut release_id = None;
        let mut album = None;
        for rg in rec.releasegroups {
            let rg_title = rg.title.trim().to_string();
            for rel in rg.releases {
                let rid = rel.id.trim();
                if !rid.is_empty() && release_id.is_none() {
                    release_id = Some(rid.to_string());
                    let rt = rel.title.trim();
                    if !rt.is_empty() {
                        album = Some(rt.to_string());
                    } else if !rg_title.is_empty() {
                        album = Some(rg_title.clone());
                    }
                    break;
                }
            }
            if album.is_none() && !rg_title.is_empty() {
                album = Some(rg_title);
            }
            if release_id.is_some() {
                break;
            }
        }
        let mut artist_ids: Vec<String> = Vec::new();
        let mut artist_names: Vec<String> = Vec::new();
        for a in rec.artists {
            let id = a.id.trim();
            if !id.is_empty() && !artist_ids.iter().any(|x| x == id) {
                artist_ids.push(id.to_string());
            }
            let name = a.name.trim();
            if !name.is_empty() && !artist_names.iter().any(|x| x == name) {
                artist_names.push(name.to_string());
            }
        }
        let title = (!rec.title.trim().is_empty()).then(|| rec.title.trim().to_string());
        let artist = (!artist_names.is_empty()).then(|| artist_names.join(", "));
        let cand = AcoustIdMatch {
            acoustid_id: r.id.trim().to_string(),
            recording_id: rec.id.trim().to_string(),
            release_id,
            artist_ids,
            title,
            artist,
            album,
            score: r.score,
        };
        if best.as_ref().is_none_or(|b| cand.score > b.score) {
            best = Some(cand);
        }
    }
    Ok(best)
}

pub fn lookup_acoustid(
    api_key: &str,
    duration_secs: u64,
    fingerprint: &str,
) -> Result<Option<AcoustIdMatch>, String> {
    let agent = build_http_agent(Duration::from_secs(12), ACOUSTID_USER_AGENT);
    let dur_str = duration_secs.to_string();

    for attempt in 0..ACOUSTID_MAX_ATTEMPTS {
        ACOUSTID_RATE_LIMITER.wait();
        let resp = agent.post(ACOUSTID_ENDPOINT).send_form([
            ("client", api_key),
            ("duration", dur_str.as_str()),
            ("fingerprint", fingerprint),
            ("meta", "recordings+releasegroups+releases+compress"),
        ]);
        match resp {
            Ok(mut ok) => {
                let body = ok
                    .body_mut()
                    .read_to_string()
                    .map_err(|e| format!("Failed reading AcoustID response: {e}"))?;
                return parse_acoustid_response(&body);
            }
            Err(ureq::Error::StatusCode(code))
                if matches!(code, 429 | 500 | 502 | 503 | 504)
                    && attempt + 1 < ACOUSTID_MAX_ATTEMPTS =>
            {
                let delay_ms = 600 * (1u64 << attempt);
                tracing::warn!(
                    "AcoustID HTTP {code} on attempt {}/{}; retrying in {delay_ms} ms",
                    attempt + 1,
                    ACOUSTID_MAX_ATTEMPTS
                );
                std::thread::sleep(Duration::from_millis(delay_ms));
            }
            Err(err @ (ureq::Error::Timeout(_) | ureq::Error::ConnectionFailed))
                if attempt + 1 < ACOUSTID_MAX_ATTEMPTS =>
            {
                let delay_ms = 600 * (1u64 << attempt);
                tracing::warn!(
                    "AcoustID transient error ({err}) on attempt {}/{}; retrying in {delay_ms} ms",
                    attempt + 1,
                    ACOUSTID_MAX_ATTEMPTS
                );
                std::thread::sleep(Duration::from_millis(delay_ms));
            }
            Err(e) => return Err(format!("AcoustID lookup failed: {e}")),
        }
    }
    Err("AcoustID lookup failed: exhausted retries".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_fpcalc_json_extracts_duration_and_fingerprint() {
        let (dur, fp) = parse_fpcalc_json(r#"{"duration": 214.7, "fingerprint": "AQADtEmy"}"#)
            .expect("valid fpcalc payload");
        assert_eq!(dur, 215);
        assert_eq!(fp, "AQADtEmy");
        assert!(parse_fpcalc_json(r#"{"duration": 214.0, "fingerprint": ""}"#).is_err());
        assert!(parse_fpcalc_json(r#"{"duration": 0.0, "fingerprint": "abc"}"#).is_err());
    }

    #[test]
    fn parse_acoustid_response_picks_best_match_above_threshold() {
        let json = r#"{
            "status": "ok",
            "results": [
                {
                    "score": 0.52,
                    "recordings": [{"id": "rec-low"}]
                },
                {
                    "id": "aid-best-123",
                    "score": 0.94,
                    "recordings": [{
                        "id": "rec-best",
                        "title": "Foil",
                        "artists": [
                            {"id": "art-1", "name": "Autechre"},
                            {"id": "art-2", "name": "Guest"},
                            {"id": "art-1", "name": "Autechre"}
                        ],
                        "releasegroups": [{
                            "title": "Amber",
                            "releases": [{"id": "rel-best", "title": "Amber"}]
                        }]
                    }]
                }
            ]
        }"#;
        let m = parse_acoustid_response(json)
            .expect("valid acoustid json")
            .expect("match >= 0.80");
        assert_eq!(m.acoustid_id, "aid-best-123");
        assert_eq!(m.recording_id, "rec-best");
        assert_eq!(m.release_id.as_deref(), Some("rel-best"));
        assert_eq!(m.artist_ids, vec!["art-1", "art-2"]);
        assert_eq!(m.title.as_deref(), Some("Foil"));
        assert_eq!(m.artist.as_deref(), Some("Autechre, Guest"));
        assert_eq!(m.album.as_deref(), Some("Amber"));
        assert!((m.score - 0.94).abs() < 1e-6);

        let low_only = r#"{"status": "ok", "results": [{"score": 0.4, "recordings": [{"id": "r"}]}]}"#;
        assert!(parse_acoustid_response(low_only).unwrap().is_none());

        let err_json = r#"{"status": "error", "error": {"message": "invalid API key"}}"#;
        assert!(parse_acoustid_response(err_json).is_err());
    }
}

