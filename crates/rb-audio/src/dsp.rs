use realfft::{RealFftPlanner, RealToComplex};
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;
use std::sync::Arc;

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

    fn normalize(b0: f32, b1: f32, b2: f32, a0: f32, a1: f32, a2: f32) -> Self {
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        }
    }

    fn peaking(sample_rate: f32, freq: f32, q: f32, gain_db: f32) -> Self {
        if gain_db.abs() < 0.01 || freq <= 1.0 || freq >= sample_rate * 0.45 {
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
        if gain_db.abs() < 0.01 || freq <= 1.0 || freq >= sample_rate * 0.45 {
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
        if gain_db.abs() < 0.01 || freq <= 1.0 || freq >= sample_rate * 0.45 {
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
        for (i, &freq) in EQ_BAND_CENTERS_HZ.iter().enumerate() {
            self.coeffs[i] =
                BiquadCoeffs::peaking(self.sample_rate as f32, freq, 1.41, config.bands_db[i]);
        }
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
        for frame in samples.as_chunks_mut::<2>().0 {
            let mut l = frame[0] * preamp;
            let mut r = frame[1] * preamp;
            for band in 0..10 {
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

/// Parses an AutoEQ / Peace / EqualizerAPO `.txt` parametric EQ preset file.
pub fn parse_autoeq_txt(raw: &str) -> Result<ParametricEqConfig, String> {
    let mut cfg = ParametricEqConfig {
        enabled: true,
        preamp_db: 0.0,
        bands: Vec::new(),
    };

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("preamp:") {
            let num_token = rest
                .split_whitespace()
                .next()
                .and_then(|tok| tok.trim_end_matches("db").parse::<f32>().ok());
            if let Some(db) = num_token {
                cfg.preamp_db = db.clamp(-24.0, 24.0);
            }
            continue;
        }

        if lower.starts_with("filter")
            && let Some((_, body)) = trimmed.split_once(':')
        {
            let tokens: Vec<&str> = body.split_whitespace().collect();
            if tokens.len() < 2 {
                continue;
            }
            let mut idx = 0;
            let enabled = match tokens[idx].to_ascii_uppercase().as_str() {
                "ON" => {
                    idx += 1;
                    true
                }
                "OFF" => {
                    idx += 1;
                    false
                }
                _ => true,
            };
            if idx >= tokens.len() {
                continue;
            }
            let kind = match tokens[idx].to_ascii_uppercase().as_str() {
                "PK" | "PEQ" => {
                    idx += 1;
                    ParametricFilterKind::Peaking
                }
                "LS" | "LSC" | "LOWSHELF" => {
                    idx += 1;
                    ParametricFilterKind::LowShelf
                }
                "HS" | "HSC" | "HIGHSHELF" => {
                    idx += 1;
                    ParametricFilterKind::HighShelf
                }
                _ => continue,
            };

            let mut freq_hz = None;
            let mut gain_db = None;
            let mut q = Some(1.41_f32);
            while idx < tokens.len() {
                let key = tokens[idx].to_ascii_uppercase();
                match key.as_str() {
                    "FC" if idx + 1 < tokens.len() => {
                        freq_hz = tokens[idx + 1]
                            .trim_end_matches("Hz")
                            .trim_end_matches("hz")
                            .parse::<f32>()
                            .ok();
                        idx += 2;
                    }
                    "GAIN" if idx + 1 < tokens.len() => {
                        gain_db = tokens[idx + 1]
                            .trim_end_matches("dB")
                            .trim_end_matches("db")
                            .parse::<f32>()
                            .ok();
                        idx += 2;
                    }
                    "Q" if idx + 1 < tokens.len() => {
                        if let Ok(parsed_q) = tokens[idx + 1].parse::<f32>() {
                            q = Some(parsed_q);
                        }
                        idx += 2;
                    }
                    _ => idx += 1,
                }
            }

            if let (Some(f), Some(g)) = (freq_hz, gain_db) {
                cfg.bands.push(ParametricBand {
                    enabled,
                    kind,
                    freq_hz: f.clamp(10.0, 22_000.0),
                    q: q.unwrap_or(1.41).clamp(0.1, 20.0),
                    gain_db: g.clamp(-24.0, 24.0),
                });
            }
        }
    }

    if cfg.bands.is_empty() {
        Err("No valid parametric filter bands found in AutoEQ preset.".into())
    } else {
        Ok(cfg)
    }
}

/// Arbitrary-band stereo parametric biquad equalizer (supports Peaking, LowShelf, HighShelf).
pub struct ParametricEqDsp {
    sample_rate: u32,
    config: ParametricEqConfig,
    preamp_linear: f32,
    coeffs: Vec<BiquadCoeffs>,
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
        self.preamp_linear = 10.0_f32.powf(config.preamp_db.clamp(-24.0, 24.0) / 20.0);
        self.coeffs.clear();
        self.coeffs.reserve(config.bands.len());
        for b in &config.bands {
            if !b.enabled {
                self.coeffs.push(BiquadCoeffs::identity());
            } else {
                let c = match b.kind {
                    ParametricFilterKind::Peaking => BiquadCoeffs::peaking(sr, b.freq_hz, b.q, b.gain_db),
                    ParametricFilterKind::LowShelf => BiquadCoeffs::low_shelf(sr, b.freq_hz, b.q, b.gain_db),
                    ParametricFilterKind::HighShelf => BiquadCoeffs::high_shelf(sr, b.freq_hz, b.q, b.gain_db),
                };
                self.coeffs.push(c);
            }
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
        for frame in samples.as_chunks_mut::<2>().0 {
            let mut l = frame[0] * preamp;
            let mut r = frame[1] * preamp;
            for (idx, &c) in self.coeffs.iter().enumerate() {
                l = self.left[idx].process(l, c);
                r = self.right[idx].process(r, c);
            }
            frame[0] = l;
            frame[1] = r;
        }
    }
}

pub const SPECTRUM_BANDS: usize = 32;
const FFT_SIZE: usize = 2048;

/// Computes 32 logarithmic FFT spectrum bands from interleaved audio.
pub struct SpectrumAnalyzer {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    ring: Vec<f32>,
    ring_pos: usize,
    input: Vec<f32>,
    spectrum: Vec<realfft::num_complex::Complex<f32>>,
    bands: [f32; SPECTRUM_BANDS],
    frames_since_fft: usize,
}

impl SpectrumAnalyzer {
    pub fn new() -> Self {
        let mut planner = RealFftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(FFT_SIZE);
        let spectrum = fft.make_output_vec();
        let window: Vec<f32> = (0..FFT_SIZE)
            .map(|i| 0.5 * (1.0 - (2.0 * PI * i as f32 / (FFT_SIZE - 1) as f32).cos()))
            .collect();
        Self {
            fft,
            window,
            ring: vec![0.0; FFT_SIZE],
            ring_pos: 0,
            input: vec![0.0; FFT_SIZE],
            spectrum,
            bands: [0.0; SPECTRUM_BANDS],
            frames_since_fft: 0,
        }
    }

    pub fn reset(&mut self) {
        self.ring.fill(0.0);
        self.bands.fill(0.0);
        self.frames_since_fft = 0;
    }

    /// Feeds interleaved samples (`channels` >= 1) and returns updated 32 normalized log bands.
    pub fn push_interleaved(&mut self, samples: &[f32], channels: usize, sample_rate: u32) -> [f32; SPECTRUM_BANDS] {
        const FFT_HOP_FRAMES: usize = 768;
        let ch = channels.max(1);
        let mut pushed_frames = 0_usize;
        for frame in samples.chunks_exact(ch) {
            let mono = if ch >= 2 {
                0.5 * (frame[0] + frame[1])
            } else {
                frame[0]
            };
            self.ring[self.ring_pos] = mono;
            self.ring_pos = (self.ring_pos + 1) % FFT_SIZE;
            pushed_frames += 1;
        }
        self.frames_since_fft += pushed_frames;
        if self.frames_since_fft < FFT_HOP_FRAMES {
            return self.bands;
        }
        self.frames_since_fft = 0;

        for i in 0..FFT_SIZE {
            let idx = (self.ring_pos + i) % FFT_SIZE;
            self.input[i] = self.ring[idx] * self.window[i];
        }

        let _ = self.fft.process(&mut self.input, &mut self.spectrum);

        let nyquist = (sample_rate.max(8000) as f32) * 0.5;
        let min_freq = 30.0_f32;
        let max_freq = nyquist.min(18_000.0);
        let bin_hz = sample_rate.max(8000) as f32 / FFT_SIZE as f32;

        for b in 0..SPECTRUM_BANDS {
            let f0 = min_freq * (max_freq / min_freq).powf(b as f32 / SPECTRUM_BANDS as f32);
            let f1 = min_freq * (max_freq / min_freq).powf((b + 1) as f32 / SPECTRUM_BANDS as f32);
            let bin0 = ((f0 / bin_hz).floor() as usize).clamp(1, self.spectrum.len() - 1);
            let bin1 = ((f1 / bin_hz).ceil() as usize).clamp(bin0 + 1, self.spectrum.len());

            let mut max_mag = 0.0_f32;
            for c in &self.spectrum[bin0..bin1] {
                let mag = c.norm() / (FFT_SIZE as f32 * 0.25);
                if mag > max_mag {
                    max_mag = mag;
                }
            }
            let db = 20.0 * (max_mag.max(1e-6)).log10();
            let norm = ((db + 64.0) / 64.0).clamp(0.0, 1.0);
            // Fast attack, smooth decay
            if norm >= self.bands[b] {
                self.bands[b] = norm;
            } else {
                self.bands[b] = self.bands[b] * 0.78 + norm * 0.22;
            }
        }
        self.bands
    }
}

impl Default for SpectrumAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackCrossfadeConfig {
    pub enabled: bool,
    pub duration_ms: u32,
    pub skip_same_album: bool,
}

impl Default for TrackCrossfadeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            duration_ms: 3000,
            skip_same_album: true,
        }
    }
}

/// Equal-power crossfade gains `(fade_out, fade_in)` for normalized progress `t` in `[0, 1]`.
pub fn equal_power_gains(t: f32) -> (f32, f32) {
    let clamped = t.clamp(0.0, 1.0);
    let angle = clamped * std::f32::consts::FRAC_PI_2;
    (angle.cos(), angle.sin())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CrossfeedConfig {
    pub enabled: bool,
    pub cutoff_hz: f32,
    pub feed_db: f32,
}

impl Default for CrossfeedConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            cutoff_hz: 700.0,
            feed_db: 4.5,
        }
    }
}

