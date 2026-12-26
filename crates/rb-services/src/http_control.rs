use crossbeam_channel::Sender;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use tracing::{info, warn};

const REMOTE_HTML: &str = include_str!("http_remote.html");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HttpControlConfig {
    pub enabled: bool,
    pub bind_all_interfaces: bool,
    pub port: u16,
    pub auth_pin: String,
}

impl Default for HttpControlConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            bind_all_interfaces: false,
            port: 8890,
            auth_pin: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RemoteTrackItem {
    pub row: usize,
    pub id: i64,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct RemoteSnapshot {
    pub state: String,
    pub track_id: Option<i64>,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub volume: f32,
    pub muted: bool,
    pub order: String,
    pub auto_dj: bool,
    pub queue: Vec<RemoteTrackItem>,
    pub playlist: Vec<RemoteTrackItem>,
    #[serde(skip)]
    pub art_bytes: Option<(Vec<u8>, &'static str)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RemoteCommand {
    Play,
    Pause,
    Toggle,
    Stop,
    Next,
    Prev,
    SeekMs(u64),
    SetVolume(f32),
    ToggleMute,
    CycleOrder,
    ToggleAutoDj,
    PlayRow(usize),
    QueueAdd(i64),
}

pub struct HttpControlServer {
    stop_flag: Arc<AtomicBool>,
    listen_addr: String,
    pub active_url: String,
    join: Option<JoinHandle<()>>,
}

impl HttpControlServer {
    pub fn start(
        cfg: HttpControlConfig,
        snapshot: Arc<RwLock<RemoteSnapshot>>,
        cmd_tx: Sender<RemoteCommand>,
    ) -> Result<Self, String> {
        let host = if cfg.bind_all_interfaces {
            "0.0.0.0"
        } else {
            "127.0.0.1"
        };
        let port = if cfg.port == 0 { 0 } else { cfg.port.max(1024) };
        let listener = TcpListener::bind((host, port))
            .map_err(|e| format!("Failed binding Web Remote on {host}:{port}: {e}"))?;
        let local_port = listener.local_addr().map(|a| a.port()).unwrap_or(port);
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("Failed setting Web Remote nonblocking: {e}"))?;

        let display_host = if cfg.bind_all_interfaces {
            detect_lan_ip().unwrap_or_else(|| "127.0.0.1".into())
        } else {
            "127.0.0.1".into()
        };
        let active_url = format!("http://{display_host}:{local_port}/");
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_worker = Arc::clone(&stop_flag);
        let pin = cfg.auth_pin.trim().to_string();

        info!("Web Remote server listening on {host}:{local_port} ({active_url})");
        let join = thread::Builder::new()
            .name("rb-http-control".into())
            .spawn(move || {
                while !stop_worker.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _peer)) => {
                            let snap = Arc::clone(&snapshot);
                            let tx = cmd_tx.clone();
                            let pin_ref = pin.clone();
                            thread::spawn(move || {
                                let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                                let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
                                handle_client(stream, &snap, &tx, &pin_ref);
                            });
                        }
                        Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(60));
                        }
                        Err(e) => {
                            warn!("Web Remote accept error: {e}");
                            thread::sleep(Duration::from_millis(120));
                        }
                    }
                }
            })
            .map_err(|e| format!("Failed spawning Web Remote thread: {e}"))?;

        Ok(Self {
            stop_flag,
            listen_addr: format!("{host}:{local_port}"),
            active_url,
            join: Some(join),
        })
    }

    pub fn listen_addr(&self) -> &str {
        &self.listen_addr
    }
}

impl Drop for HttpControlServer {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

pub fn detect_lan_ip() -> Option<String> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    match sock.local_addr().ok()?.ip() {
        IpAddr::V4(v4) if !v4.is_loopback() => Some(v4.to_string()),
        _ => None,
    }
}

fn handle_client(
    mut stream: TcpStream,
    snapshot: &Arc<RwLock<RemoteSnapshot>>,
    cmd_tx: &Sender<RemoteCommand>,
    expected_pin: &str,
) {
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    });
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_path = parts.next().unwrap_or("/");
    let path = raw_path.split('?').next().unwrap_or("/");

    let mut content_len = 0_usize;
    let mut provided_pin = String::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                content_len = v.trim().parse().unwrap_or(0).min(64 * 1024);
            } else if k.eq_ignore_ascii_case("x-kassette-pin") {
                provided_pin = v.trim().to_string();
            }
        }
    }

    let mut body = vec![0_u8; content_len];
    if content_len > 0 && reader.read_exact(&mut body).is_err() {
        write_response(&mut stream, 400, "text/plain", b"Bad Request");
        return;
    }

    if path.starts_with("/api/") && !expected_pin.is_empty() && provided_pin != expected_pin {
        write_response(
            &mut stream,
            401,
            "application/json",
            br#"{"error":"Unauthorized"}"#,
        );
        return;
    }

    match (method, path) {
        ("GET", "/") | ("GET", "/index.html") => {
            write_response(
                &mut stream,
                200,
                "text/html; charset=utf-8",
                REMOTE_HTML.as_bytes(),
            );
        }
        ("GET", "/api/state") => {
            let json = match snapshot.read() {
                Ok(g) => serde_json::to_vec(&*g).unwrap_or_else(|_| b"{}".to_vec()),
                Err(_) => b"{}".to_vec(),
            };
            write_response(&mut stream, 200, "application/json", &json);
        }
        ("GET", "/api/art") => {
            let art = snapshot.read().ok().and_then(|g| g.art_bytes.clone());
            match art {
                Some((bytes, mime)) => write_response(&mut stream, 200, mime, &bytes),
                None => write_response(&mut stream, 204, "text/plain", b""),
            }
        }
        ("POST", "/api/cmd") => match parse_remote_command(&body) {
            Ok(cmd) => {
                let _ = cmd_tx.send(cmd);
                write_response(&mut stream, 200, "application/json", br#"{"ok":true}"#);
            }
            Err(err) => {
                let msg = serde_json::json!({ "error": err }).to_string();
                write_response(&mut stream, 400, "application/json", msg.as_bytes());
            }
        },
        _ => write_response(&mut stream, 404, "text/plain", b"Not Found"),
    }
}

