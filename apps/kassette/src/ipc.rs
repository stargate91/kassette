use eframe::egui;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing::{debug, warn};

const IPC_MAGIC: &str = "KASSETTE_IPC_V1";
const IPC_ACK: &[u8] = b"KASSETTE_OK\n";

pub struct IpcGuard {
    port_file: PathBuf,
    port: u16,
    stop: Arc<AtomicBool>,
}

impl Drop for IpcGuard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        match std::fs::read_to_string(&self.port_file) {
            Ok(contents) if contents.trim() == self.port.to_string() => {
                if let Err(e) = std::fs::remove_file(&self.port_file) {
                    warn!(
                        "Failed to remove IPC port file {}: {e}",
                        self.port_file.display()
                    );
                }
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => debug!(
                "Failed reading IPC port file {} during cleanup: {e}",
                self.port_file.display()
            ),
        }
        let addr = SocketAddr::from(([127, 0, 0, 1], self.port));
        let _ = TcpStream::connect_timeout(&addr, Duration::from_millis(100));
    }
}

fn escape_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '%' => out.push_str("%25"),
            '\n' => out.push_str("%0A"),
            '\r' => out.push_str("%0D"),
            _ => out.push(ch),
        }
    }
    out
}

fn unescape_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            match &bytes[i + 1..i + 3] {
                b"25" => {
                    out.push('%');
                    i += 3;
                    continue;
                }
                b"0A" | b"0a" => {
                    out.push('\n');
                    i += 3;
                    continue;
                }
                b"0D" | b"0d" => {
                    out.push('\r');
                    i += 3;
                    continue;
                }
                _ => {}
            }
        }
        let ch_str = &raw[i..];
        if let Some(ch) = ch_str.chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

pub fn encode_ipc_payload(paths: &[PathBuf]) -> String {
    let mut out = String::from(IPC_MAGIC);
    out.push('\n');
    for p in paths {
        out.push_str(&escape_component(&p.to_string_lossy()));
        out.push('\n');
    }
    out.push('\n');
    out
}

#[cfg(test)]
pub fn decode_ipc_payload(payload: &str) -> Option<Vec<PathBuf>> {
    let mut lines = payload.lines();
    if lines.next()?.trim() != IPC_MAGIC {
        return None;
    }
    let mut paths = Vec::new();
    for line in lines {
        let trimmed = line.trim_end_matches('\r');
        if trimmed.is_empty() {
            break;
        }
        paths.push(PathBuf::from(unescape_component(trimmed)));
    }
    Some(paths)
}

pub fn try_send_to_existing_instance(port_file: &Path, paths: &[PathBuf]) -> bool {
    let raw_port = match std::fs::read_to_string(port_file) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return false,
        Err(e) => {
            warn!("Failed to read IPC port file {}: {e}", port_file.display());
            return false;
        }
    };
    let port = match raw_port.trim().parse::<u16>() {
        Ok(p) => p,
        Err(e) => {
            warn!(
                "Invalid IPC port in {} ({:?}): {e}; removing stale file",
                port_file.display(),
                raw_port.trim()
            );
            if let Err(rm_err) = std::fs::remove_file(port_file) {
                warn!("Failed to remove stale IPC port file {}: {rm_err}", port_file.display());
            }
            return false;
        }
    };

    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = match TcpStream::connect_timeout(&addr, Duration::from_millis(250)) {
        Ok(s) => s,
        Err(e) => {
            debug!("Existing IPC instance at {addr} unreachable ({e}); removing stale port file");
            if let Err(rm_err) = std::fs::remove_file(port_file) {
                warn!("Failed to remove stale IPC port file {}: {rm_err}", port_file.display());
            }
            return false;
        }
    };
    if let Err(e) = stream.set_read_timeout(Some(Duration::from_millis(500))) {
        debug!("IPC set_read_timeout failed: {e}");
    }
    if let Err(e) = stream.set_write_timeout(Some(Duration::from_millis(500))) {
        debug!("IPC set_write_timeout failed: {e}");
    }

    let payload = encode_ipc_payload(paths);
    if let Err(e) = stream.write_all(payload.as_bytes()).and_then(|()| stream.flush()) {
        warn!("Failed writing IPC payload to existing instance: {e}");
        if matches!(
            e.kind(),
            std::io::ErrorKind::BrokenPipe
                | std::io::ErrorKind::ConnectionReset
                | std::io::ErrorKind::ConnectionAborted
                | std::io::ErrorKind::TimedOut
        ) && let Err(rm_err) = std::fs::remove_file(port_file)
        {
            warn!("Failed to remove stale IPC port file {}: {rm_err}", port_file.display());
        }
        return false;
    }

    let mut ack_buf = [0_u8; 32];
    match stream.read(&mut ack_buf) {
        Ok(n) if &ack_buf[..n] == IPC_ACK => true,
        Ok(n) => {
            warn!(
                "Unexpected IPC ack ({} bytes) from existing instance; removing stale port file",
                n
            );
            if let Err(rm_err) = std::fs::remove_file(port_file) {
                warn!("Failed to remove stale IPC port file {}: {rm_err}", port_file.display());
            }
            false
        }
        Err(e) => {
            warn!("Failed reading IPC ack from existing instance: {e}");
            if let Err(rm_err) = std::fs::remove_file(port_file) {
                warn!("Failed to remove stale IPC port file {}: {rm_err}", port_file.display());
            }
            false
        }
    }
}

