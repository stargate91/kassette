use crate::modals::prefs::AudioPrefActions;
use rb_audio::dsp::{
    CrossfeedConfig, DownmixMode, DspKind, EqConfig, ParametricEqConfig, SkipSilenceConfig,
};
use rb_audio::{AudioCommand, AudioEngine, DitherMode, OutputMode, TrackCrossfadeConfig};
use serde::{Deserialize, Serialize};

fn default_dsp_order() -> Vec<DspKind> {
    DspKind::DEFAULT_ORDER.to_vec()
}

/// Owns DSP rack parameters and audio output configuration, syncing changes to `AudioEngine`.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct AudioChainConfig {
    pub(crate) eq_config: EqConfig,
    pub(crate) parametric_eq: ParametricEqConfig,
    pub(crate) crossfeed: CrossfeedConfig,
    pub(crate) skip_silence: SkipSilenceConfig,
    pub(crate) downmix_mode: DownmixMode,
    pub(crate) dsp_order: Vec<DspKind>,
    pub(crate) limiter_enabled: bool,
    pub(crate) track_crossfade: TrackCrossfadeConfig,
    pub(crate) output_device: Option<String>,
    #[serde(skip)]
    pub(crate) active_output_device: Option<String>,
    pub(crate) output_mode: OutputMode,
    pub(crate) dither_mode: DitherMode,
}

impl Default for AudioChainConfig {
    fn default() -> Self {
        Self {
            eq_config: EqConfig::default(),
            parametric_eq: ParametricEqConfig::default(),
            crossfeed: CrossfeedConfig::default(),
            skip_silence: SkipSilenceConfig::default(),
            downmix_mode: DownmixMode::Off,
            dsp_order: default_dsp_order(),
            limiter_enabled: false,
            track_crossfade: TrackCrossfadeConfig::default(),
            output_device: None,
            active_output_device: None,
            output_mode: OutputMode::Shared,
            dither_mode: DitherMode::Tpdf,
        }
    }
}

impl AudioChainConfig {

    pub(crate) fn send_all(&self, audio: &AudioEngine) {
        audio.send(AudioCommand::SetEq(self.eq_config.clone()));
        audio.send(AudioCommand::SetParametricEq(self.parametric_eq.clone()));
        audio.send(AudioCommand::SetCrossfeed(self.crossfeed.clone()));
        audio.send(AudioCommand::SetSkipSilence(self.skip_silence.clone()));
        audio.send(AudioCommand::SetDownmix(self.downmix_mode));
        audio.send(AudioCommand::SetDspOrder(self.dsp_order.clone()));
        audio.send(AudioCommand::SetLimiter(self.limiter_enabled));
        audio.send(AudioCommand::SetDither(self.dither_mode));
        audio.send(AudioCommand::SetTrackCrossfade(self.track_crossfade.clone()));
        if self.output_device.is_some() || self.output_mode != OutputMode::Shared {
            audio.send(AudioCommand::SetOutputConfig {
                device: self.output_device.clone(),
                mode: self.output_mode,
            });
        }
    }

    pub(crate) fn set_output_mode(&mut self, mode: OutputMode, audio: &AudioEngine) {
        self.output_mode = mode;
        audio.send(AudioCommand::SetOutputConfig {
            device: self.output_device.clone(),
            mode,
        });
    }

    pub(crate) fn set_parametric_eq(&mut self, cfg: ParametricEqConfig, audio: &AudioEngine) {
        self.parametric_eq = cfg;
        audio.send(AudioCommand::SetParametricEq(self.parametric_eq.clone()));
    }

    pub(crate) fn toggle_eq(&mut self, audio: &AudioEngine) {
        self.eq_config.enabled = !self.eq_config.enabled;
        audio.send(AudioCommand::SetEq(self.eq_config.clone()));
    }

    pub(crate) fn toggle_crossfeed(&mut self, audio: &AudioEngine) {
        self.crossfeed.enabled = !self.crossfeed.enabled;
        audio.send(AudioCommand::SetCrossfeed(self.crossfeed.clone()));
    }

    pub(crate) fn toggle_limiter(&mut self, audio: &AudioEngine) {
        self.limiter_enabled = !self.limiter_enabled;
        audio.send(AudioCommand::SetLimiter(self.limiter_enabled));
    }

