use crate::AudioError;
use crate::analysis::open_analysis_track;
use std::io::BufWriter;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use tracing::warn;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConverterFormat {
    Flac,
    Mp3Lame,
    Opus,
    AacM4a,
    Wav,
}

impl ConverterFormat {
    pub fn label(self) -> &'static str {
        match self {
            Self::Flac => "FLAC (Lossless)",
            Self::Mp3Lame => "MP3 V0 (ffmpeg)",
            Self::Opus => "Opus 160kbps (ffmpeg)",
            Self::AacM4a => "AAC 256kbps (ffmpeg)",
            Self::Wav => "WAV (PCM)",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Flac => "flac",
            Self::Mp3Lame => "mp3",
            Self::Opus => "opus",
            Self::AacM4a => "m4a",
            Self::Wav => "wav",
        }
    }
}

/// Decodes an audio file and writes a standard 16-bit PCM WAV stream to `writer`.
pub fn stream_as_wav(path: &Path, writer: &mut impl Write) -> Result<(u32, u16), AudioError> {
    let mut opened = open_analysis_track(path, None)?;
    let channels = opened.channels as u16;
    let rate = opened.rate;

    let data_bytes = (opened.total_frames * channels as u64 * 2).min(u32::MAX as u64 - 36) as u32;
    let riff_size = if opened.total_frames > 0 { 36 + data_bytes } else { u32::MAX };
    let data_chunk_size = if opened.total_frames > 0 { data_bytes } else { u32::MAX };

    writer.write_all(b"RIFF")?;
    writer.write_all(&riff_size.to_le_bytes())?;
    writer.write_all(b"WAVEfmt ")?;
    writer.write_all(&16_u32.to_le_bytes())?;
    writer.write_all(&1_u16.to_le_bytes())?;
    writer.write_all(&channels.to_le_bytes())?;
    writer.write_all(&rate.to_le_bytes())?;
    writer.write_all(&(rate * channels as u32 * 2).to_le_bytes())?;
    writer.write_all(&(channels * 2).to_le_bytes())?;
    writer.write_all(&16_u16.to_le_bytes())?;
    writer.write_all(b"data")?;
    writer.write_all(&data_chunk_size.to_le_bytes())?;

    let mut bytes_buf = Vec::new();
    let mut ditherer = crate::dither::Pcm16Ditherer::new();
    let mut write_err: Option<std::io::Error> = None;
    opened.decode_range(None, None, "WAV convert", |pcm| {
        if write_err.is_some() {
            return;
        }
        bytes_buf.resize(pcm.len() * 2, 0);
        ditherer.encode_le_bytes(
            pcm,
            channels as usize,
            crate::dither::DitherMode::Tpdf,
            &mut bytes_buf,
        );
        if let Err(e) = writer.write_all(&bytes_buf) {
            write_err = Some(e);
        }
    })?;
    if let Some(e) = write_err {
        return Err(AudioError::Io(e));
    }
    writer.flush()?;
    Ok((rate, channels))
}

pub fn build_ffmpeg_convert_args(
    src: &Path,
    start_ms: Option<u64>,
    end_ms: Option<u64>,
    dest: &Path,
    fmt: ConverterFormat,
) -> Vec<String> {
    let mut args = vec![
        "-y".to_string(),
        "-v".to_string(),
        "error".to_string(),
        "-nostdin".to_string(),
    ];
    if let Some(start) = start_ms
        && start > 0
    {
        args.push("-ss".to_string());
        args.push(format!("{:.3}", start as f64 / 1000.0));
    }
    args.push("-i".to_string());
    args.push(src.to_string_lossy().into_owned());
    if let Some(end) = end_ms {
        let start = start_ms.unwrap_or(0);
        if end > start {
            args.push("-t".to_string());
            args.push(format!("{:.3}", (end - start) as f64 / 1000.0));
        }
    }
    args.extend([
        "-vn".to_string(),
        "-sn".to_string(),
        "-dn".to_string(),
        "-map_metadata".to_string(),
        "0".to_string(),
    ]);
    match fmt {
        ConverterFormat::Flac => {
            args.extend(["-c:a".into(), "flac".into(), "-compression_level".into(), "5".into()]);
        }
        ConverterFormat::Mp3Lame => {
            args.extend(["-c:a".into(), "libmp3lame".into(), "-q:a".into(), "0".into()]);
        }
        ConverterFormat::Opus => {
            args.extend(["-c:a".into(), "libopus".into(), "-b:a".into(), "160k".into()]);
        }
        ConverterFormat::AacM4a => {
            args.extend([
                "-c:a".into(),
                "aac".into(),
                "-b:a".into(),
                "256k".into(),
                "-movflags".into(),
                "+faststart".into(),
            ]);
        }
        ConverterFormat::Wav => {
            args.extend(["-c:a".into(), "pcm_s16le".into()]);
        }
    }
    args.push(dest.to_string_lossy().into_owned());
    args
}

/// Converts `src` (with optional CUE `start_ms`/`end_ms` bounds) into `dest`.
pub fn convert_track_range(
    src: &Path,
    start_ms: Option<u64>,
    end_ms: Option<u64>,
    dest: &Path,
    fmt: ConverterFormat,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }

    if fmt == ConverterFormat::Wav && start_ms.is_none() && end_ms.is_none() {
        let file = std::fs::File::create(dest)?;
        let mut writer = BufWriter::new(file);
        let res = stream_as_wav(src, &mut writer).and_then(|_| Ok(writer.flush()?));
        if let Err(e) = res {
            drop(writer);
            if let Err(rm_err) = std::fs::remove_file(dest) {
                warn!(
                    "Failed to remove partial WAV file {}: {rm_err}",
                    dest.display()
                );
            }
            return Err(e.into());
        }
        return Ok(());
    }

    let args = build_ffmpeg_convert_args(src, start_ms, end_ms, dest, fmt);
    let ffmpeg_bin = rb_core::tools::resolve_tool_binary("ffmpeg", None);
    let mut cmd = Command::new(&ffmpeg_bin);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let output = cmd
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("failed to launch 'ffmpeg' (is it on PATH?): {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("ffmpeg failed ({}): {}", output.status, stderr.trim()).into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_ffmpeg_convert_args_handles_cue_range_and_aac() {
        let args = build_ffmpeg_convert_args(
            Path::new("/music/album.flac"),
            Some(12_500),
            Some(45_000),
            Path::new("/out/02.m4a"),
            ConverterFormat::AacM4a,
        );
        assert!(args.windows(2).any(|w| w == ["-ss", "12.500"]));
        assert!(args.windows(2).any(|w| w == ["-t", "32.500"]));
        assert!(args.windows(2).any(|w| w == ["-c:a", "aac"]));
        assert_eq!(args.last().map(String::as_str), Some("/out/02.m4a"));
    }
}

