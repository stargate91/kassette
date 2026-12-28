mod ape;
mod backend;
mod ffmpeg;
mod musepack;
mod pcm_stream;
mod resampler;
mod symphonia;
mod wavpack;

pub(crate) use pcm_stream::TrackPcmStream;

use crate::AudioError;
use crate::dsp::DspRack;
use backend::DecoderBackend;
use ffmpeg::FfmpegDecoder;
use rb_core::Track;
use resampler::StereoResampler;
#[cfg(test)]
use ::symphonia::core::io::MediaSourceStream;
#[cfg(test)]
use symphonia::SymphoniaDecoder;
use tracing::info;

pub(crate) struct OpenedDecoder {
    pub(crate) track: Track,
    rg_linear: f32,
    backend: DecoderBackend,
    pub(crate) src_rate: u32,
    pub(crate) reported_src_rate: u32,
    resampler: StereoResampler,
    stereo_scratch: Vec<f32>,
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
                let resampler = StereoResampler::new(src_rate, out_rate)?;
                return Ok(Self {
                    track,
                    rg_linear,
                    backend,
                    src_rate,
                    reported_src_rate: src_rate,
                    resampler,
                    stereo_scratch: Vec::new(),
                    out_pending: Vec::new(),
                    out_pending_pos: 0,
                    frames_decoded: (start_offset_ms * src_rate as u64) / 1000,
                    start_offset_ms,
                });
            }
            Err(e @ AudioError::UnsupportedNative(_)) => e,
            Err(e) => return Err(e),
        };

        info!(
            "Using FFmpeg backend for {} ({native_err})",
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
        } else if !track.is_stream() {
            let (probed_rate, _) = ffmpeg::probe_audio_stream(&track.path)?;
            (probed_rate, probed_rate)
        } else {
            (out_rate, 0)
        };
        let start_offset_ms = track.start_ms.unwrap_or(0);
        let ff = FfmpegDecoder::open(&track.path, start_offset_ms, src_rate)
            .map_err(|ff_err| AudioError::Decode(format!("{sym_err}; {ff_err}")))?;
        let resampler = StereoResampler::new(src_rate, out_rate)?;

        Ok(Self {
            track,
            rg_linear,
            backend: DecoderBackend::Ffmpeg(ff),
            src_rate,
            reported_src_rate,
            resampler,
            stereo_scratch: Vec::new(),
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
        let resampler = StereoResampler::new(src_rate, out_rate)?;

        Ok(Self {
            track,
            rg_linear,
            backend: DecoderBackend::Symphonia(sym),
            src_rate,
            reported_src_rate: src_rate,
            resampler,
            stereo_scratch: Vec::new(),
            out_pending: Vec::new(),
            out_pending_pos: 0,
            frames_decoded: (start_offset_ms * src_rate as u64) / 1000,
            start_offset_ms,
        })
    }

    pub(crate) fn reconfigure_output_rate(&mut self, out_rate: u32) -> Result<(), AudioError> {
        self.resampler.reconfigure(self.src_rate, out_rate)?;
        self.out_pending.clear();
        self.out_pending_pos = 0;
        Ok(())
    }

    pub(crate) fn seek_relative_ms(&mut self, rel_ms: u64) -> bool {
        let abs_ms = self.start_offset_ms + rel_ms;
        if self.backend.seek_ms(abs_ms) {
            self.resampler.reset();
            self.out_pending.clear();
            self.out_pending_pos = 0;
            self.frames_decoded = (abs_ms * self.src_rate as u64) / 1000;
            true
        } else {
            false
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

    fn push_decoded_stereo(
        &mut self,
        out_channels: usize,
        gain: f32,
        dsp: &mut DspRack,
        flush: bool,
    ) -> Result<bool, AudioError> {
        let mut out_pending = std::mem::take(&mut self.out_pending);
        let res = if flush {
            self.resampler.flush_tail(|block| {
                dsp.process_stereo_vec(block, gain);
                push_adapted_channels(block, out_channels, 1.0, &mut out_pending);
            })
        } else {
            self.resampler.process_stereo(&mut self.stereo_scratch, |block| {
                dsp.process_stereo_vec(block, gain);
                push_adapted_channels(block, out_channels, 1.0, &mut out_pending);
            })
        };
        self.out_pending = out_pending;
        res?;
        Ok(!self.out_pending.is_empty())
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
                return self.push_decoded_stereo(out_channels, gain, dsp, true);
            };
            self.frames_decoded += frames;
            if self.push_decoded_stereo(out_channels, gain, dsp, false)? {
                return Ok(true);
            }
        }
    }
}

pub(super) fn fold_multichannel_to_stereo(
    samples: &[f32],
    src_channels: usize,
    dst: &mut Vec<f32>,
) {
    if src_channels == 0 {
        return;
    }
    if src_channels == 2 {
        dst.extend_from_slice(samples);
        return;
    }
    if src_channels == 1 {
        dst.reserve(samples.len() * 2);
        for &s in samples {
            dst.push(s);
            dst.push(s);
        }
        return;
    }
    let frames = samples.len() / src_channels;
    dst.reserve(frames * 2);
    const SQRT1_2: f32 = std::f32::consts::FRAC_1_SQRT_2;
    match src_channels {
        4 => {
            // Quad: FL, FR, RL, RR
            for frame in samples.chunks_exact(4) {
                let l = (frame[0] + SQRT1_2 * frame[2]) * 0.707;
                let r = (frame[1] + SQRT1_2 * frame[3]) * 0.707;
                dst.push(l);
                dst.push(r);
            }
        }
        6 => {
            // 5.1: FL, FR, FC, LFE, BL, BR
            for frame in samples.chunks_exact(6) {
                let center = SQRT1_2 * frame[2];
                let l = (frame[0] + center + SQRT1_2 * frame[4]) * 0.5;
                let r = (frame[1] + center + SQRT1_2 * frame[5]) * 0.5;
                dst.push(l);
                dst.push(r);
            }
        }
        8 => {
            // 7.1: FL, FR, FC, LFE, BL, BR, SL, SR
            for frame in samples.chunks_exact(8) {
                let center = SQRT1_2 * frame[2];
                let l = (frame[0] + center + 0.5 * (frame[4] + frame[6])) * 0.45;
                let r = (frame[1] + center + 0.5 * (frame[5] + frame[7])) * 0.45;
                dst.push(l);
                dst.push(r);
            }
        }
        _ => {
            // Even/odd generic folddown preserving energy across all channels
            let side_count = (src_channels.div_ceil(2)) as f32;
            let norm = 1.0 / side_count.max(1.0);
            for frame in samples.chunks_exact(src_channels) {
                let mut l = 0.0_f32;
                let mut r = 0.0_f32;
                for (ch_idx, &val) in frame.iter().enumerate() {
                    if ch_idx % 2 == 0 {
                        l += val;
                    } else {
                        r += val;
                    }
                }
                dst.push(l * norm);
                dst.push(r * norm);
            }
        }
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
