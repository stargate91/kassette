use crate::AudioError;
use ape_decoder::{ApeDecoder, ApeInfo};
use std::fs::File;
use std::io::BufReader;
use std::path::Path;

pub(crate) struct ApeFileDecoder {
    decoder: ApeDecoder<BufReader<File>>,
    info: ApeInfo,
    next_frame: u32,
    skip_frames: usize,
    native_scratch: Vec<f32>,
}

impl ApeFileDecoder {
    pub(crate) fn open(path: &Path, start_offset_ms: u64) -> Result<Self, AudioError> {
        let file = File::open(path)?;
        let decoder = ApeDecoder::new(BufReader::new(file))
            .map_err(|e| AudioError::Decode(format!("APE open failed: {e}")))?;
        let info = decoder.info().clone();
        if info.sample_rate == 0 || info.channels == 0 {
            return Err(AudioError::Decode("APE file has invalid audio parameters".into()));
        }

        let mut dec = Self {
            decoder,
            info,
            next_frame: 0,
            skip_frames: 0,
            native_scratch: Vec::new(),
        };
        if start_offset_ms > 0 && !dec.seek_ms(start_offset_ms) {
            return Err(AudioError::Decode(format!(
                "APE initial seek to {start_offset_ms} ms failed"
            )));
        }
        Ok(dec)
    }

    pub(crate) fn sample_rate(&self) -> u32 {
        self.info.sample_rate
    }

    pub(crate) fn channels(&self) -> usize {
        self.info.channels as usize
    }

    pub(crate) fn total_frames(&self) -> u64 {
        self.info.total_samples
    }

    pub(crate) fn seek_ms(&mut self, abs_ms: u64) -> bool {
        let target_sample = ((abs_ms as u128 * self.info.sample_rate as u128) / 1000) as u64;
        let clamped = target_sample.min(self.info.total_samples.saturating_sub(1));
        match self.decoder.seek(clamped) {
            Ok(res) => {
                self.next_frame = res.frame_index;
                self.skip_frames = res.skip_samples as usize;
                true
            }
            Err(e) => {
                tracing::warn!("APE seek to sample {clamped} failed: {e}");
                false
            }
        }
    }

    pub(crate) fn read_native_into(&mut self, dst: &mut Vec<f32>) -> Result<Option<u64>, AudioError> {
        dst.clear();
        while self.next_frame < self.info.total_frames {
            let frame_idx = self.next_frame;
            self.next_frame += 1;
            let raw = self
                .decoder
                .decode_frame(frame_idx)
                .map_err(|e| AudioError::Decode(format!("APE frame decode failed: {e}")))?;

            let ch = self.info.channels as usize;
            let bps = (self.info.bits_per_sample / 8) as usize;
            if bps == 0 || ch == 0 {
                return Err(AudioError::Decode("APE invalid sample layout".into()));
            }
            let frame_align = ch * bps;
            let total_frames = raw.len() / frame_align;
            let skip = self.skip_frames.min(total_frames);
            self.skip_frames = self.skip_frames.saturating_sub(skip);

            let bytes = &raw[skip * frame_align..total_frames * frame_align];
            if bytes.is_empty() {
                continue;
            }
            convert_ape_pcm_to_f32(
                bytes,
                self.info.bits_per_sample,
                self.info.is_signed_8bit,
                self.info.is_floating_point,
                dst,
            )?;
            return Ok(Some((dst.len() / ch) as u64));
        }
        Ok(None)
    }

    pub(crate) fn read_stereo_into(&mut self, dst: &mut Vec<f32>) -> Result<Option<u64>, AudioError> {
        let ch = self.info.channels as usize;
        if ch == 2 {
            return self.read_native_into(dst);
        }
        let mut scratch = std::mem::take(&mut self.native_scratch);
        let res = self.read_native_into(&mut scratch);
        match res {
            Ok(Some(frames)) => {
                dst.clear();
                dst.reserve(frames as usize * 2);
                if ch == 1 {
                    for &s in &scratch {
                        dst.push(s);
                        dst.push(s);
                    }
                } else {
                    for frame in scratch.chunks_exact(ch) {
                        dst.push(frame[0]);
                        dst.push(frame[1]);
                    }
                }
                self.native_scratch = scratch;
                Ok(Some(frames))
            }
            Ok(None) => {
                self.native_scratch = scratch;
                Ok(None)
            }
            Err(e) => {
                self.native_scratch = scratch;
                Err(e)
            }
        }
    }
}

fn convert_ape_pcm_to_f32(
    bytes: &[u8],
    bits_per_sample: u16,
    signed_8bit: bool,
    is_float: bool,
    dst: &mut Vec<f32>,
) -> Result<(), AudioError> {
    match bits_per_sample {
        8 => {
            dst.reserve(bytes.len());
            for &b in bytes {
                let s = if signed_8bit {
                    (b as i8) as f32 / 128.0
                } else {
                    (b as i16 - 128) as f32 / 128.0
                };
                dst.push(s);
            }
        }
        16 => {
            dst.reserve(bytes.len() / 2);
            for chunk in bytes.as_chunks::<2>().0 {
                let v = i16::from_le_bytes(*chunk);
                dst.push(v as f32 / 32_768.0);
            }
        }
        24 => {
            dst.reserve(bytes.len() / 3);
            for chunk in bytes.as_chunks::<3>().0 {
                let raw = (chunk[0] as i32) | ((chunk[1] as i32) << 8) | ((chunk[2] as i32) << 16);
                let signed = (raw << 8) >> 8;
                dst.push(signed as f32 / 8_388_608.0);
            }
        }
        32 => {
            dst.reserve(bytes.len() / 4);
            for chunk in bytes.as_chunks::<4>().0 {
                if is_float {
                    dst.push(f32::from_le_bytes(*chunk));
                } else {
                    dst.push(i32::from_le_bytes(*chunk) as f32 / 2_147_483_648.0);
                }
            }
        }
        other => {
            return Err(AudioError::Decode(format!(
                "Unsupported APE bit depth: {other}-bit"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn convert_ape_pcm_supports_8_16_24_and_32_bit_samples() {
        let mut out = Vec::new();
        convert_ape_pcm_to_f32(&[0, 128, 255], 8, false, false, &mut out).unwrap();
        assert!((out[0] + 1.0).abs() < 1e-4);
        assert!(out[1].abs() < 1e-4);
        assert!(out[2] > 0.98);

        out.clear();
        let mut s16 = Vec::new();
        s16.extend_from_slice(&i16::MIN.to_le_bytes());
        s16.extend_from_slice(&16_384_i16.to_le_bytes());
        convert_ape_pcm_to_f32(&s16, 16, false, false, &mut out).unwrap();
        assert!((out[0] + 1.0).abs() < 1e-5);
        assert!((out[1] - 0.5).abs() < 1e-5);

        out.clear();
        convert_ape_pcm_to_f32(&[0x00, 0x00, 0x40], 24, false, false, &mut out).unwrap();
        assert!((out[0] - 0.5).abs() < 1e-5);

        out.clear();
        convert_ape_pcm_to_f32(&(-0.25_f32).to_le_bytes(), 32, false, true, &mut out).unwrap();
        assert!((out[0] + 0.25).abs() < 1e-6);
    }
}
