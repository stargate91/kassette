use crate::modals::PrefActions;
use rb_audio::dsp::{
    CrossfeedConfig, DownmixMode, DspKind, EqConfig, ParametricEqConfig, SkipSilenceConfig,
    TrackCrossfadeConfig,
};
use rb_audio::{AudioCommand, AudioEngine, DitherMode, OutputMode};

/// Owns DSP rack parameters and audio output configuration, syncing changes to `AudioEngine`.
#[derive(Clone)]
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
    pub(crate) active_output_device: Option<String>,
    pub(crate) output_mode: OutputMode,
    pub(crate) dither_mode: DitherMode,
}

impl AudioChainConfig {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        eq_config: EqConfig,
        parametric_eq: ParametricEqConfig,
        crossfeed: CrossfeedConfig,
        skip_silence: SkipSilenceConfig,
        downmix_mode: DownmixMode,
        dsp_order: Vec<DspKind>,
        limiter_enabled: bool,
        track_crossfade: TrackCrossfadeConfig,
        output_device: Option<String>,
        output_mode: OutputMode,
        dither_mode: DitherMode,
    ) -> Self {
        Self {
            eq_config,
            parametric_eq,
            crossfeed,
            skip_silence,
            downmix_mode,
            dsp_order,
            limiter_enabled,
            track_crossfade,
            output_device,
            active_output_device: None,
            output_mode,
            dither_mode,
        }
    }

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

    pub(crate) fn apply_pref_actions(&self, actions: &PrefActions, audio: &AudioEngine) {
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
        let mut cfg = AudioChainConfig::new(
            EqConfig::default(),
            ParametricEqConfig::default(),
            CrossfeedConfig::default(),
            SkipSilenceConfig::default(),
            DownmixMode::Off,
            vec![DspKind::Equalizer],
            false,
            TrackCrossfadeConfig::default(),
            None,
            OutputMode::Shared,
            DitherMode::Tpdf,
        );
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

