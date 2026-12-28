use serde::{Deserialize, Serialize};
use std::f32::consts::PI;

pub const EQ_BAND_CENTERS_HZ: [f32; 10] = [
    31.25, 62.5, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EqConfig {
    pub enabled: bool,
    pub preamp_db: f32,
    pub bands_db: [f32; 10],
}

impl Default for EqConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            preamp_db: 0.0,
            bands_db: [0.0; 10],
        }
    }
}

impl EqConfig {
    pub fn preset_flat() -> Self {
        Self::default()
    }

    pub fn preset_rock() -> Self {
        Self {
            enabled: true,
            preamp_db: -2.0,
            bands_db: [4.5, 3.5, 2.0, 0.5, -1.5, -1.0, 1.5, 3.5, 4.5, 4.5],
        }
    }

    pub fn preset_bass_boost() -> Self {
        Self {
            enabled: true,
            preamp_db: -3.0,
            bands_db: [6.0, 5.0, 3.5, 1.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        }
    }

    pub fn preset_vocal() -> Self {
        Self {
            enabled: true,
            preamp_db: -1.0,
            bands_db: [-2.0, -1.5, -0.5, 1.5, 3.5, 4.0, 3.5, 1.5, 0.0, -1.0],
        }
    }
}

#[derive(Clone, Copy, Default)]
struct BiquadCoeffs {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl BiquadCoeffs {
    fn identity() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
        }
    }

    fn is_identity(self) -> bool {
        self.b0 == 1.0 && self.b1 == 0.0 && self.b2 == 0.0 && self.a1 == 0.0 && self.a2 == 0.0
    }

