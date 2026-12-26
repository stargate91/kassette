use super::backend::{DecoderBackend, prefers_ffmpeg_container};
use super::ffmpeg::FfmpegDecoder;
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
            Err(native_err) => {
                info!(
                    "Using FFmpeg fallback for {} analysis/conversion ({native_err})",
                    path.display()
                );
                let rate = 44_100;
                let ff = FfmpegDecoder::open(path, start_offset_ms, rate)
                    .map_err(|ff_err| AudioError::Decode(format!("{native_err}; {ff_err}")))?;
                Ok(Self {
                    path: path.to_path_buf(),
                    backend: DecoderBackend::Ffmpeg(ff),
                    rate,
                    channels: 2,
                    total_frames: 0,
                })
            }
        }
    }

    pub(crate) fn open_strict_native(path: &Path, start_ms: Option<u64>) -> Result<Self, AudioError> {
        let start_offset_ms = start_ms.unwrap_or(0);
        let (backend, rate, channels, total_frames) =
            DecoderBackend::open_native(path, start_offset_ms)?;
        Ok(Self {
            path: path.to_path_buf(),
            backend,
            rate,
            channels,
            total_frames,
        })
    }

    pub(crate) fn open_for_bit_compare(
        path: &Path,
        start_ms: Option<u64>,
    ) -> Result<Self, AudioError> {
        if prefers_ffmpeg_container(path) {
            Self::open(path, start_ms)
        } else {
            Self::open_strict_native(path, start_ms)
        }
    }

    pub(crate) fn next_native_i32_block(
        &mut self,
        dst: &mut Vec<i32>,
    ) -> Result<Option<u64>, AudioError> {
        self.backend.read_native_i32_into(dst)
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

