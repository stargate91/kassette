use crate::ytdlp::{extract_youtube_video_id, is_youtube_url};
use rb_core::{PlaybackState, Track};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::io::{Read, Write};
use std::time::{SystemTime, UNIX_EPOCH};

const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;
const LEGACY_PLACEHOLDER_CLIENT_ID: &str = "1316000000000000000";
const COMPILE_TIME_CLIENT_ID: Option<&str> = option_env!("SONDE_DISCORD_CLIENT_ID");
const COMPILE_TIME_IMGBB_API_KEY: Option<&str> = option_env!("SONDE_IMGBB_API_KEY");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DiscordRpcConfig {
    pub enabled: bool,
    pub client_id: String,
    pub imgbb_api_key: String,
    pub show_youtube: bool,
    pub show_timestamps: bool,
}

impl Default for DiscordRpcConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            client_id: String::new(),
            imgbb_api_key: String::new(),
            show_youtube: true,
            show_timestamps: true,
        }
    }
}

impl DiscordRpcConfig {
    pub fn has_compile_time_client_id() -> bool {
        COMPILE_TIME_CLIENT_ID.is_some_and(|s| !s.trim().is_empty())
    }

    pub fn has_compile_time_imgbb_api_key() -> bool {
        COMPILE_TIME_IMGBB_API_KEY.is_some_and(|s| !s.trim().is_empty())
    }

