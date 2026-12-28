use realfft::{RealFftPlanner, RealToComplex};
use std::f32::consts::PI;
use std::sync::Arc;

pub const SPECTRUM_BANDS: usize = 32;
pub const WATERFALL_BINS: usize = 96;
const FFT_SIZE: usize = 2048;

/// Computes 32 logarithmic FFT spectrum bands and 96 linear waterfall bins from interleaved audio.
pub struct SpectrumAnalyzer {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    ring: Vec<f32>,
    ring_pos: usize,
    input: Vec<f32>,
    spectrum: Vec<realfft::num_complex::Complex<f32>>,
    bands: [f32; SPECTRUM_BANDS],
    waterfall: [f32; WATERFALL_BINS],
    bin_ranges: [(usize, usize); SPECTRUM_BANDS],
    wf_ranges: [(usize, usize); WATERFALL_BINS],
    cached_sample_rate: u32,
    frames_since_fft: usize,
    frames_since_wf: usize,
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
            waterfall: [0.0; WATERFALL_BINS],
            bin_ranges: [(1, 2); SPECTRUM_BANDS],
            wf_ranges: [(1, 2); WATERFALL_BINS],
            cached_sample_rate: 0,
            frames_since_fft: 0,
            frames_since_wf: 0,
        }
    }

    fn ensure_bin_ranges(&mut self, sample_rate: u32) {
        let sr = sample_rate.max(8000);
        if self.cached_sample_rate == sr {
            return;
        }
        self.cached_sample_rate = sr;
        let nyquist = (sr as f32) * 0.5;
        let min_freq = 30.0_f32;
        let max_freq = nyquist.min(18_000.0);
        let bin_hz = sr as f32 / FFT_SIZE as f32;
        let spec_len = self.spectrum.len();
        for b in 0..SPECTRUM_BANDS {
            let f0 = min_freq * (max_freq / min_freq).powf(b as f32 / SPECTRUM_BANDS as f32);
            let f1 =
                min_freq * (max_freq / min_freq).powf((b + 1) as f32 / SPECTRUM_BANDS as f32);
            let bin0 = ((f0 / bin_hz).floor() as usize).clamp(1, spec_len - 1);
            let bin1 = ((f1 / bin_hz).ceil() as usize).clamp(bin0 + 1, spec_len);
            self.bin_ranges[b] = (bin0, bin1);
        }

        let wf_max_hz = nyquist.min(24_000.0);
        for w in 0..WATERFALL_BINS {
            let f0 = (w as f32 / WATERFALL_BINS as f32) * wf_max_hz;
            let f1 = ((w + 1) as f32 / WATERFALL_BINS as f32) * wf_max_hz;
            let bin0 = ((f0 / bin_hz).floor() as usize).clamp(1, spec_len - 1);
            let bin1 = ((f1 / bin_hz).ceil() as usize).clamp(bin0 + 1, spec_len);
            self.wf_ranges[w] = (bin0, bin1);
        }
    }

    pub fn reset(&mut self) {
        self.ring.fill(0.0);
        self.bands.fill(0.0);
        self.waterfall.fill(0.0);
        self.frames_since_fft = 0;
        self.frames_since_wf = 0;
    }

    pub fn bands(&self) -> [f32; SPECTRUM_BANDS] {
        self.bands
    }

    pub fn waterfall(&self) -> [f32; WATERFALL_BINS] {
        self.waterfall
    }

    /// Feeds pre-mixed mono samples and returns updated bands + `true` if a new FFT hop completed.
    pub fn push_mono_step(
        &mut self,
        mono_samples: &[f32],
        sample_rate: u32,
    ) -> ([f32; SPECTRUM_BANDS], bool) {
        for &mono in mono_samples {
            self.ring[self.ring_pos] = mono;
            self.ring_pos = (self.ring_pos + 1) % FFT_SIZE;
        }
        self.finish_push_step(mono_samples.len(), sample_rate)
    }

    /// Feeds pre-mixed mono samples and returns updated 32 normalized log bands.
    pub fn push_mono(&mut self, mono_samples: &[f32], sample_rate: u32) -> [f32; SPECTRUM_BANDS] {
        self.push_mono_step(mono_samples, sample_rate).0
    }

    fn finish_push_step(
        &mut self,
        pushed_frames: usize,
        sample_rate: u32,
    ) -> ([f32; SPECTRUM_BANDS], bool) {
        // Run FFT on every >=128-frame (~2.9 ms) UI hop so 120/144 Hz visualizers never skip frames,
        // while keeping waterfall column emission at 512-frame (~11 ms) steps.
        const FFT_HOP_FRAMES: usize = 128;
        const WATERFALL_HOP_FRAMES: usize = 512;
        self.frames_since_fft += pushed_frames;
        self.frames_since_wf += pushed_frames;
        if self.frames_since_fft < FFT_HOP_FRAMES {
            return (self.bands, false);
        }
        self.frames_since_fft = 0;

        let split = FFT_SIZE - self.ring_pos;
        for (dst, (&sample, &win)) in self.input[..split]
            .iter_mut()
            .zip(self.ring[self.ring_pos..].iter().zip(self.window[..split].iter()))
        {
            *dst = sample * win;
        }
        for (dst, (&sample, &win)) in self.input[split..]
            .iter_mut()
            .zip(self.ring[..self.ring_pos].iter().zip(self.window[split..].iter()))
        {
            *dst = sample * win;
        }

        if let Err(e) = self.fft.process(&mut self.input, &mut self.spectrum) {
            tracing::warn!("Spectrum FFT process failed: {e}");
        }
        self.ensure_bin_ranges(sample_rate);

        // Hann window coherent gain is 0.5 and ENBW is ~1.5 bins; sum band power so broadband music
        // energy in upper bands reads accurately alongside tonal peaks without pre-smoothing lag.
        const HANN_ENBW: f32 = 1.5;
        let inv_scale = 1.0 / (FFT_SIZE as f32 * 0.25);
        for b in 0..SPECTRUM_BANDS {
            let (bin0, bin1) = self.bin_ranges[b];

            let mut sum_mag_sqr = 0.0_f32;
            for c in &self.spectrum[bin0..bin1] {
                sum_mag_sqr += c.norm_sqr();
            }
            let rms_mag = (sum_mag_sqr / HANN_ENBW).sqrt() * inv_scale;
            // Mild high-band perceptual tilt (+0.6 dB -> +5 dB) + calibrated -54..-6 dB window
            // so ReplayGain/mastered music swings across the full meter height cleanly.
            let tilt_db = (b as f32 / (SPECTRUM_BANDS - 1) as f32) * 5.0;
            let db = 20.0 * (rms_mag.max(1e-6)).log10() + tilt_db;
            let norm = ((db + 54.0) / 48.0).clamp(0.0, 1.0).powf(1.12);
            self.bands[b] = norm;
        }

        let wf_step = self.frames_since_wf >= WATERFALL_HOP_FRAMES;
        if wf_step {
            self.frames_since_wf = 0;
            // Raw linear waterfall slice (0 .. nyquist.min(24kHz), -90..0 dB) for crisp cutoff visibility
            for w in 0..WATERFALL_BINS {
                let (bin0, bin1) = self.wf_ranges[w];
                let mut max_mag_sqr = 0.0_f32;
                for c in &self.spectrum[bin0..bin1] {
                    max_mag_sqr = max_mag_sqr.max(c.norm_sqr());
                }
                let max_mag = max_mag_sqr.sqrt() * inv_scale;
                let db = 20.0 * (max_mag.max(1e-6)).log10();
                self.waterfall[w] = ((db + 90.0) / 90.0).clamp(0.0, 1.0);
            }
        }

        (self.bands, wf_step)
    }
}

impl Default for SpectrumAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spectrum_analyzer_detects_1khz_tone() {
        let mut spec = SpectrumAnalyzer::new();
        let samples: Vec<f32> = (0..FFT_SIZE)
            .map(|i| {
                let t = i as f32 / 44100.0;
                (t * 1000.0 * 2.0 * PI).sin() * 0.8
            })
            .collect();
        let bands = spec.push_mono(&samples, 44100);
        let peak_band = bands
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(idx, _)| idx)
            .unwrap();
        // 1 kHz sits near the middle of 30 Hz..18 kHz log scale
        assert!((12..=22).contains(&peak_band), "peak_band={peak_band}");
        let wf = spec.waterfall();
        let wf_peak = wf
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(idx, _)| idx)
            .unwrap();
        // 1 kHz out of 22.05 kHz Nyquist sits in lower ~4% of linear waterfall bins
        assert!((2..=8).contains(&wf_peak), "wf_peak={wf_peak}");
    }
}