/// Bauer stereophonic-to-binaural (BS2B-style) headphone crossfeed filter.
///
/// Uses the identity `out_L = in_L - lpf(in_L) + lpf(in_R)` with DC crossfeed gain
/// `k / (1 + k)` where `k = 10^(-feed_db / 20)`. Mono signals cancel cleanly with
/// zero tonal coloration while stereo separation tapers smoothly below `cutoff_hz`.
pub struct CrossfeedDsp {
    sample_rate: u32,
    config: CrossfeedConfig,
    x_pole: f32,
    cross_gain: f32,
    lp_l: f32,
    lp_r: f32,
}

impl CrossfeedDsp {
    pub fn config(&self) -> &CrossfeedConfig {
        &self.config
    }

    pub fn new(sample_rate: u32, config: CrossfeedConfig) -> Self {
        let mut dsp = Self {
            sample_rate: sample_rate.max(8000),
            config: config.clone(),
            x_pole: 0.0,
            cross_gain: 0.0,
            lp_l: 0.0,
            lp_r: 0.0,
        };
        dsp.recompute(config);
        dsp
    }

    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        self.sample_rate = sample_rate.max(8000);
        let cfg = self.config.clone();
        self.recompute(cfg);
    }

    pub fn recompute(&mut self, config: CrossfeedConfig) {
        let fc = config.cutoff_hz.clamp(200.0, 2000.0);
        let feed_db = config.feed_db.clamp(1.0, 15.0);
        let k = 10.0_f32.powf(-feed_db / 20.0);
        self.cross_gain = k / (1.0 + k);
        self.x_pole = (-2.0 * PI * fc / self.sample_rate as f32).exp();
        self.config = config;
    }

    pub fn reset(&mut self) {
        self.lp_l = 0.0;
        self.lp_r = 0.0;
    }

    pub fn process_stereo_interleaved(&mut self, samples: &mut [f32]) {
        if !self.config.enabled {
            return;
        }
        let a = (1.0 - self.x_pole) * self.cross_gain;
        let x = self.x_pole;
        for frame in samples.as_chunks_mut::<2>().0 {
            let in_l = frame[0];
            let in_r = frame[1];
            self.lp_l = a * in_l + x * self.lp_l;
            self.lp_r = a * in_r + x * self.lp_r;
            frame[0] = in_l - self.lp_l + self.lp_r;
            frame[1] = in_r - self.lp_r + self.lp_l;
        }
    }
}