    pub fn effective_imgbb_api_key(&self) -> &str {
        if let Some(built_in) = COMPILE_TIME_IMGBB_API_KEY
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return built_in;
        }
        self.imgbb_api_key.trim()
    }

    pub fn effective_client_id(&self) -> &str {
        if let Some(built_in) = COMPILE_TIME_CLIENT_ID
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return built_in;
        }
        let t = self.client_id.trim();
        if t == LEGACY_PLACEHOLDER_CLIENT_ID {
            ""
        } else {
            t
        }
    }

    pub fn validated_client_id(&self) -> Result<&str, String> {
        let t = self.effective_client_id();
        if t.is_empty() || !t.chars().all(|c| c.is_ascii_digit()) {
            return Err("Configure a valid Discord Application Client ID first".to_string());
        }
        Ok(t)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscordActivity {
    pub details: String,
    pub state: String,
    pub large_text: Option<String>,
    pub large_image: Option<String>,
    pub start_unix: Option<i64>,
    pub end_unix: Option<i64>,
}

fn now_unix_i64() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn extract_year(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    if t.len() >= 4 && t.as_bytes()[..4].iter().all(u8::is_ascii_digit) {
        return Some(t[..4].to_string());
    }
    Some(t.to_string())
}

pub fn activity_from_track(
    track: &Track,
    position_ms: u64,
    playback_state: PlaybackState,
    cfg: &DiscordRpcConfig,
) -> Option<DiscordActivity> {
    if !cfg.enabled || playback_state == PlaybackState::Stopped {
        return None;
    }
    let path_str = track.path.to_string_lossy();
    let is_yt = is_youtube_url(&path_str);
    if is_yt && !cfg.show_youtube {
        return None;
    }

    let title = rb_titlefmt::resolve_field("title", track).text;
    let artist = rb_titlefmt::resolve_field("artist", track).text;
    let album = rb_titlefmt::resolve_field("album", track).text;
    let year = extract_year(&rb_titlefmt::resolve_field("date", track).text);

    let track_title = if title.is_empty() {
        track
            .path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Sonde".into())
    } else {
        title
    };
    let details = if artist.is_empty() {
        track_title
    } else {
        format!("{artist} - {track_title}")
    };
    let state = if playback_state == PlaybackState::Paused {
        if !album.is_empty() {
            format!("{album} (Paused)")
        } else if is_yt {
            "YouTube (Paused)".into()
        } else {
            "Paused".into()
        }
    } else if !album.is_empty() {
        album
    } else if is_yt {
        "YouTube".into()
    } else {
        "Sonde".into()
    };

    let large_text = if let Some(y) = year {
        Some(y)
    } else if is_yt {
        Some("YouTube in Sonde".into())
    } else {
        None
    };

    let large_image = is_yt
        .then(|| extract_youtube_video_id(&path_str))
        .flatten()
        .map(|vid| format!("https://i.ytimg.com/vi/{vid}/hqdefault.jpg"));

    let (start_unix, end_unix) = if cfg.show_timestamps && playback_state == PlaybackState::Playing {
        let now = now_unix_i64();
        let dur_ms = track.effective_duration_ms();
        let start = now.saturating_sub((position_ms / 1000) as i64);
        let end = (dur_ms > position_ms).then(|| start + (dur_ms / 1000) as i64);
        (Some(start), end)
    } else {
        (None, None)
    };

    Some(DiscordActivity {
        details,
        state,
        large_text,
        large_image,
        start_unix,
        end_unix,
    })
}

pub fn encode_ipc_frame(opcode: u32, payload_json: &str) -> Vec<u8> {
    let bytes = payload_json.as_bytes();
    let mut buf = Vec::with_capacity(8 + bytes.len());
    buf.extend_from_slice(&opcode.to_le_bytes());
    buf.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    buf.extend_from_slice(bytes);
    buf
}

pub fn decode_ipc_frame(reader: &mut impl Read) -> Result<(u32, String), String> {
    let mut hdr = [0_u8; 8];
    reader
        .read_exact(&mut hdr)
        .map_err(|e| format!("Discord IPC read header failed: {e}"))?;
    let op = u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
    let len = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as usize;
    if len > 1_048_576 {
        return Err(format!("Discord IPC frame too large: {len}"));
    }
    let mut data = vec![0_u8; len];
    reader
        .read_exact(&mut data)
        .map_err(|e| format!("Discord IPC read body failed: {e}"))?;
    let text = String::from_utf8(data).map_err(|e| format!("Discord IPC UTF-8 error: {e}"))?;
    Ok((op, text))
}

#[cfg(target_os = "windows")]
type PipeStream = std::fs::File;
#[cfg(not(target_os = "windows"))]
type PipeStream = std::os::unix::net::UnixStream;

pub struct DiscordIpcClient {
    stream: Option<PipeStream>,
    nonce: u64,
}

impl Default for DiscordIpcClient {
    fn default() -> Self {
        Self::new()
    }
}

impl DiscordIpcClient {
    pub fn new() -> Self {
        Self {
            stream: None,
            nonce: 1,
        }
    }

    pub fn is_connected(&self) -> bool {
        self.stream.is_some()
    }

    pub fn disconnect(&mut self) {
        self.stream = None;
    }

    fn next_nonce(&mut self) -> String {
        let n = self.nonce;
        self.nonce = self.nonce.wrapping_add(1);
        format!("sonde-{n}")
    }

    pub fn connect(&mut self, client_id: &str) -> Result<(), String> {
        let clean_id = client_id.trim();
        if clean_id.is_empty()
            || clean_id == LEGACY_PLACEHOLDER_CLIENT_ID
            || !clean_id.chars().all(|c| c.is_ascii_digit())
        {
            return Err("Discord RPC requires a configured numeric Application Client ID".into());
        }
        self.stream = None;
        let mut pipe = open_discord_pipe()?;
        let hs = json!({
            "v": 1,
            "client_id": clean_id
        })
        .to_string();
        pipe.write_all(&encode_ipc_frame(OP_HANDSHAKE, &hs))
            .map_err(|e| format!("Discord handshake write failed: {e}"))?;
        let (op, reply) = decode_ipc_frame(&mut pipe)?;
        if op == OP_CLOSE {
            tracing::warn!("Discord RPC closed handshake (op={op}): {reply}");
            return Err(format!("Discord closed IPC handshake: {reply}"));
        }
        let v: serde_json::Value = serde_json::from_str(&reply)
            .map_err(|e| format!("Invalid Discord handshake reply JSON: {e}"))?;
        if v.get("evt").and_then(|e| e.as_str()) == Some("ERROR") {
            let msg = v
                .get("data")
                .and_then(|d| d.get("message"))
                .and_then(|m| m.as_str())
                .unwrap_or(&reply);
            tracing::warn!("Discord RPC handshake returned error: {msg}");
            return Err(format!("Discord handshake error: {msg}"));
        }
        let cmd = v.get("cmd").and_then(|c| c.as_str());
        let evt = v.get("evt").and_then(|e| e.as_str());
        if cmd != Some("DISPATCH") || evt != Some("READY") {
            return Err(format!(
                "Discord IPC handshake did not return DISPATCH/READY (got cmd={cmd:?}, evt={evt:?})"
            ));
        }
        tracing::debug!("Discord RPC IPC connected (client_id={clean_id}, reply_op={op})");
        self.stream = Some(pipe);
        Ok(())
    }

    pub fn set_activity(
        &mut self,
        client_id: &str,
        act: Option<&DiscordActivity>,
    ) -> Result<(), String> {
        if self.stream.is_none() {
            self.connect(client_id)?;
        }
        let pid = std::process::id();
        let nonce = self.next_nonce();
        let activity_val = match act {
            Some(a) => {
                let mut obj = serde_json::Map::new();
                obj.insert("type".into(), json!(2)); // 2 = Listening
                obj.insert("status_display_type".into(), json!(2)); // 2 = Details ("Artist - Title")
                obj.insert("details".into(), json!(a.details));
                obj.insert("state".into(), json!(a.state));
                let mut assets = serde_json::Map::new();
                if let Some(ref img) = a.large_image {
                    assets.insert("large_image".into(), json!(img));
                }
                if let Some(ref txt) = a.large_text {
                    assets.insert("large_text".into(), json!(txt));
                }
                if !assets.is_empty() {
                    obj.insert("assets".into(), serde_json::Value::Object(assets));
                }
                if a.start_unix.is_some() || a.end_unix.is_some() {
                    let mut ts = serde_json::Map::new();
                    if let Some(s) = a.start_unix {
                        ts.insert("start".into(), json!(s));
                    }
                    if let Some(e) = a.end_unix {
                        ts.insert("end".into(), json!(e));
                    }
                    obj.insert("timestamps".into(), serde_json::Value::Object(ts));
                }
                serde_json::Value::Object(obj)
            }
            None => serde_json::Value::Null,
        };
        let cmd = json!({
            "cmd": "SET_ACTIVITY",
            "args": {
                "pid": pid,
                "activity": activity_val
            },
            "nonce": nonce
        })
        .to_string();

        let send_res = if let Some(ref mut pipe) = self.stream {
            pipe.write_all(&encode_ipc_frame(OP_FRAME, &cmd))
                .and_then(|()| pipe.flush())
                .map_err(|e| format!("Discord pipe write failed: {e}"))
        } else {
            Err("Not connected".into())
        };
        if let Err(err) = send_res {
            self.stream = None;
            return Err(err);
        }
        Ok(())
    }
}

#[cfg(target_os = "windows")]
fn open_discord_pipe() -> Result<PipeStream, String> {
    let mut last_other_err: Option<String> = None;
    for idx in 0..10 {
        let path = format!(r"\\.\pipe\discord-ipc-{idx}");
        match std::fs::OpenOptions::new().read(true).write(true).open(&path) {
            Ok(file) => return Ok(file),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                tracing::debug!("Discord IPC pipe '{path}' open error: {e}");
                last_other_err = Some(format!("{path}: {e}"));
            }
        }
    }
    if let Some(err) = last_other_err {
        return Err(format!("Discord desktop client IPC pipe unavailable ({err})"));
    }
    Err("Discord desktop client IPC pipe not found".into())
}

