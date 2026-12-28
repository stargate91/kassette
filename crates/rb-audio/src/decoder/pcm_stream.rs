use super::backend::DecoderBackend;
use super::ffmpeg::{self, FfmpegDecoder};
use crate::AudioError;
use std::path::{Path, PathBuf};
use tracing::{info, warn};

pub(crate) struct TrackPcmStream {
    path: PathBuf,
    backend: DecoderBackend,
    pub(crate) rate: u32,
    pub(crate) channels: usize,
    pub(crate) total_frames: u64,
}

impl TrackPcmStream {
    pub(crate) fn open(path: &Path, start_ms: Option<u64>) -> Result<Self, AudioError> {
        let start_offset_ms = start_ms.unwrap_or(0);
        match DecoderBackend::open_native(path, start_offset_ms) {
            Ok((backend, rate, channels, total_frames)) => Ok(Self {
                path: path.to_path_buf(),
                backend,
                rate,
                channels,
                total_frames,
            }),
            Err(native_err @ AudioError::UnsupportedNative(_)) => {
                let (rate, total_frames) = ffmpeg::probe_audio_stream(path)
                    .map_err(|probe_err| AudioError::Decode(format!("{native_err}; {probe_err}")))?;
                info!(
                    "Using FFmpeg backend at {rate} Hz stereo for {} analysis/conversion ({native_err})",
                    path.display()
                );
                let ff = FfmpegDecoder::open(path, start_offset_ms, rate)
                    .map_err(|ff_err| AudioError::Decode(format!("{native_err}; {ff_err}")))?;
                Ok(Self {
                    path: path.to_path_buf(),
                    backend: DecoderBackend::Ffmpeg(ff),
                    rate,
                    channels: 2,
                    total_frames,
                })
            }
            Err(e) => Err(e),
        }
    }

    /// Decodes all frames within `[start_ms, end_ms)`, invoking `on_pcm` with each interleaved f32 buffer.
    pub(crate) fn decode_range(
        &mut self,
        start_ms: Option<u64>,
        end_ms: Option<u64>,
        context: &str,
        mut on_pcm: impl FnMut(&[f32]),
    ) -> Result<(), AudioError> {
        let mut pcm = Vec::new();
        let start_offset = start_ms.unwrap_or(0);
        let mut frames_seen = (start_offset * self.rate as u64) / 1000;

        loop {
            if let Some(end) = end_ms
                && (frames_seen * 1000) / self.rate.max(1) as u64 >= end
            {
                break;
            }
            match self.backend.read_native_into(&mut pcm) {
                Ok(Some(frames)) => {
                    frames_seen += frames;
                    on_pcm(&pcm);
                }
                Ok(None) => break,
                Err(e) => {
                    warn!("{context} decode error for {}: {e}", self.path.display());
                    return Err(e);
                }
            }
        }
        Ok(())
    }
}

