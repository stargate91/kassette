use rb_audio::{SPECTRUM_BANDS, SharedPlaybackMetrics, SpectrumAnalyzer};
use serde::{Deserialize, Serialize};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SpectrumStyle {
    #[default]
    SegmentedBars,
    SmoothCurve,
    MirroredBars,
    GlowBars,
    RadialRing,
}

impl SpectrumStyle {
    pub const ALL: [Self; 5] = [
        Self::SegmentedBars,
        Self::SmoothCurve,
        Self::MirroredBars,
        Self::GlowBars,
        Self::RadialRing,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::SegmentedBars => crate::i18n::t("enums.spectrum_segmented"),
            Self::SmoothCurve => crate::i18n::t("enums.spectrum_smooth"),
            Self::MirroredBars => crate::i18n::t("enums.spectrum_mirrored"),
            Self::GlowBars => crate::i18n::t("enums.spectrum_glow"),
            Self::RadialRing => crate::i18n::t("enums.spectrum_radial"),
        }
    }

    pub(crate) fn is_radial(self) -> bool {
        matches!(self, Self::RadialRing)
    }
}

pub(crate) struct SpectrumVisualState {
    pub(crate) smoothed: [f32; SPECTRUM_BANDS],
    pub(crate) peaks: [f32; SPECTRUM_BANDS],
    pub(crate) hold_timers: [f32; SPECTRUM_BANDS],
    pub(crate) bass_energy: f32,
    pub(crate) last_update: Option<Instant>,
}

impl Default for SpectrumVisualState {
    fn default() -> Self {
        Self {
            smoothed: [0.0; SPECTRUM_BANDS],
            peaks: [0.0; SPECTRUM_BANDS],
            hold_timers: [0.0; SPECTRUM_BANDS],
            bass_energy: 0.0,
            last_update: None,
        }
    }
}

impl SpectrumVisualState {
    pub(crate) fn sync_frame(&mut self, raw: &[f32; SPECTRUM_BANDS], now: Instant) {
        let dt = self
            .last_update
            .map(|prev| (now - prev).as_secs_f32())
            .unwrap_or(1.0 / 60.0);
        self.last_update = Some(now);
        self.step(raw, dt);
    }

