mod ape;
mod ffmpeg;
mod musepack;
mod symphonia;
mod wavpack;

use crate::AudioError;
use crate::dsp::DspRack;
use ape::ApeFileDecoder;
use ffmpeg::FfmpegDecoder;
use musepack::MpcWorkerDecoder;
use rb_core::Track;
use rubato::audioadapter_buffers::owned::InterleavedOwned;
use rubato::{Fft, FixedSync, Indexing, Resampler};
use std::path::{Path, PathBuf};
use symphonia::SymphoniaDecoder;
#[cfg(test)]
use ::symphonia::core::io::MediaSourceStream;
use tracing::{info, warn};
use wavpack::WavPackFileDecoder;

enum DecoderBackend {
    Symphonia(SymphoniaDecoder),
    Ape(Box<ApeFileDecoder>),
    WavPack(WavPackFileDecoder),
    Musepack(MpcWorkerDecoder),
    Ffmpeg(FfmpegDecoder),
}

impl DecoderBackend {
    fn open_native(path: &Path, start_offset_ms: u64) -> Result<(Self, u32, usize, u64), AudioError> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        match ext.as_deref() {
            Some("ape") => {
                let dec = ApeFileDecoder::open(path, start_offset_ms)?;
                let rate = dec.sample_rate();
                let ch = dec.channels();
                let total = dec.total_frames();
                Ok((Self::Ape(Box::new(dec)), rate, ch, total))
            }
            Some("wv") => {
                let dec = WavPackFileDecoder::open(path, start_offset_ms)?;
                let rate = dec.sample_rate();
                let ch = dec.channels();
                let total = dec.total_frames();
                Ok((Self::WavPack(dec), rate, ch, total))
            }
            Some("mpc" | "mp+" | "mpp") => {
                let dec = MpcWorkerDecoder::open(path, start_offset_ms)?;
                let rate = dec.sample_rate();
                let ch = dec.channels();
                let total = dec.total_frames();
                Ok((Self::Musepack(dec), rate, ch, total))
            }
            _ => {
                let (sym, rate, ch) = SymphoniaDecoder::open_path(path, start_offset_ms)?;
                let total = sym.total_frames();
                Ok((Self::Symphonia(sym), rate, ch, total))
            }
        }
    }

    fn read_native_into(&mut self, dst: &mut Vec<f32>) -> Result<Option<u64>, AudioError> {
        match self {
            Self::Symphonia(s) => s.read_native_into(dst),
            Self::Ape(a) => a.read_native_into(dst),
            Self::WavPack(w) => w.read_native_into(dst),
            Self::Musepack(m) => m.read_native_into(dst),
            Self::Ffmpeg(f) => f.read_stereo_into(dst),
        }
    }

    fn read_stereo_into(&mut self, dst: &mut Vec<f32>) -> Result<Option<u64>, AudioError> {
        match self {
            Self::Symphonia(s) => s.read_stereo_into(dst),
            Self::Ape(a) => a.read_stereo_into(dst),
            Self::WavPack(w) => w.read_stereo_into(dst),
            Self::Musepack(m) => m.read_stereo_into(dst),
            Self::Ffmpeg(f) => f.read_stereo_into(dst),
        }
    }

    fn seek_ms(&mut self, abs_ms: u64) -> bool {
        match self {
            Self::Symphonia(s) => s.seek_ms(abs_ms),
            Self::Ape(a) => a.seek_ms(abs_ms),
            Self::WavPack(w) => w.seek_ms(abs_ms),
            Self::Musepack(m) => m.seek_ms(abs_ms),
            Self::Ffmpeg(f) => f.seek_ms(abs_ms),
        }
    }
}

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
                    if matches!(self.backend, DecoderBackend::Ffmpeg(_)) && frames_seen == 0 {
                        return Err(e);
                    }
                    warn!("{context} decode error for {}: {e}", self.path.display());
                    break;
                }
            }
        }
        Ok(())
    }
}

pub(crate) struct OpenedDecoder {
    pub(crate) track: Track,
    rg_linear: f32,
    backend: DecoderBackend,
    pub(crate) src_rate: u32,
    pub(crate) reported_src_rate: u32,
    resampler: Option<Fft<f32>>,
    resample_in: Vec<f32>,
    resample_in_pos: usize,
    stereo_scratch: Vec<f32>,
    resample_chunk_scratch: Vec<f32>,
    resample_out_scratch: Vec<f32>,
    pub(crate) out_pending: Vec<f32>,
    pub(crate) out_pending_pos: usize,
    frames_decoded: u64,
    start_offset_ms: u64,
}

