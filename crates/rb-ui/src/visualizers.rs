use crate::spectrogram_palette::SpectrogramPalette;
use eframe::egui::{Color32, ColorImage, TextureHandle, TextureOptions};
use rb_audio::{SPECTRUM_BANDS, SharedPlaybackMetrics, SpectrumAnalyzer, WATERFALL_BINS};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::time::Instant;

pub(crate) const WATERFALL_COLS: usize = 180;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisualizerCategory {
    Spectrum,
    Meters,
    Phase,
}

impl VisualizerCategory {
    pub const ALL: [Self; 3] = [Self::Spectrum, Self::Meters, Self::Phase];

    pub fn label(self) -> &'static str {
        match self {
            Self::Spectrum => crate::i18n::t("visualizer.cat_spectrum"),
            Self::Meters => crate::i18n::t("visualizer.cat_meters"),
            Self::Phase => crate::i18n::t("visualizer.cat_phase"),
        }
    }

    pub fn modes(self) -> &'static [VisualizerMode] {
        match self {
            Self::Spectrum => &VisualizerMode::SPECTRUM_MODES,
            Self::Meters => &VisualizerMode::METER_MODES,
            Self::Phase => &VisualizerMode::PHASE_MODES,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum VisualizerMode {
    #[default]
    SegmentedBars,
    SmoothCurve,
    MirroredBars,
    GlowBars,
    RadialRing,
    Waterfall,
    DigitalAndScope,
    AnalogNeedles,
    PhaseScope,
}

impl VisualizerMode {
    pub const SPECTRUM_MODES: [Self; 6] = [
        Self::SegmentedBars,
        Self::SmoothCurve,
        Self::MirroredBars,
        Self::GlowBars,
        Self::RadialRing,
        Self::Waterfall,
    ];

    pub const METER_MODES: [Self; 2] = [Self::AnalogNeedles, Self::DigitalAndScope];

    pub const PHASE_MODES: [Self; 1] = [Self::PhaseScope];

    pub fn category(self) -> VisualizerCategory {
        match self {
            Self::SegmentedBars
            | Self::SmoothCurve
            | Self::MirroredBars
            | Self::GlowBars
            | Self::RadialRing
            | Self::Waterfall => VisualizerCategory::Spectrum,
            Self::DigitalAndScope | Self::AnalogNeedles => VisualizerCategory::Meters,
            Self::PhaseScope => VisualizerCategory::Phase,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::SegmentedBars => crate::i18n::t("visualizer.spectrum_segmented"),
            Self::SmoothCurve => crate::i18n::t("visualizer.spectrum_smooth"),
            Self::MirroredBars => crate::i18n::t("visualizer.spectrum_mirrored"),
            Self::GlowBars => crate::i18n::t("visualizer.spectrum_glow"),
            Self::RadialRing => crate::i18n::t("visualizer.spectrum_radial"),
            Self::Waterfall => crate::i18n::t("visualizer.spectrum_waterfall"),
            Self::DigitalAndScope => crate::i18n::t("visualizer.digital_scope"),
            Self::AnalogNeedles => crate::i18n::t("visualizer.analog_vu"),
            Self::PhaseScope => crate::i18n::t("visualizer.phase_scope"),
        }
    }

    pub(crate) fn is_spectrum(self) -> bool {
        self.category() == VisualizerCategory::Spectrum
    }

    pub(crate) fn needs_scope(self) -> bool {
        matches!(self, Self::DigitalAndScope | Self::PhaseScope)
    }

    pub(crate) fn is_radial(self) -> bool {
        matches!(self, Self::RadialRing)
    }

    pub(crate) fn is_waterfall(self) -> bool {
        matches!(self, Self::Waterfall)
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

/// Owns unified visualizer settings, DSP analysis buffers, and animation ballistics.
pub(crate) struct WaterfallState {
    columns: VecDeque<[f32; WATERFALL_BINS]>,
    pub(crate) sample_rate: u32,
    dirty: bool,
    pub(crate) texture: Option<TextureHandle>,
}

impl Default for WaterfallState {
    fn default() -> Self {
        Self {
            columns: VecDeque::with_capacity(WATERFALL_COLS),
            sample_rate: 44_100,
            dirty: true,
            texture: None,
        }
    }
}

impl WaterfallState {
    pub(crate) fn push_column(&mut self, slice: [f32; WATERFALL_BINS], sample_rate: u32) {
        if self.columns.len() >= WATERFALL_COLS {
            self.columns.pop_front();
        }
        self.columns.push_back(slice);
        if sample_rate > 0 {
            self.sample_rate = sample_rate;
        }
        self.dirty = true;
    }

    pub(crate) fn ensure_texture(
        &mut self,
        ctx: &eframe::egui::Context,
        accent: Color32,
    ) -> Option<&TextureHandle> {
        if !self.dirty && self.texture.is_some() {
            return self.texture.as_ref();
        }
        let w = WATERFALL_COLS;
        let h = WATERFALL_BINS;
        let mut pixels = vec![Color32::from_rgb(4, 4, 12); w * h];
        let pad = w.saturating_sub(self.columns.len());
        for (col_idx, col) in self.columns.iter().enumerate() {
            let x = pad + col_idx;
            for (bin_idx, &val) in col.iter().enumerate() {
                let y = h - 1 - bin_idx;
                pixels[y * w + x] = SpectrogramPalette::SpekClassic.map_norm(val, accent);
            }
        }
        let img = ColorImage::new([w, h], pixels);
        match self.texture {
            Some(ref mut tex) => tex.set(img, TextureOptions::LINEAR),
            None => {
                self.texture = Some(ctx.load_texture(
                    "kassette_live_waterfall",
                    img,
                    TextureOptions::LINEAR,
                ));
            }
        }
        self.dirty = false;
        self.texture.as_ref()
    }
}

#[derive(Default)]
pub(crate) struct PhaseScopeState {
    pub(crate) trail: VecDeque<Vec<(f32, f32)>>,
    pub(crate) correlation: f32,
}

impl PhaseScopeState {
    pub(crate) fn push_frame(&mut self, left: &[f32], right: &[f32]) {
        if self.trail.len() >= 4 {
            self.trail.pop_front();
        }
        let pts: Vec<(f32, f32)> = left.iter().copied().zip(right.iter().copied()).collect();
        let inst_corr = stereo_correlation(left, right);
        self.correlation = self.correlation * 0.78 + inst_corr * 0.22;
        self.trail.push_back(pts);
    }
}

/// Computes normalized stereo phase correlation in `[-1.0, +1.0]` (`+1` = mono/in-phase, `-1` = out of phase).
pub(crate) fn stereo_correlation(left: &[f32], right: &[f32]) -> f32 {
    let mut sum_lr = 0.0_f64;
    let mut sum_ll = 0.0_f64;
    let mut sum_rr = 0.0_f64;
    for (&l, &r) in left.iter().zip(right.iter()) {
        let lf = l as f64;
        let rf = r as f64;
        sum_lr += lf * rf;
        sum_ll += lf * lf;
        sum_rr += rf * rf;
    }
    let denom = (sum_ll * sum_rr).sqrt();
    if denom <= 1e-12 {
        1.0
    } else {
        (sum_lr / denom).clamp(-1.0, 1.0) as f32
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

/// Owns unified visualizer settings, DSP analysis buffers, and animation ballistics.
pub(crate) struct VisualizerState {
    pub(crate) mode: VisualizerMode,
    pub(crate) spectrum_visual: SpectrumVisualState,
    pub(crate) spectrum_analyzer: SpectrumAnalyzer,
    pub(crate) spectrum_cursor: u64,
    pub(crate) spectrum_scratch: Vec<f32>,
    pub(crate) waterfall: WaterfallState,
    pub(crate) vu_ballistics: VuBallistics,
    pub(crate) phase_scope: PhaseScopeState,
}

impl VisualizerState {
    pub(crate) fn new(mode: VisualizerMode) -> Self {
        Self {
            mode,
            spectrum_visual: SpectrumVisualState::default(),
            spectrum_analyzer: SpectrumAnalyzer::new(),
            spectrum_cursor: 0,
            spectrum_scratch: Vec::with_capacity(2048),
            waterfall: WaterfallState::default(),
            vu_ballistics: VuBallistics::default(),
            phase_scope: PhaseScopeState::default(),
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
            let sr = metrics.output_sample_rate();
            let raw_spec = if is_playing {
                metrics.drain_spectrum_samples(&mut self.spectrum_cursor, &mut self.spectrum_scratch);
                if self.spectrum_scratch.is_empty() {
                    self.spectrum_visual.smoothed
                } else {
                    let (bands, step_done) = self
                        .spectrum_analyzer
                        .push_mono_step(&self.spectrum_scratch, sr);
                    if step_done {
                        self.waterfall
                            .push_column(self.spectrum_analyzer.waterfall(), sr);
                    }
                    bands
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

    #[test]
    fn stereo_correlation_distinguishes_mono_from_inverted_phase() {
        let mono_l = [0.5_f32, -0.3, 0.8, -0.4];
        let mono_r = [0.5_f32, -0.3, 0.8, -0.4];
        let inv_r = [-0.5_f32, 0.3, -0.8, 0.4];
        assert!((stereo_correlation(&mono_l, &mono_r) - 1.0).abs() < 1e-4);
        assert!((stereo_correlation(&mono_l, &inv_r) + 1.0).abs() < 1e-4);
    }
}