    pub(crate) fn step(&mut self, raw: &[f32; SPECTRUM_BANDS], dt: f32) {
        let dt = dt.clamp(0.001, 0.1);
        let alpha_up = 1.0 - (-dt * 28.0).exp();
        let alpha_down = 1.0 - (-dt * 9.0).exp();

        for (i, &raw_val) in raw.iter().enumerate() {
            let target = raw_val.clamp(0.0, 1.0);
            let cur = self.smoothed[i];
            let alpha = if target >= cur { alpha_up } else { alpha_down };
            let next = (cur + (target - cur) * alpha).clamp(0.0, 1.0);
            self.smoothed[i] = next;

            if next >= self.peaks[i] {
                self.peaks[i] = next;
                self.hold_timers[i] = 0.35;
            } else if self.hold_timers[i] > 0.0 {
                self.hold_timers[i] = (self.hold_timers[i] - dt).max(0.0);
            } else {
                self.peaks[i] = (self.peaks[i] - dt * 0.65).max(next);
            }
        }

        // Low-frequency energy across the first 4 bands with gentle noise-floor rolloff
        // so reactive glow tracks bass smoothly without binary gating chatter.
        let weighted_low = 0.35 * self.smoothed[0]
            + 0.30 * self.smoothed[1]
            + 0.22 * self.smoothed[2]
            + 0.13 * self.smoothed[3];
        let target_bass = ((weighted_low - 0.015) / 0.62)
            .clamp(0.0, 1.0)
            .powf(0.85);
        let bass_alpha = if target_bass >= self.bass_energy {
            1.0 - (-dt * 18.0).exp()
        } else {
            1.0 - (-dt * 5.5).exp()
        };
        self.bass_energy = (self.bass_energy + (target_bass - self.bass_energy) * bass_alpha)
            .clamp(0.0, 1.0);
        if self.bass_energy < 0.001 && target_bass == 0.0 {
            self.bass_energy = 0.0;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum VuMeterStyle {
    #[default]
    DigitalAndScope,
    AnalogNeedles,
}

impl VuMeterStyle {
    pub fn label(self) -> &'static str {
        match self {
            Self::DigitalAndScope => crate::i18n::t("vumeter.digital_scope"),
            Self::AnalogNeedles => crate::i18n::t("vumeter.analog_vu"),
        }
    }
}

#[derive(Default)]
pub(crate) struct VuBallistics {
    pub(crate) needle_l: f32,
    pub(crate) needle_r: f32,
    pub(crate) last_update: Option<Instant>,
}

impl VuBallistics {
    pub(crate) fn step(&mut self, rms_l: f32, rms_r: f32, dt: f32) {
        let dt = dt.clamp(0.001, 0.1);
        let to_vu_norm = |rms: f32| -> f32 {
            let db = if rms <= 1e-5 { -40.0 } else { 20.0 * rms.log10() };
            // VU scale: -20 dB..+3 dB mapped onto 0.0..1.0 (with 0 dBFS near 0.87)
            ((db + 23.0) / 23.0).clamp(0.0, 1.0)
        };
        let target_l = to_vu_norm(rms_l);
        let target_r = to_vu_norm(rms_r);
        let alpha_up = 1.0 - (-dt * 16.0).exp();
        let alpha_dn = 1.0 - (-dt * 7.5).exp();
        self.needle_l +=
            (target_l - self.needle_l) * if target_l >= self.needle_l { alpha_up } else { alpha_dn };
        self.needle_r +=
            (target_r - self.needle_r) * if target_r >= self.needle_r { alpha_up } else { alpha_dn };
    }
}

/// Owns spectrum/VU visualization settings, DSP analysis buffers, and animation ballistics.
pub(crate) struct VisualizerState {
    pub(crate) spectrum_style: SpectrumStyle,
    pub(crate) spectrum_visual: SpectrumVisualState,
    pub(crate) spectrum_analyzer: SpectrumAnalyzer,
    pub(crate) spectrum_cursor: u64,
    pub(crate) spectrum_scratch: Vec<f32>,
    pub(crate) vu_meter_style: VuMeterStyle,
    pub(crate) vu_ballistics: VuBallistics,
}

impl VisualizerState {
    pub(crate) fn new(spectrum_style: SpectrumStyle, vu_meter_style: VuMeterStyle) -> Self {
        Self {
            spectrum_style,
            spectrum_visual: SpectrumVisualState::default(),
            spectrum_analyzer: SpectrumAnalyzer::new(),
            spectrum_cursor: 0,
            spectrum_scratch: Vec::with_capacity(2048),
            vu_meter_style,
            vu_ballistics: VuBallistics::default(),
        }
    }

    pub(crate) fn sync_spectrum(
        &mut self,
        metrics: &SharedPlaybackMetrics,
        is_playing: bool,
        needs_spectrum: bool,
        mini_mode: bool,
    ) {
        if needs_spectrum && !mini_mode {
            let raw_spec = if is_playing {
                metrics.drain_spectrum_samples(&mut self.spectrum_cursor, &mut self.spectrum_scratch);
                if self.spectrum_scratch.is_empty() {
                    self.spectrum_visual.smoothed
                } else {
                    self.spectrum_analyzer
                        .push_mono(&self.spectrum_scratch, metrics.output_sample_rate())
                }
            } else {
                [0.0; SPECTRUM_BANDS]
            };
            self.spectrum_visual.sync_frame(&raw_spec, Instant::now());
        } else if self.spectrum_visual.bass_energy > 0.0 {
            self.spectrum_visual
                .sync_frame(&[0.0; SPECTRUM_BANDS], Instant::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spectrum_visual_state_tracks_and_holds_peaks() {
        let mut st = SpectrumVisualState::default();
        let mut raw = [0.0_f32; SPECTRUM_BANDS];
        raw[4] = 0.9;
        for _ in 0..8 {
            st.step(&raw, 0.016);
        }
        assert!(st.smoothed[4] > 0.75);
        let peak_after_burst = st.peaks[4];
        assert!(peak_after_burst >= st.smoothed[4]);

        raw[4] = 0.0;
        st.step(&raw, 0.05);
        // Peak stays held during 0.35s hold window even as smoothed bar falls
        assert_eq!(st.peaks[4], peak_after_burst);
        assert!(st.smoothed[4] < peak_after_burst);
    }

    #[test]
    fn bass_energy_tracks_low_bands_and_decays_to_zero() {
        let mut st = SpectrumVisualState::default();
        let mut bass_hit = [0.0_f32; SPECTRUM_BANDS];
        bass_hit[0] = 0.95;
        bass_hit[1] = 0.85;
        bass_hit[2] = 0.70;
        for _ in 0..10 {
            st.step(&bass_hit, 0.016);
        }
        assert!(st.bass_energy > 0.65, "expected high bass energy, got {}", st.bass_energy);

        let silence = [0.0_f32; SPECTRUM_BANDS];
        for _ in 0..120 {
            st.step(&silence, 0.016);
        }
        assert!(st.bass_energy < 0.02, "expected bass energy decay, got {}", st.bass_energy);
    }
}