/// Transparent soft-clipping peak limiter active above -0.5 dBFS.
pub struct LimiterDsp {
    pub enabled: bool,
}

impl LimiterDsp {
    pub fn new(enabled: bool) -> Self {
        Self { enabled }
    }

    pub fn process_stereo_interleaved(&self, samples: &mut [f32]) {
        if !self.enabled {
            return;
        }
        const THRESHOLD: f32 = 0.944_060_9; // -0.5 dBFS
        const HEADROOM: f32 = 0.995 - THRESHOLD;
        for s in samples.iter_mut() {
            let abs = s.abs();
            if abs > THRESHOLD {
                let over = (abs - THRESHOLD) / HEADROOM;
                let shaped = THRESHOLD + HEADROOM * over.tanh();
                *s = shaped.copysign(*s);
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DspKind {
    Crossfeed,
    Equalizer,
    ParametricEq,
    SkipSilence,
    Downmix,
    Limiter,
}

impl DspKind {
    pub const DEFAULT_ORDER: [Self; 6] = [
        Self::Crossfeed,
        Self::Equalizer,
        Self::ParametricEq,
        Self::SkipSilence,
        Self::Downmix,
        Self::Limiter,
    ];

    pub fn ensure_complete(order: &mut Vec<Self>) {
        if !order.contains(&Self::ParametricEq) {
            if let Some(pos) = order.iter().position(|k| *k == Self::Equalizer) {
                order.insert(pos + 1, Self::ParametricEq);
            } else {
                order.push(Self::ParametricEq);
            }
        }
        for k in Self::DEFAULT_ORDER {
            if !order.contains(&k) {
                order.push(k);
            }
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Crossfeed => "BS2B Crossfeed",
            Self::Equalizer => "10-Band Equalizer",
            Self::ParametricEq => "Parametric EQ (AutoEQ)",
            Self::SkipSilence => "Skip Silence",
            Self::Downmix => "Channel Mixer / Downmix",
            Self::Limiter => "Soft Peak Limiter",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkipSilenceConfig {
    pub enabled: bool,
    pub threshold_db: f32,
    pub min_silence_ms: u32,
}

impl Default for SkipSilenceConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold_db: -48.0,
            min_silence_ms: 400,
        }
    }
}

pub struct SkipSilenceDsp {
    sample_rate: u32,
    config: SkipSilenceConfig,
    threshold_linear: f32,
    min_frames: usize,
    silent_run_frames: usize,
}

impl SkipSilenceDsp {
    pub fn config(&self) -> &SkipSilenceConfig {
        &self.config
    }

    pub fn new(sample_rate: u32, config: SkipSilenceConfig) -> Self {
        let mut d = Self {
            sample_rate: sample_rate.max(8000),
            config: config.clone(),
            threshold_linear: 0.0,
            min_frames: 1,
            silent_run_frames: 0,
        };
        d.recompute(config);
        d
    }

    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        self.sample_rate = sample_rate.max(8000);
        let cfg = self.config.clone();
        self.recompute(cfg);
    }

    pub fn recompute(&mut self, config: SkipSilenceConfig) {
        let db = config.threshold_db.clamp(-80.0, -12.0);
        self.threshold_linear = 10.0_f32.powf(db / 20.0);
        let ms = config.min_silence_ms.clamp(50, 5000) as usize;
        self.min_frames = ((self.sample_rate as usize * ms) / 1000).max(1);
        self.config = config;
    }

    pub fn reset(&mut self) {
        self.silent_run_frames = 0;
    }

    pub fn process_stereo_vec(&mut self, samples: &mut Vec<f32>) {
        if !self.config.enabled || samples.len() < 2 {
            return;
        }
        let thresh = self.threshold_linear;
        let min_frames = self.min_frames;
        let pair_len = samples.len() / 2;
        let mut write = 0_usize;
        for read in 0..pair_len {
            let l = samples[read * 2];
            let r = samples[read * 2 + 1];
            let amp = l.abs().max(r.abs());
            if amp <= thresh {
                self.silent_run_frames = self.silent_run_frames.saturating_add(1);
                if self.silent_run_frames > min_frames {
                    continue;
                }
            } else {
                self.silent_run_frames = 0;
            }
            samples[write * 2] = l;
            samples[write * 2 + 1] = r;
            write += 1;
        }
        samples.truncate(write * 2);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DownmixMode {
    #[default]
    Off,
    MonoFold,
    SwapChannels,
}

impl DownmixMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Stereo (Pass-through)",
            Self::MonoFold => "Mono Fold-down (L+R)/2",
            Self::SwapChannels => "Swap L / R",
        }
    }
}

pub struct DownmixDsp {
    pub mode: DownmixMode,
}

impl DownmixDsp {
    pub fn process_stereo_interleaved(&self, samples: &mut [f32]) {
        match self.mode {
            DownmixMode::Off => {}
            DownmixMode::MonoFold => {
                for frame in samples.as_chunks_mut::<2>().0 {
                    let m = 0.5 * (frame[0] + frame[1]);
                    frame[0] = m;
                    frame[1] = m;
                }
            }
            DownmixMode::SwapChannels => {
                for frame in samples.as_chunks_mut::<2>().0 {
                    frame.swap(0, 1);
                }
            }
        }
    }
}

/// Configurable, reorderable stereo DSP rack + ReplayGain scaling.
pub struct DspRack {
    pub order: Vec<DspKind>,
    pub eq: GraphicEq,
    pub parametric_eq: ParametricEqDsp,
    pub crossfeed: CrossfeedDsp,
    pub skip_silence: SkipSilenceDsp,
    pub downmix: DownmixDsp,
    pub limiter: LimiterDsp,
}

impl DspRack {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            order: DspKind::DEFAULT_ORDER.to_vec(),
            eq: GraphicEq::new(sample_rate, EqConfig::default()),
            parametric_eq: ParametricEqDsp::new(sample_rate, ParametricEqConfig::default()),
            crossfeed: CrossfeedDsp::new(sample_rate, CrossfeedConfig::default()),
            skip_silence: SkipSilenceDsp::new(sample_rate, SkipSilenceConfig::default()),
            downmix: DownmixDsp {
                mode: DownmixMode::Off,
            },
            limiter: LimiterDsp::new(false),
        }
    }

    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        self.eq.set_sample_rate(sample_rate);
        self.parametric_eq.set_sample_rate(sample_rate);
        self.crossfeed.set_sample_rate(sample_rate);
        self.skip_silence.set_sample_rate(sample_rate);
    }

    pub fn reset(&mut self) {
        self.eq.reset();
        self.parametric_eq.reset();
        self.crossfeed.reset();
        self.skip_silence.reset();
    }

    pub fn active_mask(&self) -> u32 {
        let mut mask = 0_u32;
        if self.crossfeed.config().enabled {
            mask |= 1 << 0;
        }
        if self.eq.config().enabled {
            mask |= 1 << 1;
        }
        if self.parametric_eq.config().enabled && !self.parametric_eq.config().bands.is_empty() {
            mask |= 1 << 2;
        }
        if self.skip_silence.config().enabled {
            mask |= 1 << 3;
        }
        if self.downmix.mode != DownmixMode::Off {
            mask |= 1 << 4;
        }
        if self.limiter.enabled {
            mask |= 1 << 5;
        }
        mask
    }

    /// Creates an identically configured rack with fresh filter states for an incoming crossfade track.
    pub fn clone_reset(&self, sample_rate: u32) -> Self {
        Self {
            order: self.order.clone(),
            eq: GraphicEq::new(sample_rate, self.eq.config().clone()),
            parametric_eq: ParametricEqDsp::new(sample_rate, self.parametric_eq.config().clone()),
            crossfeed: CrossfeedDsp::new(sample_rate, self.crossfeed.config().clone()),
            skip_silence: SkipSilenceDsp::new(sample_rate, self.skip_silence.config().clone()),
            downmix: DownmixDsp {
                mode: self.downmix.mode,
            },
            limiter: LimiterDsp::new(self.limiter.enabled),
        }
    }

    pub fn process_stereo_vec(&mut self, samples: &mut Vec<f32>, gain: f32) {
        let mut gain_applied = false;
        let apply_gain = |buf: &mut [f32]| {
            if (gain - 1.0).abs() > 1e-6 {
                for s in buf.iter_mut() {
                    *s *= gain;
                }
            }
        };

        for idx in 0..self.order.len() {
            match self.order[idx] {
                DspKind::Crossfeed => self.crossfeed.process_stereo_interleaved(samples),
                DspKind::Equalizer => self.eq.process_stereo_interleaved(samples),
                DspKind::ParametricEq => self.parametric_eq.process_stereo_interleaved(samples),
                DspKind::SkipSilence => self.skip_silence.process_stereo_vec(samples),
                DspKind::Downmix => self.downmix.process_stereo_interleaved(samples),
                DspKind::Limiter => {
                    if !gain_applied {
                        apply_gain(samples);
                        gain_applied = true;
                    }
                    self.limiter.process_stereo_interleaved(samples);
                }
            }
        }
        if !gain_applied {
            apply_gain(samples);
        }
    }

    pub fn process_stereo_interleaved(&mut self, samples: &mut [f32], gain: f32) {
        self.crossfeed.process_stereo_interleaved(samples);
        self.eq.process_stereo_interleaved(samples);
        self.parametric_eq.process_stereo_interleaved(samples);
        self.downmix.process_stereo_interleaved(samples);
        if (gain - 1.0).abs() > 1e-6 {
            for s in samples.iter_mut() {
                *s *= gain;
            }
        }
        self.limiter.process_stereo_interleaved(samples);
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

    #[test]
    fn spectrum_analyzer_detects_1khz_tone() {
        let mut spec = SpectrumAnalyzer::new();
        let samples: Vec<f32> = (0..FFT_SIZE)
            .flat_map(|i| {
                let t = i as f32 / 44100.0;
                let s = (t * 1000.0 * 2.0 * PI).sin() * 0.8;
                [s, s]
            })
            .collect();
        let bands = spec.push_interleaved(&samples, 2, 44100);
        let peak_band = bands
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(idx, _)| idx)
            .unwrap();
        // 1 kHz sits near the middle of 30 Hz..18 kHz log scale
        assert!((12..=22).contains(&peak_band), "peak_band={peak_band}");
    }

    #[test]
    fn crossfeed_preserves_mono_and_crosses_bass() {
        let mut xfeed = CrossfeedDsp::new(
            44100,
            CrossfeedConfig {
                enabled: true,
                cutoff_hz: 700.0,
                feed_db: 4.5,
            },
        );
        // Mono input should stay strictly mono with unity gain.
        let mut mono = vec![0.4_f32; 2048];
        xfeed.process_stereo_interleaved(&mut mono);
        assert!(mono.iter().all(|&s| (s - 0.4).abs() < 1e-5));

        xfeed.reset();
        // Pure left DC step should bleed partially into right channel.
        let mut left_only = vec![0.0_f32; 4096];
        for frame in left_only.as_chunks_mut::<2>().0 {
            frame[0] = 0.8;
        }
        xfeed.process_stereo_interleaved(&mut left_only);
        let last_r = left_only[left_only.len() - 1];
        assert!(last_r > 0.25 && last_r < 0.4, "last_r={last_r}");
    }

    #[test]
    fn soft_limiter_bounds_peaks_under_unity() {
        let limiter = LimiterDsp::new(true);
        let mut samples = vec![0.2, -0.5, 1.8, -2.5];
        limiter.process_stereo_interleaved(&mut samples);
        assert!((samples[0] - 0.2).abs() < 1e-6);
        assert!((samples[1] + 0.5).abs() < 1e-6);
        assert!(samples[2] > 0.94 && samples[2] < 1.0);
        assert!(samples[3] < -0.94 && samples[3] > -1.0);
    }

    #[test]
    fn skip_silence_and_downmix_behave_cleanly() {
        let mut skip = SkipSilenceDsp::new(
            10_000,
            SkipSilenceConfig {
                enabled: true,
                threshold_db: -40.0,
                min_silence_ms: 50, // 500 frames
            },
        );
        // 1000 silent frames + 100 loud frames
        let mut buf = vec![0.0_f32; 2000];
        for _ in 0..100 {
            buf.extend_from_slice(&[0.5, -0.5]);
        }
        skip.process_stereo_vec(&mut buf);
        // Should keep 500 allowed silence frames + 100 loud frames = 600 frames (1200 samples)
        assert_eq!(buf.len(), 1200);

        let downmix = DownmixDsp {
            mode: DownmixMode::MonoFold,
        };
        let mut lr = vec![0.8_f32, 0.2];
        downmix.process_stereo_interleaved(&mut lr);
        assert!((lr[0] - 0.5).abs() < 1e-6);
        assert!((lr[1] - 0.5).abs() < 1e-6);

        let swap = DownmixDsp {
            mode: DownmixMode::SwapChannels,
        };
        swap.process_stereo_interleaved(&mut lr);
        let mut asym = vec![0.9_f32, -0.3];
        swap.process_stereo_interleaved(&mut asym);
        assert!((asym[0] + 0.3).abs() < 1e-6);
        assert!((asym[1] - 0.9).abs() < 1e-6);
    }

    #[test]
    fn equal_power_crossfade_preserves_energy_and_bounds() {
        let cfg = TrackCrossfadeConfig::default();
        assert!(!cfg.enabled);
        assert_eq!(cfg.duration_ms, 3000);
        assert!(cfg.skip_same_album);

        let (g_out0, g_in0) = equal_power_gains(0.0);
        assert!((g_out0 - 1.0).abs() < 1e-6);
        assert!(g_in0.abs() < 1e-6);

        let (g_out_mid, g_in_mid) = equal_power_gains(0.5);
        let energy = g_out_mid * g_out_mid + g_in_mid * g_in_mid;
        assert!((energy - 1.0).abs() < 1e-5);

        let (g_out1, g_in1) = equal_power_gains(1.0);
        assert!(g_out1.abs() < 1e-6);
        assert!((g_in1 - 1.0).abs() < 1e-6);
    }

    #[test]
    fn autoeq_txt_parser_and_parametric_eq_behave_cleanly() {
        let sample = "\
Preamp: -6.4 dB
Filter 1: ON LSC Fc 105 Hz Gain 3.2 dB Q 0.71
Filter 2: ON PK Fc 2400 Hz Gain -4.5 dB Q 2.20
Filter 3: OFF PK Fc 5000 Hz Gain 2.0 dB Q 1.0
Filter 4: ON HSC Fc 9500 Hz Gain 1.8 dB Q 0.70
";
        let cfg = parse_autoeq_txt(sample).expect("parse autoeq");
        assert!((cfg.preamp_db + 6.4).abs() < 1e-4);
        assert_eq!(cfg.bands.len(), 4);
        assert_eq!(cfg.bands[0].kind, ParametricFilterKind::LowShelf);
        assert!(cfg.bands[0].enabled);
        assert!(!cfg.bands[2].enabled);
        assert_eq!(cfg.bands[3].kind, ParametricFilterKind::HighShelf);

        let mut peq = ParametricEqDsp::new(48000, cfg);
        let mut buf: Vec<f32> = (0..1024)
            .flat_map(|i| {
                let s = (i as f32 * 0.08).sin() * 0.4;
                [s, s]
            })
            .collect();
        peq.process_stereo_interleaved(&mut buf);
        assert!(buf.iter().all(|v| v.is_finite()));
    }
}