fn handle_client(
    mut stream: TcpStream,
    tx: &Sender<Vec<PathBuf>>,
    wake: &Arc<Mutex<Option<egui::Context>>>,
) {
    if let Err(e) = stream.set_read_timeout(Some(Duration::from_millis(500))) {
        debug!("Failed to set IPC client read timeout: {e}");
    }
    if let Err(e) = stream.set_write_timeout(Some(Duration::from_millis(500))) {
        debug!("Failed to set IPC client write timeout: {e}");
    }
    let mut reader = BufReader::new(&stream);
    let mut first = String::new();
    if let Err(e) = reader.read_line(&mut first) {
        debug!("IPC client read failed: {e}");
        return;
    }
    if first.trim() != IPC_MAGIC {
        debug!("Ignoring non-Kassette IPC handshake");
        return;
    }
    let mut paths = Vec::new();
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
                if trimmed.is_empty() {
                    break;
                }
                paths.push(PathBuf::from(unescape_component(trimmed)));
            }
            Err(e) => {
                warn!("IPC client payload read failed (discarding partial paths): {e}");
                return;
            }
        }
    }
    if let Err(e) = tx.send(paths) {
        warn!("Failed to deliver IPC startup paths to UI thread: {e}");
        return;
    }
    let ctx_opt = match wake.lock() {
        Ok(guard) => guard.clone(),
        Err(e) => {
            warn!("IPC wake mutex poisoned: {e}");
            e.into_inner().clone()
        }
    };
    if let Some(ctx) = ctx_opt {
        ctx.request_repaint();
    }
    if let Err(e) = stream.write_all(IPC_ACK).and_then(|()| stream.flush()) {
        warn!("Failed to send IPC ack: {e}");
    }
}

pub fn start_ipc_listener(
    port_file: PathBuf,
    wake: Arc<Mutex<Option<egui::Context>>>,
) -> Option<(IpcGuard, Receiver<Vec<PathBuf>>)> {
    let listener = match TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))) {
        Ok(l) => l,
        Err(e) => {
            warn!("Failed to bind single-instance IPC listener: {e}");
            return None;
        }
    };
    let port = match listener.local_addr() {
        Ok(addr) => addr.port(),
        Err(e) => {
            warn!("Failed to inspect IPC listener address: {e}");
            return None;
        }
    };
    if let Some(parent) = port_file.parent()
        && let Err(e) = std::fs::create_dir_all(parent)
    {
        warn!(
            "Failed to create IPC directory {}: {e}",
            parent.display()
        );
        return None;
    }
    if let Err(e) = std::fs::write(&port_file, port.to_string()) {
        warn!(
            "Failed to write IPC port file {}: {e}",
            port_file.display()
        );
        return None;
    }

    let stop = Arc::new(AtomicBool::new(false));
    let stop_clone = Arc::clone(&stop);
    let (tx, rx) = channel();
    debug!("Single-instance IPC listening on 127.0.0.1:{port}");

    if let Err(e) = std::thread::Builder::new()
        .name("kassette-ipc".into())
        .spawn(move || {
            for stream in listener.incoming() {
                if stop_clone.load(Ordering::Relaxed) {
                    break;
                }
                match stream {
                    Ok(s) => handle_client(s, &tx, &wake),
                    Err(e) => warn!("IPC listener accept error: {e}"),
                }
            }
        })
    {
        warn!("Failed to spawn IPC listener thread: {e}");
        if let Err(rm_err) = std::fs::remove_file(&port_file) {
            warn!(
                "Failed to clean up IPC port file {} after spawn failure: {rm_err}",
                port_file.display()
            );
        }
        return None;
    }

    Some((
        IpcGuard {
            port_file,
            port,
            stop,
        },
        rx,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipc_payload_round_trip_escapes_percent_and_newlines() {
        let paths = vec![
            PathBuf::from(r"C:\Music\100% Pure\Track 01.flac"),
            PathBuf::from("line\nbreak.mp3"),
        ];
        let encoded = encode_ipc_payload(&paths);
        let decoded = decode_ipc_payload(&encoded).unwrap();
        assert_eq!(decoded, paths);
    }

    #[test]
    fn ipc_loopback_transfers_paths_and_acknowledges() {
        let dir = std::env::temp_dir().join(format!(
            "kassette_ipc_test_{}",
            std::process::id()
        ));
        let port_file = dir.join("instance.port");
        let wake = Arc::new(Mutex::new(None));
        let (guard, rx) = start_ipc_listener(port_file.clone(), wake).expect("listener");

        let sent = vec![PathBuf::from(r"C:\Audio\Album\01.flac")];
        assert!(try_send_to_existing_instance(&port_file, &sent));
        let received = rx.recv_timeout(Duration::from_secs(2)).expect("ipc msg");
        assert_eq!(received, sent);

        drop(guard);
        assert!(!port_file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

