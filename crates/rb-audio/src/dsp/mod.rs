mod effects;
mod eq;

pub use effects::{
    CrossfeedConfig, CrossfeedDsp, DownmixDsp, DownmixMode, LimiterDsp, SkipSilenceConfig,
    SkipSilenceDsp,
};
pub use eq::{
    EQ_BAND_CENTERS_HZ, EqConfig, GraphicEq, ParametricBand, ParametricEqConfig, ParametricEqDsp,
    ParametricFilterKind,
};

use serde::{Deserialize, Serialize};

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