impl OpenedDecoder {
    pub(crate) fn open(track: Track, rg_linear: f32, out_rate: u32) -> Result<Self, AudioError> {
        if track.is_stream() {
            info!("Opening live HTTP stream via FFmpeg: {}", track.path.display());
            return Self::open_ffmpeg(
                track,
                rg_linear,
                out_rate,
                AudioError::Decode("HTTP stream requires FFmpeg backend".into()),
            );
        }
        let start_offset_ms = track.start_ms.unwrap_or(0);
        let native_err = match DecoderBackend::open_native(&track.path, start_offset_ms) {
            Ok((backend, src_rate, _, _)) => {
                let resampler = build_resampler(src_rate, out_rate)?;
                return Ok(Self {
                    track,
                    rg_linear,
                    backend,
                    src_rate,
                    reported_src_rate: src_rate,
                    resampler,
                    resample_in: Vec::new(),
                    resample_in_pos: 0,
                    stereo_scratch: Vec::new(),
                    resample_chunk_scratch: Vec::new(),
                    resample_out_scratch: Vec::new(),
                    out_pending: Vec::new(),
                    out_pending_pos: 0,
                    frames_decoded: (start_offset_ms * src_rate as u64) / 1000,
                    start_offset_ms,
                });
            }
            Err(e) => e,
        };

        info!(
            "Using FFmpeg fallback for {} ({native_err})",
            track.path.display()
        );
        Self::open_ffmpeg(track, rg_linear, out_rate, native_err)
    }

    fn open_ffmpeg(
        track: Track,
        rg_linear: f32,
        out_rate: u32,
        sym_err: AudioError,
    ) -> Result<Self, AudioError> {
        let (src_rate, reported_src_rate) = if track.audio.sample_rate >= 8000 {
            (track.audio.sample_rate, track.audio.sample_rate)
        } else {
            if !track.is_stream() {
                warn!(
                    "Track {} has unknown sample rate ({} Hz); decoding via FFmpeg at {out_rate} Hz",
                    track.path.display(),
                    track.audio.sample_rate
                );
            }
            (out_rate, 0)
        };
        let start_offset_ms = track.start_ms.unwrap_or(0);
        let ff = FfmpegDecoder::open(&track.path, start_offset_ms, src_rate)
            .map_err(|ff_err| AudioError::Decode(format!("{sym_err}; {ff_err}")))?;
        let resampler = build_resampler(src_rate, out_rate)?;

        Ok(Self {
            track,
            rg_linear,
            backend: DecoderBackend::Ffmpeg(ff),
            src_rate,
            reported_src_rate,
            resampler,
            resample_in: Vec::new(),
            resample_in_pos: 0,
            stereo_scratch: Vec::new(),
            resample_chunk_scratch: Vec::new(),
            resample_out_scratch: Vec::new(),
            out_pending: Vec::new(),
            out_pending_pos: 0,
            frames_decoded: (start_offset_ms * src_rate as u64) / 1000,
            start_offset_ms,
        })
    }

    #[cfg(test)]
    pub(crate) fn open_source(
        mss: MediaSourceStream<'static>,
        track: Track,
        rg_linear: f32,
        out_rate: u32,
    ) -> Result<Self, AudioError> {
        let start_offset_ms = track.start_ms.unwrap_or(0);
        let (sym, src_rate, _src_channels) =
            SymphoniaDecoder::open_source(mss, &track.path, start_offset_ms)?;
        let resampler = build_resampler(src_rate, out_rate)?;

        Ok(Self {
            track,
            rg_linear,
            backend: DecoderBackend::Symphonia(sym),
            src_rate,
            reported_src_rate: src_rate,
            resampler,
            resample_in: Vec::new(),
            resample_in_pos: 0,
            stereo_scratch: Vec::new(),
            resample_chunk_scratch: Vec::new(),
            resample_out_scratch: Vec::new(),
            out_pending: Vec::new(),
            out_pending_pos: 0,
            frames_decoded: (start_offset_ms * src_rate as u64) / 1000,
            start_offset_ms,
        })
    }

    pub(crate) fn reconfigure_output_rate(&mut self, out_rate: u32) -> Result<(), AudioError> {
        self.resampler = build_resampler(self.src_rate, out_rate)?;
        self.resample_in.clear();
        self.resample_in_pos = 0;
        self.out_pending.clear();
        self.out_pending_pos = 0;
        Ok(())
    }

    pub(crate) fn seek_relative_ms(&mut self, rel_ms: u64) {
        let abs_ms = self.start_offset_ms + rel_ms;
        if self.backend.seek_ms(abs_ms) {
            if let Some(ref mut rs) = self.resampler {
                rs.reset();
            }
            self.resample_in.clear();
            self.resample_in_pos = 0;
            self.out_pending.clear();
            self.out_pending_pos = 0;
            self.frames_decoded = (abs_ms * self.src_rate as u64) / 1000;
        }
    }

