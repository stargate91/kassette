use crate::AudioError;
use crossbeam_channel::{Receiver, unbounded};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};
use tracing::{debug, warn};

struct FfmpegProcess {
    child: Child,
}

impl Drop for FfmpegProcess {
    fn drop(&mut self) {
        if let Err(e) = self.child.kill()
            && e.kind() != std::io::ErrorKind::InvalidInput
        {
            debug!("Failed to kill ffmpeg child process: {e}");
        }
        if let Err(e) = self.child.wait() {
            debug!("Failed to wait on ffmpeg child process: {e}");
        }
    }
}

struct FfmpegSpawnOutput {
    proc: FfmpegProcess,
    stdout: BufReader<ChildStdout>,
    stderr_tail: Arc<Mutex<Vec<String>>>,
    icy_rx: Option<Receiver<String>>,
}

pub(super) struct FfmpegDecoder {
    path: PathBuf,
    src_rate: u32,
    proc: FfmpegProcess,
    stdout: BufReader<ChildStdout>,
    stderr_tail: Arc<Mutex<Vec<String>>>,
    icy_rx: Option<Receiver<String>>,
    last_icy_title: Option<String>,
    byte_buf: Vec<u8>,
    byte_pos: usize,
    read_chunk: Vec<u8>,
    produced_any: bool,
}

impl FfmpegDecoder {
    pub(super) fn open(
        path: &Path,
        start_offset_ms: u64,
        src_rate: u32,
    ) -> Result<Self, AudioError> {
        let spawned = spawn_ffmpeg_stream(path, start_offset_ms, src_rate)?;
        Ok(Self {
            path: path.to_path_buf(),
            src_rate,
            proc: spawned.proc,
            stdout: spawned.stdout,
            stderr_tail: spawned.stderr_tail,
            icy_rx: spawned.icy_rx,
            last_icy_title: None,
            byte_buf: Vec::new(),
            byte_pos: 0,
            read_chunk: vec![0_u8; 32 * 1024],
            produced_any: false,
        })
    }

    pub(super) fn seek_ms(&mut self, abs_ms: u64) -> bool {
        match spawn_ffmpeg_stream(&self.path, abs_ms, self.src_rate) {
            Ok(spawned) => {
                self.proc = spawned.proc;
                self.stdout = spawned.stdout;
                self.stderr_tail = spawned.stderr_tail;
                self.icy_rx = spawned.icy_rx;
                self.last_icy_title = None;
                self.byte_buf.clear();
                self.byte_pos = 0;
                true
            }
            Err(e) => {
                warn!(
                    "FFmpeg seek respawn at {abs_ms} ms failed for {}: {e}",
                    self.path.display()
                );
                false
            }
        }
    }

    pub(super) fn poll_stream_title(&mut self) -> Option<String> {
        let rx = self.icy_rx.as_ref()?;
        let mut latest = None;
        for title in rx.try_iter() {
            latest = Some(title);
        }
        let next = latest?;
        if self.last_icy_title.as_deref() == Some(next.as_str()) {
            None
        } else {
            self.last_icy_title = Some(next.clone());
            Some(next)
        }
    }