pub fn parse_remote_command(body: &[u8]) -> Result<RemoteCommand, String> {
    #[derive(Deserialize)]
    struct CmdPayload {
        action: String,
        ms: Option<u64>,
        volume: Option<f32>,
        row: Option<usize>,
        track_id: Option<i64>,
    }
    let parsed: CmdPayload =
        serde_json::from_slice(body).map_err(|e| format!("Invalid JSON command: {e}"))?;
    match parsed.action.as_str() {
        "play" => Ok(RemoteCommand::Play),
        "pause" => Ok(RemoteCommand::Pause),
        "toggle" => Ok(RemoteCommand::Toggle),
        "stop" => Ok(RemoteCommand::Stop),
        "next" => Ok(RemoteCommand::Next),
        "prev" => Ok(RemoteCommand::Prev),
        "seek_ms" => Ok(RemoteCommand::SeekMs(
            parsed.ms.ok_or("Missing ms field")?,
        )),
        "set_volume" => Ok(RemoteCommand::SetVolume(
            parsed
                .volume
                .ok_or("Missing volume field")?
                .clamp(0.0, 1.0),
        )),
        "mute" => Ok(RemoteCommand::ToggleMute),
        "cycle_order" => Ok(RemoteCommand::CycleOrder),
        "toggle_auto_dj" => Ok(RemoteCommand::ToggleAutoDj),
        "play_row" => Ok(RemoteCommand::PlayRow(
            parsed.row.ok_or("Missing row field")?,
        )),
        "queue_add" => Ok(RemoteCommand::QueueAdd(
            parsed.track_id.ok_or("Missing track_id field")?,
        )),
        other => Err(format!("Unknown remote action: {other}")),
    }
}

fn write_response(stream: &mut TcpStream, status: u16, content_type: &str, body: &[u8]) {
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        _ => "Error",
    };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_remote_commands_and_roundtrips_localhost_http_server() {
        assert_eq!(
            parse_remote_command(br#"{"action":"seek_ms","ms":42500}"#).unwrap(),
            RemoteCommand::SeekMs(42_500)
        );
        assert!(parse_remote_command(br#"{"action":"unknown"}"#).is_err());

        let snap = Arc::new(RwLock::new(RemoteSnapshot {
            state: "Playing".into(),
            track_id: Some(7),
            title: "Test Track".into(),
            artist: "Test Artist".into(),
            ..Default::default()
        }));
        let (tx, rx) = crossbeam_channel::unbounded();
        let cfg = HttpControlConfig {
            enabled: true,
            bind_all_interfaces: false,
            port: 0,
            auth_pin: "1234".into(),
        };
        // Passing port=0 gets clamped to 1024, wait: use high ephemeral port range safely:
        let srv = HttpControlServer::start(
            HttpControlConfig { port: 18891, ..cfg },
            Arc::clone(&snap),
            tx,
        )
        .unwrap();

        let addr = srv.listen_addr().to_string();
        let unauth_resp = {
            let mut s = TcpStream::connect(&addr).unwrap();
            s.write_all(b"GET /api/state HTTP/1.1\r\nHost: localhost\r\n\r\n")
                .unwrap();
            let mut buf = String::new();
            s.read_to_string(&mut buf).unwrap();
            buf
        };
        assert!(unauth_resp.starts_with("HTTP/1.1 401"));

        let post_resp = {
            let mut s = TcpStream::connect(&addr).unwrap();
            let payload = br#"{"action":"toggle"}"#;
            let req = format!(
                "POST /api/cmd HTTP/1.1\r\nHost: localhost\r\nX-Kassette-Pin: 1234\r\nContent-Length: {}\r\n\r\n",
                payload.len()
            );
            s.write_all(req.as_bytes()).unwrap();
            s.write_all(payload).unwrap();
            let mut buf = String::new();
            s.read_to_string(&mut buf).unwrap();
            buf
        };
        assert!(post_resp.starts_with("HTTP/1.1 200"));
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap(), RemoteCommand::Toggle);
    }
}
