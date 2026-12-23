use serde::{Deserialize, Serialize};
use std::f32::consts::PI;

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

#[cfg(test)]
mod tests {
    use super::*;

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
        let mut asym = vec![0.9_f32, -0.3];
        swap.process_stereo_interleaved(&mut asym);
        assert!((asym[0] + 0.3).abs() < 1e-6);
        assert!((asym[1] - 0.9).abs() < 1e-6);
    }
}