    pub(crate) fn rg_linear(&self) -> f32 {
        self.rg_linear
    }

    pub(crate) fn is_ffmpeg(&self) -> bool {
        matches!(self.backend, DecoderBackend::Ffmpeg(_))
    }

    pub(crate) fn current_relative_ms(&self) -> u64 {
        let abs_ms = (self.frames_decoded * 1000) / self.src_rate.max(1) as u64;
        abs_ms.saturating_sub(self.start_offset_ms)
    }

    pub(crate) fn remaining_ms(&self) -> u64 {
        self.track
            .effective_duration_ms()
            .saturating_sub(self.current_relative_ms())
    }

    pub(crate) fn poll_stream_title(&mut self) -> Option<String> {
        match &mut self.backend {
            DecoderBackend::Ffmpeg(ff) => ff.poll_stream_title(),
            _ => None,
        }
    }

    fn flush_resampler_tail(
        &mut self,
        out_channels: usize,
        gain: f32,
        dsp: &mut DspRack,
    ) -> Result<bool, AudioError> {
        if let Some(ref mut rs) = self.resampler
            && self.resample_in_pos < self.resample_in.len()
        {
            let tail = &self.resample_in[self.resample_in_pos..];
            let rem_frames = tail.len() / 2;
            let chunk_in = rs.input_frames_next();
            self.resample_chunk_scratch.clear();
            self.resample_chunk_scratch.extend_from_slice(tail);
            self.resample_chunk_scratch.resize(chunk_in * 2, 0.0);
            let padded = std::mem::take(&mut self.resample_chunk_scratch);
            let in_buf = InterleavedOwned::new_from(padded, 2, chunk_in)
                .map_err(|e| AudioError::Decode(e.to_string()))?;
            let out_frames = rs.output_frames_next();
            let mut out_vec = std::mem::take(&mut self.resample_out_scratch);
            out_vec.resize(out_frames * 2, 0.0);
            let mut out_buf = InterleavedOwned::new_from(out_vec, 2, out_frames)
                .map_err(|e| AudioError::Decode(e.to_string()))?;
            let indexing = Indexing::new().partial_len(rem_frames.min(chunk_in));
            let (_, produced) = rs
                .process_into_buffer(&in_buf, &mut out_buf, Some(&indexing))
                .map_err(|e| AudioError::Decode(e.to_string()))?;
            self.resample_chunk_scratch = in_buf.take_data();
            let mut data = out_buf.take_data();
            let take = (produced * 2).min(data.len());
            data.truncate(take);
            dsp.process_stereo_vec(&mut data, gain);
            push_adapted_channels(&data, out_channels, 1.0, &mut self.out_pending);
            self.resample_out_scratch = data;
            self.resample_in.clear();
            self.resample_in_pos = 0;
            if !self.out_pending.is_empty() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn push_stereo_from_scratch(
        &mut self,
        out_channels: usize,
        gain: f32,
        dsp: &mut DspRack,
    ) -> Result<bool, AudioError> {
        if let Some(ref mut rs) = self.resampler {
            self.resample_in.extend_from_slice(&self.stereo_scratch);
            let chunk_frames = rs.input_frames_next();
            let chunk_samples = chunk_frames * 2;
            let mut offset = self.resample_in_pos;
            while self.resample_in.len().saturating_sub(offset) >= chunk_samples {
                self.resample_chunk_scratch.clear();
                self.resample_chunk_scratch
                    .extend_from_slice(&self.resample_in[offset..offset + chunk_samples]);
                offset += chunk_samples;
                let slice = std::mem::take(&mut self.resample_chunk_scratch);
                let in_buf = InterleavedOwned::new_from(slice, 2, chunk_frames)
                    .map_err(|e| AudioError::Decode(e.to_string()))?;
                let out_frames = rs.output_frames_next();
                let mut out_vec = std::mem::take(&mut self.resample_out_scratch);
                out_vec.resize(out_frames * 2, 0.0);
                let mut out_buf = InterleavedOwned::new_from(out_vec, 2, out_frames)
                    .map_err(|e| AudioError::Decode(e.to_string()))?;
                let (_, produced) = rs
                    .process_into_buffer(&in_buf, &mut out_buf, None)
                    .map_err(|e| AudioError::Decode(e.to_string()))?;
                self.resample_chunk_scratch = in_buf.take_data();
                let mut data = out_buf.take_data();
                let take = (produced * 2).min(data.len());
                data.truncate(take);
                dsp.process_stereo_vec(&mut data, gain);
                push_adapted_channels(&data, out_channels, 1.0, &mut self.out_pending);
                self.resample_out_scratch = data;
            }
            self.resample_in_pos = offset;
            if self.resample_in_pos >= self.resample_in.len() {
                self.resample_in.clear();
                self.resample_in_pos = 0;
            } else if self.resample_in_pos >= 16_384 {
                self.resample_in.drain(..self.resample_in_pos);
                self.resample_in_pos = 0;
            }
            Ok(!self.out_pending.is_empty())
        } else {
            dsp.process_stereo_vec(&mut self.stereo_scratch, gain);
            push_adapted_channels(&self.stereo_scratch, out_channels, 1.0, &mut self.out_pending);
            Ok(!self.out_pending.is_empty())
        }
    }

    /// Decodes the next packet into `out_pending` (interleaved `out_channels` f32, ReplayGain applied;
    /// master volume is applied in real time inside the hardware output callback).
    pub(crate) fn decode_more(
        &mut self,
        out_channels: usize,
        dsp: &mut DspRack,
    ) -> Result<bool, AudioError> {
        self.out_pending.clear();
        self.out_pending_pos = 0;

        if let Some(end_ms) = self.track.end_ms {
            let abs_ms = (self.frames_decoded * 1000) / self.src_rate.max(1) as u64;
            if abs_ms >= end_ms {
                return Ok(false);
            }
        }

        let gain = self.rg_linear;

        loop {
            let decoded_frames = self.backend.read_stereo_into(&mut self.stereo_scratch)?;

            let Some(frames) = decoded_frames else {
                return self.flush_resampler_tail(out_channels, gain, dsp);
            };
            self.frames_decoded += frames;
            if self.push_stereo_from_scratch(out_channels, gain, dsp)? {
                return Ok(true);
            }
        }
    }
}

fn build_resampler(src_rate: u32, out_rate: u32) -> Result<Option<Fft<f32>>, AudioError> {
    if src_rate != out_rate {
        Ok(Some(
            Fft::<f32>::new(src_rate as usize, out_rate as usize, 1024, 2, FixedSync::Both)
                .map_err(|e| AudioError::Decode(e.to_string()))?,
        ))
    } else {
        Ok(None)
    }
}

fn push_adapted_channels(stereo: &[f32], out_channels: usize, gain: f32, dst: &mut Vec<f32>) {
    if out_channels == 2 {
        dst.extend(stereo.iter().map(|&s| s * gain));
    } else if out_channels == 1 {
        for pair in stereo.as_chunks::<2>().0 {
            dst.push(0.5 * (pair[0] + pair[1]) * gain);
        }
    } else {
        for pair in stereo.as_chunks::<2>().0 {
            dst.push(pair[0] * gain);
            dst.push(pair[1] * gain);
            for _ in 2..out_channels {
                dst.push(0.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap, TrackId};
    use std::io::Cursor;

    fn make_sine_wav(sample_rate: u32, secs: f32) -> Vec<u8> {
        let num_samples = (sample_rate as f32 * secs) as u32;
        let data_bytes = num_samples * 2 * 2;
        let mut buf = Vec::with_capacity(44 + data_bytes as usize);
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        buf.extend_from_slice(b"WAVEfmt ");
        buf.extend_from_slice(&16_u32.to_le_bytes());
        buf.extend_from_slice(&1_u16.to_le_bytes());
        buf.extend_from_slice(&2_u16.to_le_bytes());
        buf.extend_from_slice(&sample_rate.to_le_bytes());
        buf.extend_from_slice(&(sample_rate * 4).to_le_bytes());
        buf.extend_from_slice(&4_u16.to_le_bytes());
        buf.extend_from_slice(&16_u16.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&data_bytes.to_le_bytes());
        for i in 0..num_samples {
            let t = i as f32 / sample_rate as f32;
            let s = ((t * 440.0 * std::f32::consts::TAU).sin() * 0.25 * i16::MAX as f32) as i16;
            buf.extend_from_slice(&s.to_le_bytes());
            buf.extend_from_slice(&s.to_le_bytes());
        }
        buf
    }

    #[test]
    fn decodes_and_resamples_synthetic_wav() {
        let wav = make_sine_wav(44100, 0.25);
        let mss = MediaSourceStream::new(Box::new(Cursor::new(wav)), Default::default());
        let track = Track {
            id: TrackId(1),
            path: "sine.wav".into(),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 0,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties::default(),
            replay_gain: ReplayGainInfo::default(),
            tags: TagMap::new(),
            rating: None,
            play_count: 0,
            in_library: false,
        };

        let mut dsp = DspRack::new(48000);
        let mut dec = OpenedDecoder::open_source(mss, track, 1.0, 48000).unwrap();
        let mut total_samples = 0;
        while dec.decode_more(2, &mut dsp).unwrap() {
            total_samples += dec.out_pending.len();
        }
        assert!(total_samples > 0);
    }
}