    /// Reads the next chunk of stereo f32 frames into `dst`.
    /// Returns `Ok(Some(frames))` when samples were decoded, or `Ok(None)` on EOF.
    pub(super) fn read_stereo_into(&mut self, dst: &mut Vec<f32>) -> Result<Option<u64>, AudioError> {
        loop {
            let n = self.stdout.read(&mut self.read_chunk)?;
            if n == 0 {
                let err_detail = self
                    .stderr_tail
                    .lock()
                    .map(|v| v.join(" | "))
                    .unwrap_or_default();
                let trimmed = err_detail.trim();
                let mut child_status = self.proc.child.try_wait();
                if matches!(child_status, Ok(None)) {
                    for _ in 0..50 {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                        child_status = self.proc.child.try_wait();
                        if !matches!(child_status, Ok(None)) {
                            break;
                        }
                    }
                }

                if !self.produced_any {
                    let msg = if trimmed.is_empty() {
                        format!("FFmpeg failed to decode {}", self.path.display())
                    } else {
                        format!("FFmpeg failed on {}: {trimmed}", self.path.display())
                    };
                    return Err(AudioError::Decode(msg));
                }

                match child_status {
                    Ok(Some(status)) if !status.success() => {
                        let msg = if trimmed.is_empty() {
                            format!(
                                "FFmpeg terminated mid-stream with {status} for {}",
                                self.path.display()
                            )
                        } else {
                            format!(
                                "FFmpeg terminated mid-stream with {status} for {}: {trimmed}",
                                self.path.display()
                            )
                        };
                        warn!("{msg}");
                        return Err(AudioError::Decode(msg));
                    }
                    Err(e) => {
                        return Err(AudioError::Decode(format!(
                            "Failed to inspect FFmpeg exit status at EOF for {}: {e} ({trimmed})",
                            self.path.display()
                        )));
                    }
                    Ok(None) => {
                        warn!(
                            "FFmpeg child did not exit within 500 ms after EOF on {}",
                            self.path.display()
                        );
                    }
                    _ if !trimmed.is_empty() => {
                        debug!("FFmpeg exited at EOF for {} with stderr: {trimmed}", self.path.display());
                    }
                    _ => {}
                }
                return Ok(None);
            }
            self.byte_buf.extend_from_slice(&self.read_chunk[..n]);
            let avail = self.byte_buf.len().saturating_sub(self.byte_pos);
            let usable_bytes = (avail / 8) * 8;
            if usable_bytes == 0 {
                continue;
            }
            self.produced_any = true;
            dst.clear();
            dst.reserve(usable_bytes / 4);
            for chunk in self.byte_buf[self.byte_pos..self.byte_pos + usable_bytes]
                .as_chunks::<4>()
                .0
            {
                dst.push(f32::from_le_bytes(*chunk));
            }
            self.byte_pos += usable_bytes;
            if self.byte_pos >= self.byte_buf.len() {
                self.byte_buf.clear();
                self.byte_pos = 0;
            } else if self.byte_pos >= 32 * 1024 {
                self.byte_buf.drain(..self.byte_pos);
                self.byte_pos = 0;
            }
            return Ok(Some((dst.len() / 2) as u64));
        }
    }
}

pub(crate) fn parse_icy_stream_title(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let raw_val = if let Some(idx) = lower.find("metadata update for streamtitle:") {
        &trimmed[idx + "metadata update for streamtitle:".len()..]
    } else if let Some(idx) = lower.find("streamtitle") {
        let rest = &trimmed[idx + "streamtitle".len()..];
        let rest_trim = rest.trim_start();
        rest_trim.strip_prefix(':')?
    } else {
        let idx = lower.find("icy-title")?;
        let rest = &trimmed[idx + "icy-title".len()..];
        let rest_trim = rest.trim_start();
        rest_trim.strip_prefix(':')?
    };

    let mut clean = raw_val.trim();
    if clean.len() >= 2
        && ((clean.starts_with('\'') && clean.ends_with('\''))
            || (clean.starts_with('"') && clean.ends_with('"')))
    {
        clean = &clean[1..clean.len() - 1];
    }
    let clean = clean.trim();
    if clean.is_empty() || clean == "-" || clean == " - " {
        None
    } else {
        Some(clean.to_string())
    }
}

pub(super) fn probe_audio_stream(path: &Path) -> Result<(u32, u64), AudioError> {
    let ffprobe_bin = rb_core::tools::resolve_tool_binary_checked("ffprobe", None)
        .map_err(AudioError::Decode)?;
    let mut cmd = Command::new(&ffprobe_bin);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let output = cmd
        .args([
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=sample_rate,duration",
            "-of",
            "default=noprint_wrappers=1",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| AudioError::Decode(format!("Failed to execute ffprobe for {}: {e}", path.display())))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(AudioError::Decode(format!(
            "ffprobe failed for {}: {}",
            path.display(),
            stderr.trim()
        )));
    }

    let text = String::from_utf8_lossy(&output.stdout);
    let mut sample_rate: Option<u32> = None;
    let mut duration_secs: Option<f64> = None;
    for line in text.lines() {
        if let Some(val) = line.strip_prefix("sample_rate=") {
            if let Ok(sr) = val.trim().parse::<u32>()
                && sr >= 8000
            {
                sample_rate = Some(sr);
            }
        } else if let Some(val) = line.strip_prefix("duration=")
            && let Ok(secs) = val.trim().parse::<f64>()
            && secs.is_finite()
            && secs > 0.0
        {
            duration_secs = Some(secs);
        }
    }

    let sr = sample_rate.ok_or_else(|| {
        AudioError::Decode(format!(
            "ffprobe could not determine valid audio sample_rate for {}",
            path.display()
        ))
    })?;
    let total_frames = duration_secs.map_or(0, |secs| (secs * sr as f64).round() as u64);
    Ok((sr, total_frames))
}

