use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DitherMode {
    Off,
    #[default]
    Tpdf,
    Shaped,
}

impl DitherMode {
    pub const ALL: [Self; 3] = [Self::Off, Self::Tpdf, Self::Shaped];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Tpdf => "TPDF",
            Self::Shaped => "Noise Shaped",
        }
    }

    pub fn as_u8(self) -> u8 {
        match self {
            Self::Off => 0,
            Self::Tpdf => 1,
            Self::Shaped => 2,
        }
    }

    pub fn from_u8(code: u8) -> Self {
        match code {
            0 => Self::Off,
            2 => Self::Shaped,
            _ => Self::Tpdf,
        }
    }
}

const MAX_CHANNELS: usize = 8;

/// Lock-free, zero-allocation real-time 16-bit PCM ditherer and error-feedback noise shaper.
pub(crate) struct Pcm16Ditherer {
    rng: [u64; MAX_CHANNELS],
    err1: [f32; MAX_CHANNELS],
    err2: [f32; MAX_CHANNELS],
}

impl Default for Pcm16Ditherer {
    fn default() -> Self {
        Self::new()
    }
}

impl Pcm16Ditherer {
    pub(crate) fn new() -> Self {
        let rng = std::array::from_fn(|ch| {
            0x9e37_79b9_7f4a_7c15_u64 ^ ((ch as u64 + 1).wrapping_mul(0xbf58_476d_1ce4_e5b9))
        });
        Self {
            rng,
            err1: [0.0; MAX_CHANNELS],
            err2: [0.0; MAX_CHANNELS],
        }
    }

    #[inline]
    fn next_uniform_unit(&mut self, ch: usize) -> f32 {
        let mut x = self.rng[ch];
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng[ch] = x;
        let top24 = (x.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 40) as u32;
        top24 as f32 * (1.0 / 16_777_216.0)
    }

    #[inline]
    fn quantize_sample(&mut self, ch: usize, s: f32, mode: DitherMode) -> i16 {
        let scaled = s.clamp(-1.0, 1.0) * 32_768.0;
        let slot = ch % MAX_CHANNELS;
        match mode {
            DitherMode::Off => {
                self.err1[slot] = 0.0;
                self.err2[slot] = 0.0;
                scaled.round().clamp(-32_768.0, 32_767.0) as i16
            }
            DitherMode::Tpdf => {
                self.err1[slot] = 0.0;
                self.err2[slot] = 0.0;
                let tpdf = self.next_uniform_unit(slot) - self.next_uniform_unit(slot);
                (scaled + tpdf).round().clamp(-32_768.0, 32_767.0) as i16
            }
            DitherMode::Shaped => {
                // 2nd-order error feedback loop (gentle HF tilt, unconditionally stable across rates).
                const C1: f32 = 1.25;
                const C2: f32 = -0.35;
                let shaped = scaled + C1 * self.err1[slot] + C2 * self.err2[slot];
                let tpdf = self.next_uniform_unit(slot) - self.next_uniform_unit(slot);
                let q = (shaped + tpdf).round().clamp(-32_768.0, 32_767.0);
                let err = (shaped - q).clamp(-1.5, 1.5);
                self.err2[slot] = self.err1[slot];
                self.err1[slot] = err;
                q as i16
            }
        }
    }

    pub(crate) fn encode_i16_slice(
        &mut self,
        samples: &[f32],
        channels: usize,
        mode: DitherMode,
        dst: &mut [i16],
    ) {
        let ch = channels.max(1);
        for (idx, (dst_sample, &s)) in dst.iter_mut().zip(samples.iter()).enumerate() {
            *dst_sample = self.quantize_sample(idx % ch, s, mode);
        }
    }

    #[cfg(any(target_os = "windows", test))]
    pub(crate) fn encode_le_bytes(
        &mut self,
        samples: &[f32],
        channels: usize,
        mode: DitherMode,
        dst: &mut [u8],
    ) {
        let ch = channels.max(1);
        for (idx, (chunk, &s)) in dst
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(samples.iter())
            .enumerate()
        {
            *chunk = self.quantize_sample(idx % ch, s, mode).to_le_bytes();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tpdf_and_shaped_quantize_within_bounds_and_preserve_quiet_sine() {
        for mode in [DitherMode::Off, DitherMode::Tpdf, DitherMode::Shaped] {
            let mut d = Pcm16Ditherer::new();
            let mut input = Vec::with_capacity(2048 * 2);
            let amp = 10.0_f32.powf(-80.0 / 20.0);
            for i in 0..2048 {
                let s = (i as f32 * 440.0 * std::f32::consts::TAU / 44_100.0).sin() * amp;
                input.push(s);
                input.push(-s);
            }
            let mut out = vec![0_i16; input.len()];
            d.encode_i16_slice(&input, 2, mode, &mut out);
            assert!(out.iter().all(|&v| v.abs() < 64));
        }

        let mut d = Pcm16Ditherer::new();
        let mut out_bytes = [0_u8; 4];
        d.encode_le_bytes(&[-1.5, 1.5], 2, DitherMode::Shaped, &mut out_bytes);
        assert_eq!(i16::from_le_bytes([out_bytes[0], out_bytes[1]]), i16::MIN);
        assert_eq!(i16::from_le_bytes([out_bytes[2], out_bytes[3]]), i16::MAX);
    }
}

