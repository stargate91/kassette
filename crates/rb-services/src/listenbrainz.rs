use crate::http::build_http_agent;
use crate::scrobble::ScrobblePayload;
use rb_library::PendingScrobble;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::time::Duration;
use thiserror::Error;

const DEFAULT_LB_ENDPOINT: &str = "https://api.listenbrainz.org";
const LB_USER_AGENT: &str = "Kassette/0.1 (ListenBrainz Scrobbler)";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListenBrainzConfig {
    pub enabled: bool,
    pub user_token: String,
    pub endpoint_url: String,
    pub send_now_playing: bool,
    pub scrobble_radio: bool,
    pub threshold_pct: u8,
}

impl Default for ListenBrainzConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            user_token: String::new(),
            endpoint_url: DEFAULT_LB_ENDPOINT.to_string(),
            send_now_playing: true,
            scrobble_radio: false,
            threshold_pct: 50,
        }
    }
}

impl ListenBrainzConfig {
    pub fn has_token(&self) -> bool {
        !self.user_token.trim().is_empty()
    }

    pub fn base_url(&self) -> &str {
        let t = self.endpoint_url.trim().trim_end_matches('/');
        if t.is_empty() { DEFAULT_LB_ENDPOINT } else { t }
    }
}

#[derive(Debug, Error)]
pub enum ListenBrainzError {
    #[error("ListenBrainz token rejected or unauthorized: {0}")]
    AuthInvalid(String),
    #[error("ListenBrainz API error: {0}")]
    Api(String),
    #[error("Network/HTTP error: {0}")]
    Network(String),
}

pub fn build_playing_now_json(payload: &ScrobblePayload) -> serde_json::Value {
    let mut additional = serde_json::Map::new();
    if let Some(tn) = payload.track_number {
        additional.insert("tracknumber".into(), json!(tn));
    }
    if let Some(dur) = payload.duration_secs {
        additional.insert("duration_ms".into(), json!(dur as u64 * 1000));
    }
    if let Some(ref mbid) = payload.mbid {
        additional.insert("recording_mbid".into(), json!(mbid));
    }
    additional.insert("media_player".into(), json!("Kassette"));

    let mut meta = serde_json::Map::new();
    meta.insert("artist_name".into(), json!(payload.artist));
    meta.insert("track_name".into(), json!(payload.track));
    if let Some(ref alb) = payload.album {
        meta.insert("release_name".into(), json!(alb));
    }
    meta.insert("additional_info".into(), serde_json::Value::Object(additional));

    json!({
        "listen_type": "playing_now",
        "payload": [
            { "track_metadata": serde_json::Value::Object(meta) }
        ]
    })
}

pub fn build_import_batch_json(items: &[PendingScrobble]) -> serde_json::Value {
    let payload: Vec<serde_json::Value> = items
        .iter()
        .map(|item| {
            let mut additional = serde_json::Map::new();
            if let Some(tn) = item.track_number {
                additional.insert("tracknumber".into(), json!(tn));
            }
            if let Some(dur) = item.duration_secs {
                additional.insert("duration_ms".into(), json!(dur as u64 * 1000));
            }
            if let Some(ref mbid) = item.mbid {
                additional.insert("recording_mbid".into(), json!(mbid));
            }
            additional.insert("media_player".into(), json!("Kassette"));

            let mut meta = serde_json::Map::new();
            meta.insert("artist_name".into(), json!(item.artist));
            meta.insert("track_name".into(), json!(item.track));
            if let Some(ref alb) = item.album {
                meta.insert("release_name".into(), json!(alb));
            }
            meta.insert("additional_info".into(), serde_json::Value::Object(additional));

            json!({
                "listened_at": item.timestamp_unix,
                "track_metadata": serde_json::Value::Object(meta)
            })
        })
        .collect();

    json!({
        "listen_type": "import",
        "payload": payload
    })
}