    pub(crate) fn toggle_skip_silence(&mut self, audio: &AudioEngine) {
        self.skip_silence.enabled = !self.skip_silence.enabled;
        audio.send(AudioCommand::SetSkipSilence(self.skip_silence.clone()));
    }

    pub(crate) fn apply_pref_actions(&self, actions: &AudioPrefActions, audio: &AudioEngine) {
        if let Some((dev_opt, mode)) = actions.set_output_config.clone() {
            audio.send(AudioCommand::SetOutputConfig {
                device: dev_opt,
                mode,
            });
        }
        if actions.eq_changed {
            audio.send(AudioCommand::SetEq(self.eq_config.clone()));
        }
        if actions.peq_changed {
            audio.send(AudioCommand::SetParametricEq(self.parametric_eq.clone()));
        }
        if actions.crossfeed_changed {
            audio.send(AudioCommand::SetCrossfeed(self.crossfeed.clone()));
        }
        if actions.skip_silence_changed {
            audio.send(AudioCommand::SetSkipSilence(self.skip_silence.clone()));
        }
        if actions.downmix_changed {
            audio.send(AudioCommand::SetDownmix(self.downmix_mode));
        }
        if actions.dsp_order_changed {
            audio.send(AudioCommand::SetDspOrder(self.dsp_order.clone()));
        }
        if actions.limiter_changed {
            audio.send(AudioCommand::SetLimiter(self.limiter_enabled));
        }
        if actions.dither_changed {
            audio.send(AudioCommand::SetDither(self.dither_mode));
        }
        if actions.track_crossfade_changed {
            audio.send(AudioCommand::SetTrackCrossfade(self.track_crossfade.clone()));
        }
    }

    pub(crate) fn reset_dsp(&mut self, actions: &mut AudioPrefActions) {
        let def = Self::default();
        self.eq_config = def.eq_config;
        self.parametric_eq = def.parametric_eq;
        self.crossfeed = def.crossfeed;
        self.skip_silence = def.skip_silence;
        self.downmix_mode = def.downmix_mode;
        self.dsp_order = def.dsp_order;
        self.limiter_enabled = def.limiter_enabled;
        actions.eq_changed = true;
        actions.peq_changed = true;
        actions.crossfeed_changed = true;
        actions.skip_silence_changed = true;
        actions.downmix_changed = true;
        actions.dsp_order_changed = true;
        actions.limiter_changed = true;
    }

    pub(crate) fn reset_output(&mut self, actions: &mut AudioPrefActions) {
        let def = Self::default();
        self.output_device = def.output_device;
        self.output_mode = def.output_mode;
        self.dither_mode = def.dither_mode;
        actions.set_output_config = Some((None, OutputMode::Shared));
        actions.dither_changed = true;
    }

    pub(crate) fn any_dsp_active(&self) -> bool {
        self.eq_config.enabled
            || (self.parametric_eq.enabled && !self.parametric_eq.bands.is_empty())
            || self.crossfeed.enabled
            || self.skip_silence.enabled
            || self.downmix_mode != DownmixMode::Off
            || self.limiter_enabled
    }

    pub(crate) fn active_device_label(&self) -> &str {
        self.active_output_device
            .as_deref()
            .or(self.output_device.as_deref())
            .unwrap_or("Default Output Device")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_resolves_active_and_configured_device_label() {
        let mut cfg = AudioChainConfig {
            dsp_order: vec![DspKind::Equalizer],
            ..AudioChainConfig::default()
        };
        assert_eq!(cfg.active_device_label(), "Default Output Device");

        cfg.output_device = Some("Configured DAC".into());
        assert_eq!(cfg.active_device_label(), "Configured DAC");

        cfg.active_output_device = Some("Active WASAPI DAC".into());
        assert_eq!(cfg.active_device_label(), "Active WASAPI DAC");

        assert!(!cfg.any_dsp_active());
        cfg.parametric_eq.enabled = true;
        assert!(!cfg.any_dsp_active()); // empty bands
        cfg.eq_config.enabled = true;
        assert!(cfg.any_dsp_active());
    }
}

