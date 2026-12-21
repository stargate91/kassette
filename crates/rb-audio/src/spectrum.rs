use realfft::{RealFftPlanner, RealToComplex};
use std::f32::consts::PI;
use std::sync::Arc;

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
    bin_ranges: [(usize, usize); SPECTRUM_BANDS],
    cached_sample_rate: u32,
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
            bin_ranges: [(1, 2); SPECTRUM_BANDS],
            cached_sample_rate: 0,
            frames_since_fft: 0,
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
    }

    pub fn reset(&mut self) {
        self.ring.fill(0.0);
        self.bands.fill(0.0);
        self.frames_since_fft = 0;
    }

    /// Feeds interleaved samples (`channels` >= 1) and returns updated 32 normalized log bands.
    pub fn push_interleaved(
        &mut self,
        samples: &[f32],
        channels: usize,
        sample_rate: u32,
    ) -> [f32; SPECTRUM_BANDS] {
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
        self.finish_push(pushed_frames, sample_rate)
    }

    /// Feeds pre-mixed mono samples and returns updated 32 normalized log bands.
    pub fn push_mono(&mut self, mono_samples: &[f32], sample_rate: u32) -> [f32; SPECTRUM_BANDS] {
        for &mono in mono_samples {
            self.ring[self.ring_pos] = mono;
            self.ring_pos = (self.ring_pos + 1) % FFT_SIZE;
        }
        self.finish_push(mono_samples.len(), sample_rate)
    }

    fn finish_push(&mut self, pushed_frames: usize, sample_rate: u32) -> [f32; SPECTRUM_BANDS] {
        const FFT_HOP_FRAMES: usize = 512;
        self.frames_since_fft += pushed_frames;
        if self.frames_since_fft < FFT_HOP_FRAMES {
            return self.bands;
        }
        self.frames_since_fft = 0;

        for i in 0..FFT_SIZE {
            let idx = (self.ring_pos + i) % FFT_SIZE;
            self.input[i] = self.ring[idx] * self.window[i];
        }

        if let Err(e) = self.fft.process(&mut self.input, &mut self.spectrum) {
            tracing::warn!("Spectrum FFT process failed: {e}");
        }
        self.ensure_bin_ranges(sample_rate);

        for b in 0..SPECTRUM_BANDS {
            let (bin0, bin1) = self.bin_ranges[b];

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

#[cfg(test)]
mod tests {
    use super::*;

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
}