#[cfg(not(target_os = "windows"))]
fn open_discord_pipe() -> Result<PipeStream, String> {
    let mut dirs = Vec::new();
    for var in ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"] {
        if let Ok(val) = std::env::var(var)
            && !val.is_empty()
        {
            dirs.push(val);
        }
    }
    dirs.push("/tmp".into());
    let mut last_other_err: Option<String> = None;
    for dir in dirs {
        for idx in 0..10 {
            let path = format!("{dir}/discord-ipc-{idx}");
            match std::os::unix::net::UnixStream::connect(&path) {
                Ok(stream) => return Ok(stream),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    tracing::debug!("Discord IPC socket '{path}' connect error: {e}");
                    last_other_err = Some(format!("{path}: {e}"));
                }
            }
        }
    }
    if let Some(err) = last_other_err {
        return Err(format!("Discord desktop client UNIX socket unavailable ({err})"));
    }
    Err("Discord desktop client UNIX socket not found".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap, TrackId};
    use std::io::Cursor;
    use std::path::PathBuf;

    #[test]
    fn roundtrips_ipc_frame_encoding() {
        let json = r#"{"cmd":"SET_ACTIVITY"}"#;
        let encoded = encode_ipc_frame(OP_FRAME, json);
        let (op, decoded) = decode_ipc_frame(&mut Cursor::new(encoded)).unwrap();
        assert_eq!(op, OP_FRAME);
        assert_eq!(decoded, json);
    }

    #[test]
    fn formats_youtube_and_local_discord_activity() {
        let mut tags = TagMap::new();
        tags.set_single("ARTIST", "Venetian Snares");
        tags.set_single("TITLE", "Hajnal");
        let yt_track = Track {
            id: TrackId(1),
            path: PathBuf::from("https://www.youtube.com/watch?v=qDvdxlJsRKQ"),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 0,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties {
                duration_ms: 420_000,
                ..Default::default()
            },
            replay_gain: ReplayGainInfo::default(),
            tags,
            rating: None,
            play_count: 0,
            in_library: true,
        };
        let cfg = DiscordRpcConfig {
            enabled: true,
            ..Default::default()
        };
        let act = activity_from_track(&yt_track, 15_000, PlaybackState::Playing, &cfg).unwrap();
        assert_eq!(act.details, "Venetian Snares - Hajnal");
        assert_eq!(act.state, "YouTube");
        assert_eq!(
            act.large_image.as_deref(),
            Some("https://i.ytimg.com/vi/qDvdxlJsRKQ/hqdefault.jpg")
        );
        assert!(act.end_unix.is_some());

        let mut local_tags = TagMap::new();
        local_tags.set_single("ARTIST", "Ay Yola");
        local_tags.set_single("TITLE", "Ay, Bylbylym");
        local_tags.set_single("ALBUM", "Ural Batyr");
        local_tags.set_single("DATE", "2025-03-14");
        let local_track = Track {
            id: TrackId(2),
            path: PathBuf::from("C:/Music/ay_bylbylym.flac"),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 0,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties {
                duration_ms: 222_000,
                ..Default::default()
            },
            replay_gain: ReplayGainInfo::default(),
            tags: local_tags,
            rating: None,
            play_count: 0,
            in_library: true,
        };
        let local_act =
            activity_from_track(&local_track, 24_000, PlaybackState::Playing, &cfg).unwrap();
        assert_eq!(local_act.details, "Ay Yola - Ay, Bylbylym");
        assert_eq!(local_act.state, "Ural Batyr");
        assert_eq!(local_act.large_text.as_deref(), Some("2025"));

        let paused_act =
            activity_from_track(&local_track, 24_000, PlaybackState::Paused, &cfg).unwrap();
        assert_eq!(paused_act.details, "Ay Yola - Ay, Bylbylym");
        assert_eq!(paused_act.state, "Ural Batyr (Paused)");
        assert!(paused_act.start_unix.is_none());
    }

    #[test]
    fn client_id_validation_handles_compile_time_and_legacy_placeholder() {
        let legacy = DiscordRpcConfig {
            enabled: true,
            client_id: LEGACY_PLACEHOLDER_CLIENT_ID.into(),
            ..Default::default()
        };
        assert_ne!(legacy.effective_client_id(), LEGACY_PLACEHOLDER_CLIENT_ID);
        if DiscordRpcConfig::has_compile_time_client_id() {
            assert!(!legacy.effective_client_id().is_empty());
            assert!(legacy.validated_client_id().is_ok());
        } else {
            assert_eq!(legacy.effective_client_id(), "");
            assert!(legacy.validated_client_id().is_err());

            let custom = DiscordRpcConfig {
                enabled: true,
                client_id: " 999888777666555444 ".into(),
                ..Default::default()
            };
            assert_eq!(custom.validated_client_id().unwrap(), "999888777666555444");
        }
    }

    #[test]
    fn imgbb_api_key_trims_and_deserializes_with_default() {
        let legacy_json = r#"{"enabled":true,"client_id":"123"}"#;
        let parsed: DiscordRpcConfig = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(parsed.imgbb_api_key, "");
        if !DiscordRpcConfig::has_compile_time_imgbb_api_key() {
            assert_eq!(parsed.effective_imgbb_api_key(), "");
            let with_key = DiscordRpcConfig {
                imgbb_api_key: "  my_imgbb_key  ".into(),
                ..Default::default()
            };
            assert_eq!(with_key.effective_imgbb_api_key(), "my_imgbb_key");
        }
    }
}