    fn normalize(b0: f32, b1: f32, b2: f32, a0: f32, a1: f32, a2: f32) -> Self {
        if !a0.is_finite() || a0.abs() <= 1e-12 {
            tracing::warn!("Biquad filter denominator a0 invalid ({a0}); resetting band to identity");
            return Self::identity();
        }
        let c = Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        };
        if c.b0.is_finite()
            && c.b1.is_finite()
            && c.b2.is_finite()
            && c.a1.is_finite()
            && c.a2.is_finite()
        {
            c
        } else {
            tracing::warn!("Biquad filter produced non-finite coefficients; resetting band to identity");
            Self::identity()
        }
    }

    fn peaking(sample_rate: f32, freq: f32, q: f32, gain_db: f32) -> Self {
        if !sample_rate.is_finite()
            || !freq.is_finite()
            || !q.is_finite()
            || !gain_db.is_finite()
            || q <= 0.0
            || gain_db.abs() < 0.01
            || freq <= 1.0
            || freq >= sample_rate * 0.45
        {
            return Self::identity();
        }
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * freq / sample_rate;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * q.max(0.05));

        Self::normalize(
            1.0 + alpha * a,
            -2.0 * cos_w0,
            1.0 - alpha * a,
            1.0 + alpha / a,
            -2.0 * cos_w0,
            1.0 - alpha / a,
        )
    }

    fn low_shelf(sample_rate: f32, freq: f32, q: f32, gain_db: f32) -> Self {
        if !sample_rate.is_finite()
            || !freq.is_finite()
            || !q.is_finite()
            || !gain_db.is_finite()
            || q <= 0.0
            || gain_db.abs() < 0.01
            || freq <= 1.0
            || freq >= sample_rate * 0.45
        {
            return Self::identity();
        }
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * freq / sample_rate;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * q.max(0.1));
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;

        Self::normalize(
            a * ((a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha),
            2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w0),
            a * ((a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha),
            (a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha,
            -2.0 * ((a - 1.0) + (a + 1.0) * cos_w0),
            (a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha,
        )
    }

    fn high_shelf(sample_rate: f32, freq: f32, q: f32, gain_db: f32) -> Self {
        if !sample_rate.is_finite()
            || !freq.is_finite()
            || !q.is_finite()
            || !gain_db.is_finite()
            || q <= 0.0
            || gain_db.abs() < 0.01
            || freq <= 1.0
            || freq >= sample_rate * 0.45
        {
            return Self::identity();
        }
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * freq / sample_rate;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * q.max(0.1));
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;

        Self::normalize(
            a * ((a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w0),
            a * ((a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha),
            (a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha,
            2.0 * ((a - 1.0) - (a + 1.0) * cos_w0),
            (a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha,
        )
    }
}

#[derive(Clone, Copy, Default)]
struct BiquadState {
    z1: f32,
    z2: f32,
}

impl BiquadState {
    #[inline]
    fn process(&mut self, x: f32, c: BiquadCoeffs) -> f32 {
        let y = c.b0 * x + self.z1;
        self.z1 = c.b1 * x - c.a1 * y + self.z2;
        self.z2 = c.b2 * x - c.a2 * y;
        y
    }
}

/// 10-band stereo parametric/graphic biquad equalizer.
pub struct GraphicEq {
    sample_rate: u32,
    config: EqConfig,
    preamp_linear: f32,
    coeffs: [BiquadCoeffs; 10],
    active_bands: [usize; 10],
    active_len: usize,
    left: [BiquadState; 10],
    right: [BiquadState; 10],
}

impl GraphicEq {
    pub fn config(&self) -> &EqConfig {
        &self.config
    }

    pub fn new(sample_rate: u32, config: EqConfig) -> Self {
        let mut eq = Self {
            sample_rate: sample_rate.max(8000),
            config: config.clone(),
            preamp_linear: 1.0,
            coeffs: [BiquadCoeffs::default(); 10],
            active_bands: [0; 10],
            active_len: 0,
            left: [BiquadState::default(); 10],
            right: [BiquadState::default(); 10],
        };
        eq.recompute(config);
        eq
    }

    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        self.sample_rate = sample_rate.max(8000);
        let cfg = self.config.clone();
        self.recompute(cfg);
    }

    pub fn recompute(&mut self, config: EqConfig) {
        self.preamp_linear = if config.enabled {
            10.0_f32.powf(config.preamp_db / 20.0)
        } else {
            1.0
        };
        let mut active_len = 0;
        for (i, &freq) in EQ_BAND_CENTERS_HZ.iter().enumerate() {
            let c = BiquadCoeffs::peaking(self.sample_rate as f32, freq, 1.41, config.bands_db[i]);
            self.coeffs[i] = c;
            if !c.is_identity() {
                self.active_bands[active_len] = i;
                active_len += 1;
            }
        }
        self.active_len = active_len;
        self.config = config;
    }

    pub fn reset(&mut self) {
        self.left = [BiquadState::default(); 10];
        self.right = [BiquadState::default(); 10];
    }

    pub fn process_stereo_interleaved(&mut self, samples: &mut [f32]) {
        if !self.config.enabled {
            return;
        }
        let preamp = self.preamp_linear;
        let active = &self.active_bands[..self.active_len];
        if active.is_empty() && (preamp - 1.0).abs() < 1e-6 {
            return;
        }
        for frame in samples.as_chunks_mut::<2>().0 {
            let mut l = frame[0] * preamp;
            let mut r = frame[1] * preamp;
            for &band in active {
                let c = self.coeffs[band];
                l = self.left[band].process(l, c);
                r = self.right[band].process(r, c);
            }
            frame[0] = l;
            frame[1] = r;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ParametricFilterKind {
    #[default]
    Peaking,
    LowShelf,
    HighShelf,
}

impl ParametricFilterKind {
    pub const ALL: [Self; 3] = [Self::Peaking, Self::LowShelf, Self::HighShelf];

    pub fn label(self) -> &'static str {
        match self {
            Self::Peaking => "PK",
            Self::LowShelf => "LS",
            Self::HighShelf => "HS",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParametricBand {
    pub enabled: bool,
    pub kind: ParametricFilterKind,
    pub freq_hz: f32,
    pub q: f32,
    pub gain_db: f32,
}

impl Default for ParametricBand {
    fn default() -> Self {
        Self {
            enabled: true,
            kind: ParametricFilterKind::Peaking,
            freq_hz: 1000.0,
            q: 1.41,
            gain_db: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ParametricEqConfig {
    pub enabled: bool,
    pub preamp_db: f32,
    pub bands: Vec<ParametricBand>,
}

/// Arbitrary-band stereo parametric biquad equalizer (supports Peaking, LowShelf, HighShelf).
pub struct ParametricEqDsp {
    sample_rate: u32,
    config: ParametricEqConfig,
    preamp_linear: f32,
    coeffs: Vec<BiquadCoeffs>,
    active_indices: Vec<usize>,
    left: Vec<BiquadState>,
    right: Vec<BiquadState>,
}

impl ParametricEqDsp {
    pub fn config(&self) -> &ParametricEqConfig {
        &self.config
    }

    pub fn new(sample_rate: u32, config: ParametricEqConfig) -> Self {
        let mut peq = Self {
            sample_rate: sample_rate.max(8000),
            config: ParametricEqConfig::default(),
            preamp_linear: 1.0,
            coeffs: Vec::new(),
            active_indices: Vec::new(),
            left: Vec::new(),
            right: Vec::new(),
        };
        peq.recompute(config);
        peq
    }

    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        self.sample_rate = sample_rate.max(8000);
        let cfg = self.config.clone();
        self.recompute(cfg);
    }

    pub fn recompute(&mut self, config: ParametricEqConfig) {
        let sr = self.sample_rate as f32;
        let preamp_db = if config.preamp_db.is_finite() {
            config.preamp_db.clamp(-24.0, 24.0)
        } else {
            tracing::warn!("Non-finite parametric EQ preamp_db; defaulting to 0.0 dB");
            0.0
        };
        self.preamp_linear = 10.0_f32.powf(preamp_db / 20.0);
        self.coeffs.clear();
        self.coeffs.reserve(config.bands.len());
        self.active_indices.clear();
        for (idx, b) in config.bands.iter().enumerate() {
            let c = if !b.enabled {
                BiquadCoeffs::identity()
            } else {
                match b.kind {
                    ParametricFilterKind::Peaking => BiquadCoeffs::peaking(sr, b.freq_hz, b.q, b.gain_db),
                    ParametricFilterKind::LowShelf => BiquadCoeffs::low_shelf(sr, b.freq_hz, b.q, b.gain_db),
                    ParametricFilterKind::HighShelf => BiquadCoeffs::high_shelf(sr, b.freq_hz, b.q, b.gain_db),
                }
            };
            if !c.is_identity() {
                self.active_indices.push(idx);
            }
            self.coeffs.push(c);
        }
        if self.left.len() != self.coeffs.len() {
            self.left.resize(self.coeffs.len(), BiquadState::default());
            self.right.resize(self.coeffs.len(), BiquadState::default());
        }
        self.config = config;
    }

    pub fn reset(&mut self) {
        self.left.fill(BiquadState::default());
        self.right.fill(BiquadState::default());
    }

    pub fn process_stereo_interleaved(&mut self, samples: &mut [f32]) {
        if !self.config.enabled {
            return;
        }
        let preamp = self.preamp_linear;
        if self.active_indices.is_empty() && (preamp - 1.0).abs() < 1e-6 {
            return;
        }
        for frame in samples.as_chunks_mut::<2>().0 {
            let mut l = frame[0] * preamp;
            let mut r = frame[1] * preamp;
            for &idx in &self.active_indices {
                let c = self.coeffs[idx];
                l = self.left[idx].process(l, c);
                r = self.right[idx].process(r, c);
            }
            frame[0] = l;
            frame[1] = r;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn biquad_eq_processes_without_nan() {
        let mut eq = GraphicEq::new(44100, EqConfig::preset_rock());
        let mut buf: Vec<f32> = (0..1024)
            .flat_map(|i| {
                let s = (i as f32 * 0.1).sin() * 0.5;
                [s, s]
            })
            .collect();
        eq.process_stereo_interleaved(&mut buf);
        assert!(buf.iter().all(|s| s.is_finite()));
    }
}