pub fn validate_token(cfg: &ListenBrainzConfig) -> Result<String, ListenBrainzError> {
    if !cfg.has_token() {
        return Err(ListenBrainzError::AuthInvalid(
            "ListenBrainz user token is empty".into(),
        ));
    }
    let agent = build_http_agent(Duration::from_secs(10), LB_USER_AGENT);
    let url = format!("{}/1/validate-token", cfg.base_url());
    let mut resp = agent
        .get(&url)
        .header("Authorization", &format!("Token {}", cfg.user_token.trim()))
        .call()
        .map_err(|e| match e {
            ureq::Error::StatusCode(401 | 403) => {
                ListenBrainzError::AuthInvalid("Invalid ListenBrainz token".into())
            }
            other => ListenBrainzError::Network(other.to_string()),
        })?;
    let body = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| ListenBrainzError::Network(e.to_string()))?;

    #[derive(Deserialize)]
    struct ValidateResp {
        #[serde(default)]
        valid: bool,
        #[serde(default)]
        user_name: Option<String>,
    }
    let parsed: ValidateResp =
        serde_json::from_str(&body).map_err(|e| ListenBrainzError::Api(e.to_string()))?;
    if !parsed.valid {
        return Err(ListenBrainzError::AuthInvalid(
            "Token reported invalid by ListenBrainz".into(),
        ));
    }
    Ok(parsed.user_name.unwrap_or_else(|| "Authenticated".into()))
}

fn post_submit_listens(
    cfg: &ListenBrainzConfig,
    body_json: &serde_json::Value,
) -> Result<(), ListenBrainzError> {
    if !cfg.has_token() {
        return Err(ListenBrainzError::AuthInvalid(
            "ListenBrainz user token missing".into(),
        ));
    }
    let agent = build_http_agent(Duration::from_secs(12), LB_USER_AGENT);
    let url = format!("{}/1/submit-listens", cfg.base_url());
    let body_str = body_json.to_string();
    agent
        .post(&url)
        .header("Authorization", &format!("Token {}", cfg.user_token.trim()))
        .header("Content-Type", "application/json")
        .send(body_str)
        .map_err(|e| match e {
            ureq::Error::StatusCode(401 | 403) => {
                ListenBrainzError::AuthInvalid("Invalid ListenBrainz token".into())
            }
            ureq::Error::StatusCode(code) => ListenBrainzError::Api(format!("HTTP {code}")),
            other => ListenBrainzError::Network(other.to_string()),
        })?;
    Ok(())
}

pub fn submit_playing_now(
    cfg: &ListenBrainzConfig,
    payload: &ScrobblePayload,
) -> Result<(), ListenBrainzError> {
    let body = build_playing_now_json(payload);
    post_submit_listens(cfg, &body)
}

pub fn submit_listens_batch(
    cfg: &ListenBrainzConfig,
    batch: &[PendingScrobble],
) -> Result<(), ListenBrainzError> {
    if batch.is_empty() {
        return Ok(());
    }
    let body = build_import_batch_json(batch);
    post_submit_listens(cfg, &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_valid_playing_now_and_import_payloads() {
        let np = ScrobblePayload {
            artist: "Boards of Canada".into(),
            track: "Roygbiv".into(),
            album: Some("Music Has the Right to Children".into()),
            track_number: Some(4),
            duration_secs: Some(151),
            mbid: Some("mbid-123".into()),
        };
        let v = build_playing_now_json(&np);
        assert_eq!(v["listen_type"], "playing_now");
        assert_eq!(v["payload"][0]["track_metadata"]["artist_name"], "Boards of Canada");
        assert_eq!(
            v["payload"][0]["track_metadata"]["additional_info"]["duration_ms"],
            151_000
        );

        let batch = build_import_batch_json(&[PendingScrobble {
            id: 1,
            artist: np.artist,
            track: np.track,
            album: np.album,
            track_number: np.track_number,
            duration_secs: np.duration_secs,
            mbid: np.mbid,
            timestamp_unix: 1_700_000_000,
            attempts: 0,
            last_error: None,
            last_attempt_unix: None,
        }]);
        assert_eq!(batch["listen_type"], "import");
        assert_eq!(batch["payload"][0]["listened_at"], 1_700_000_000);
        assert_eq!(
            batch["payload"][0]["track_metadata"]["additional_info"]["recording_mbid"],
            "mbid-123"
        );
    }
}