fn spawn_ffmpeg_stream(
    path: &Path,
    start_ms: u64,
    sample_rate: u32,
) -> Result<FfmpegSpawnOutput, AudioError> {
    let ffmpeg_bin = rb_core::tools::resolve_tool_binary_checked("ffmpeg", None)
        .map_err(AudioError::Decode)?;
    let mut cmd = Command::new(&ffmpeg_bin);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    if start_ms > 0 {
        cmd.arg("-ss").arg(format!("{:.3}", start_ms as f64 / 1000.0));
    }
    let is_http = path
        .to_str()
        .is_some_and(|s| s.starts_with("http://") || s.starts_with("https://"));
    if is_http {
        cmd.args([
            "-icy",
            "1",
            "-reconnect",
            "1",
            "-reconnect_streamed",
            "1",
            "-reconnect_delay_max",
            "2",
        ]);
    }
    let log_level = if is_http { "verbose" } else { "error" };
    cmd.arg("-i")
        .arg(path)
        .args(["-vn", "-sn", "-dn", "-ac", "2", "-ar"])
        .arg(sample_rate.to_string())
        .args(["-f", "f32le", "-acodec", "pcm_f32le", "-v", log_level]);
    if is_http {
        cmd.arg("-nostats");
    }
    cmd.arg("pipe:1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            AudioError::Decode(format!(
                "FFmpeg fallback unavailable (ffmpeg not found in PATH) for {}",
                path.display()
            ))
        } else {
            AudioError::Decode(format!(
                "FFmpeg fallback unavailable for {}: {e}",
                path.display()
            ))
        }
    })?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| AudioError::Decode("FFmpeg stdout unavailable".into()))?;
    let stderr_tail = Arc::new(Mutex::new(Vec::new()));
    let icy_rx = if let Some(se) = child.stderr.take() {
        let tail_ref = Arc::clone(&stderr_tail);
        let (tx, rx) = if is_http {
            let (tx, rx) = unbounded();
            (Some(tx), Some(rx))
        } else {
            (None, None)
        };
        if let Err(e) = std::thread::Builder::new()
            .name("rb-ffmpeg-stderr".into())
            .spawn(move || {
                let reader = BufReader::new(se);
                for line_res in reader.lines() {
                    let line = match line_res {
                        Ok(l) => l,
                        Err(e) => {
                            warn!("FFmpeg stderr read failed: {e}");
                            break;
                        }
                    };
                    if let Some(ref title_tx) = tx
                        && let Some(title) = parse_icy_stream_title(&line)
                        && let Err(e) = title_tx.send(title)
                    {
                        debug!("ICY stream metadata receiver closed: {e}");
                    }
                    let trimmed = line.trim();
                    if !trimmed.is_empty()
                        && let Ok(mut guard) = tail_ref.lock()
                    {
                        guard.push(trimmed.to_string());
                        if guard.len() > 10 {
                            let drop_count = guard.len() - 10;
                            guard.drain(..drop_count);
                        }
                    }
                }
            })
        {
            warn!("Failed to spawn FFmpeg stderr reader thread: {e}");
        }
        rx
    } else {
        None
    };
    Ok(FfmpegSpawnOutput {
        proc: FfmpegProcess { child },
        stdout: BufReader::new(stdout),
        stderr_tail,
        icy_rx,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_icy_stream_title_handles_ffmpeg_variants() {
        assert_eq!(
            parse_icy_stream_title("[mp3 @ 0000] Metadata update for StreamTitle: Artist - Track 01"),
            Some("Artist - Track 01".to_string())
        );
        assert_eq!(
            parse_icy_stream_title("    StreamTitle     : 'Nightdrive Mix'"),
            Some("Nightdrive Mix".to_string())
        );
        assert_eq!(
            parse_icy_stream_title("  icy-title       : Radio Paradise"),
            Some("Radio Paradise".to_string())
        );
        assert_eq!(
            parse_icy_stream_title(
                "[http @ 00000282a0409d80] Metadata update for StreamTitle: Beta Artist - Second Song"
            ),
            Some("Beta Artist - Second Song".to_string())
        );
        assert_eq!(parse_icy_stream_title("    StreamTitle     : "), None);
        assert_eq!(parse_icy_stream_title("    StreamTitle     : -"), None);
        assert_eq!(parse_icy_stream_title("Metadata: bitrate 192k"), None);
    }
}

