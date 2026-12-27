use crate::dither::DitherMode;
use crate::spectrum::SPECTRUM_BANDS;
use crate::{OutputMode, SCOPE_SAMPLES};
use rb_core::PlaybackState;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, AtomicU32, AtomicU64, Ordering};

const SPEC_RING_LEN: usize = 4096;

#[derive(Debug, Clone)]
pub struct SignalPathSnapshot {
    pub source_sample_rate: u32,
    pub source_bit_depth: Option<u8>,
    pub output_sample_rate: u32,
    pub output_channels: u32,
    pub output_bits_per_sample: u8,
    pub output_mode: OutputMode,
    pub resampling_active: bool,
    pub replay_gain_linear: f32,
    pub volume: f32,
    pub active_dsp_mask: u32,
    pub dither_mode: DitherMode,
    pub dither_active: bool,
    pub is_bit_perfect: bool,
    pub underruns: u64,
    pub ring_buffered_ms: u32,
    pub callback_jitters: u64,
    pub slow_callbacks: u64,
    pub max_callback_gap_ms: f32,
    pub max_callback_exec_ms: f32,
}

/// Lock-free playback telemetry read by the UI and decoder diagnostic threads.
pub struct SharedPlaybackMetrics {
    pub(crate) clock_offset_ms: AtomicI64,
    pub(crate) played_frames: AtomicU64,
    pub(crate) duration_ms: AtomicU64,
    state: AtomicU8,
    pub(crate) paused_gate: AtomicBool,
    pub(crate) flush_req: AtomicU64,
    pub(crate) flush_ack: AtomicU64,
    pub(crate) spectrum_active: AtomicBool,
    pub(crate) scope_active: AtomicBool,
    pub(crate) playing_uses_ffmpeg: AtomicBool,
    pub(crate) volume_bits: AtomicU32,
    pub(crate) peak_left_bits: AtomicU32,
    pub(crate) peak_right_bits: AtomicU32,
    pub(crate) rms_left_bits: AtomicU32,
    pub(crate) rms_right_bits: AtomicU32,
    pub(crate) output_sample_rate: AtomicU32,
    pub(crate) output_channels: AtomicU32,
    pub(crate) output_bits_per_sample: AtomicU8,
    effective_output_mode: AtomicU8,
    pub(crate) source_sample_rate: AtomicU32,
    pub(crate) source_bit_depth: AtomicU8,
    pub(crate) resampler_active: AtomicBool,
    pub(crate) active_rg_linear_bits: AtomicU32,
    pub(crate) active_dsp_mask: AtomicU32,
    dither_mode: AtomicU8,
    pub(crate) underrun_count: AtomicU64,
    pub(crate) underrun_missing_frames: AtomicU64,
    pub(crate) last_underrun_missing_frames: AtomicU32,
    pub(crate) last_underrun_avail_frames: AtomicU32,
    pub(crate) last_underrun_needed_frames: AtomicU32,
    pub(crate) callback_jitter_count: AtomicU64,
    pub(crate) last_callback_gap_us: AtomicU64,
    pub(crate) last_callback_expected_us: AtomicU64,
    pub(crate) max_callback_gap_us: AtomicU64,
    pub(crate) slow_callback_count: AtomicU64,
    pub(crate) last_callback_exec_us: AtomicU64,
    pub(crate) max_callback_exec_us: AtomicU64,
    pub(crate) wasapi_wait_timeout_count: AtomicU64,
    pub(crate) wasapi_slow_write_count: AtomicU64,
    pub(crate) last_wasapi_write_us: AtomicU64,
    #[cfg(target_os = "windows")]
    pub(crate) max_wasapi_write_us: AtomicU64,
    pub(crate) ring_buffered_ms: AtomicU32,
    pub(crate) spectrum: [AtomicU32; SPECTRUM_BANDS],
    pub(crate) scope: [AtomicU32; SCOPE_SAMPLES],
    pub(crate) scope_left: [AtomicU32; SCOPE_SAMPLES],
    pub(crate) scope_right: [AtomicU32; SCOPE_SAMPLES],
    spec_ring: [AtomicU32; SPEC_RING_LEN],
    spec_write_pos: AtomicU64,
}

impl Default for SharedPlaybackMetrics {
    fn default() -> Self {
        Self {
            clock_offset_ms: AtomicI64::new(0),
            played_frames: AtomicU64::new(0),
            duration_ms: AtomicU64::new(0),
            state: AtomicU8::new(0),
            paused_gate: AtomicBool::new(true),
            flush_req: AtomicU64::new(0),
            flush_ack: AtomicU64::new(0),
            spectrum_active: AtomicBool::new(true),
            scope_active: AtomicBool::new(true),
            playing_uses_ffmpeg: AtomicBool::new(false),
            volume_bits: AtomicU32::new(1.0_f32.to_bits()),
            peak_left_bits: AtomicU32::new(0.0_f32.to_bits()),
            peak_right_bits: AtomicU32::new(0.0_f32.to_bits()),
            rms_left_bits: AtomicU32::new(0.0_f32.to_bits()),
            rms_right_bits: AtomicU32::new(0.0_f32.to_bits()),
            output_sample_rate: AtomicU32::new(44100),
            output_channels: AtomicU32::new(2),
            output_bits_per_sample: AtomicU8::new(0),
            effective_output_mode: AtomicU8::new(0),
            source_sample_rate: AtomicU32::new(0),
            source_bit_depth: AtomicU8::new(0),
            resampler_active: AtomicBool::new(false),
            active_rg_linear_bits: AtomicU32::new(1.0_f32.to_bits()),
            active_dsp_mask: AtomicU32::new(0),
            dither_mode: AtomicU8::new(DitherMode::Tpdf.as_u8()),
            underrun_count: AtomicU64::new(0),
            underrun_missing_frames: AtomicU64::new(0),
            last_underrun_missing_frames: AtomicU32::new(0),
            last_underrun_avail_frames: AtomicU32::new(0),
            last_underrun_needed_frames: AtomicU32::new(0),
            callback_jitter_count: AtomicU64::new(0),
            last_callback_gap_us: AtomicU64::new(0),
            last_callback_expected_us: AtomicU64::new(0),
            max_callback_gap_us: AtomicU64::new(0),
            slow_callback_count: AtomicU64::new(0),
            last_callback_exec_us: AtomicU64::new(0),
            max_callback_exec_us: AtomicU64::new(0),
            wasapi_wait_timeout_count: AtomicU64::new(0),
            wasapi_slow_write_count: AtomicU64::new(0),
            last_wasapi_write_us: AtomicU64::new(0),
            #[cfg(target_os = "windows")]
            max_wasapi_write_us: AtomicU64::new(0),
            ring_buffered_ms: AtomicU32::new(0),
            spectrum: std::array::from_fn(|_| AtomicU32::new(0)),
            scope: std::array::from_fn(|_| AtomicU32::new(0)),
            scope_left: std::array::from_fn(|_| AtomicU32::new(0)),
            scope_right: std::array::from_fn(|_| AtomicU32::new(0)),
            spec_ring: std::array::from_fn(|_| AtomicU32::new(0)),
            spec_write_pos: AtomicU64::new(0),
        }
    }
}

impl SharedPlaybackMetrics {
    pub fn position_ms(&self) -> u64 {
        let offset = self.clock_offset_ms.load(Ordering::Acquire);
        let played_f = self.played_frames.load(Ordering::Acquire);
        let rate = self.output_sample_rate.load(Ordering::Relaxed).max(1) as u64;
        let played_ms = ((played_f * 1000) / rate) as i64;
        let raw = (played_ms.saturating_add(offset)).max(0) as u64;
        let dur = self.duration_ms.load(Ordering::Relaxed);
        if dur > 0 { raw.min(dur) } else { raw }
    }

    pub fn set_spectrum_active(&self, active: bool) {
        self.spectrum_active.store(active, Ordering::Relaxed);
    }

    pub fn set_scope_active(&self, active: bool) {
        self.scope_active.store(active, Ordering::Relaxed);
    }

    pub fn is_ffmpeg_active(&self) -> bool {
        self.playing_uses_ffmpeg.load(Ordering::Relaxed)
    }

    pub(crate) fn played_ms(&self, out_rate: u32) -> u64 {
        let played_f = self.played_frames.load(Ordering::Acquire);
        (played_f * 1000) / out_rate.max(1) as u64
    }

    pub(crate) fn reset_clock(&self, base_ms: u64) {
        self.played_frames.store(0, Ordering::Release);
        self.clock_offset_ms.store(base_ms as i64, Ordering::Release);
    }

    pub fn duration_ms(&self) -> u64 {
        self.duration_ms.load(Ordering::Relaxed)
    }

    pub fn state(&self) -> PlaybackState {
        match self.state.load(Ordering::Relaxed) {
            1 => PlaybackState::Playing,
            2 => PlaybackState::Paused,
            _ => PlaybackState::Stopped,
        }
    }

    pub fn volume(&self) -> f32 {
        f32::from_bits(self.volume_bits.load(Ordering::Relaxed))
    }

    pub fn peaks(&self) -> (f32, f32) {
        (
            f32::from_bits(self.peak_left_bits.load(Ordering::Relaxed)),
            f32::from_bits(self.peak_right_bits.load(Ordering::Relaxed)),
        )
    }

    pub fn rms_peaks(&self) -> (f32, f32) {
        (
            f32::from_bits(self.rms_left_bits.load(Ordering::Relaxed)),
            f32::from_bits(self.rms_right_bits.load(Ordering::Relaxed)),
        )
    }

    pub fn scope_samples(&self) -> [f32; SCOPE_SAMPLES] {
        std::array::from_fn(|i| f32::from_bits(self.scope[i].load(Ordering::Relaxed)))
    }

    pub fn stereo_scope_samples(&self) -> ([f32; SCOPE_SAMPLES], [f32; SCOPE_SAMPLES]) {
        (
            std::array::from_fn(|i| f32::from_bits(self.scope_left[i].load(Ordering::Relaxed))),
            std::array::from_fn(|i| f32::from_bits(self.scope_right[i].load(Ordering::Relaxed))),
        )
    }

    pub fn spectrum(&self) -> [f32; SPECTRUM_BANDS] {
        std::array::from_fn(|i| f32::from_bits(self.spectrum[i].load(Ordering::Relaxed)))
    }

    /// Drains newly played mono audio samples from the lock-free output ring into `dst`.
    pub fn drain_spectrum_samples(&self, cursor: &mut u64, dst: &mut Vec<f32>) {
        dst.clear();
        let write_pos = self.spec_write_pos.load(Ordering::Acquire);
        if write_pos <= *cursor {
            if write_pos < *cursor {
                *cursor = write_pos;
            }
            return;
        }
        let avail = (write_pos - *cursor).min(SPEC_RING_LEN as u64);
        let start = write_pos - avail;
        dst.reserve(avail as usize);
        for idx in start..write_pos {
            let bits = self.spec_ring[(idx as usize) & (SPEC_RING_LEN - 1)].load(Ordering::Relaxed);
            dst.push(f32::from_bits(bits));
        }
        *cursor = write_pos;
    }

    /// Publishes peak, RMS, oscilloscope, and mono spectrum samples directly from rendered hardware output.
    pub(crate) fn publish_output_telemetry(&self, slice: &[f32], out_channels: usize) {
        let ch = out_channels.max(1);
        let frames = slice.len() / ch;
        if frames == 0 {
            return;
        }
        let (mut pl, mut pr) = (0.0_f32, 0.0_f32);
        let (mut sum_sq_l, mut sum_sq_r) = (0.0_f32, 0.0_f32);
        let capture_spec = self.spectrum_active.load(Ordering::Relaxed);
        let mut w = if capture_spec {
            self.spec_write_pos.load(Ordering::Relaxed)
        } else {
            0
        };

        for frame in slice.chunks_exact(ch) {
            let l = frame[0];
            let r = if ch > 1 { frame[1] } else { l };
            pl = pl.max(l.abs());
            pr = pr.max(r.abs());
            sum_sq_l += l * l;
            sum_sq_r += r * r;
            if capture_spec {
                let mono = 0.5 * (l + r);
                self.spec_ring[(w as usize) & (SPEC_RING_LEN - 1)]
                    .store(mono.to_bits(), Ordering::Relaxed);
                w = w.wrapping_add(1);
            }
        }
        if capture_spec {
            self.spec_write_pos.store(w, Ordering::Release);
        }

        let inv_f = 1.0 / frames as f32;
        self.peak_left_bits.store(pl.to_bits(), Ordering::Relaxed);
        self.peak_right_bits.store(pr.to_bits(), Ordering::Relaxed);
        self.rms_left_bits
            .store((sum_sq_l * inv_f).sqrt().to_bits(), Ordering::Relaxed);
        self.rms_right_bits
            .store((sum_sq_r * inv_f).sqrt().to_bits(), Ordering::Relaxed);

        if self.scope_active.load(Ordering::Relaxed) {
            for i in 0..SCOPE_SAMPLES {
                let f_idx = (i * frames) / SCOPE_SAMPLES;
                let base = f_idx * ch;
                let l = slice[base];
                let r = if ch > 1 { slice[base + 1] } else { l };
                self.scope[i].store((0.5 * (l + r)).to_bits(), Ordering::Relaxed);
                self.scope_left[i].store(l.to_bits(), Ordering::Relaxed);
                self.scope_right[i].store(r.to_bits(), Ordering::Relaxed);
            }
        }
    }

    pub fn output_sample_rate(&self) -> u32 {
        self.output_sample_rate.load(Ordering::Relaxed)
    }

    pub fn output_channels(&self) -> u32 {
        self.output_channels.load(Ordering::Relaxed)
    }

    pub fn effective_output_mode(&self) -> OutputMode {
        match self.effective_output_mode.load(Ordering::Relaxed) {
            1 => OutputMode::WasapiExclusive,
            _ => OutputMode::Shared,
        }
    }

    pub fn source_sample_rate(&self) -> u32 {
        self.source_sample_rate.load(Ordering::Relaxed)
    }

    pub fn source_bit_depth(&self) -> Option<u8> {
        let b = self.source_bit_depth.load(Ordering::Relaxed);
        (b > 0).then_some(b)
    }

    pub fn dither_mode(&self) -> DitherMode {
        DitherMode::from_u8(self.dither_mode.load(Ordering::Relaxed))
    }

    pub(crate) fn set_dither_mode(&self, mode: DitherMode) {
        self.dither_mode.store(mode.as_u8(), Ordering::Relaxed);
    }

    fn compute_is_bit_perfect(
        source_sample_rate: u32,
        output_mode: OutputMode,
        resampling_active: bool,
        active_dsp_mask: u32,
        replay_gain_linear: f32,
        volume: f32,
    ) -> bool {
        source_sample_rate > 0
            && output_mode == OutputMode::WasapiExclusive
            && !resampling_active
            && active_dsp_mask == 0
            && (replay_gain_linear - 1.0).abs() < 1e-4
            && (volume - 1.0).abs() < 1e-4
    }

    /// Returns the effective dither mode for 16-bit PCM hardware output (bypassing dither for bit-perfect 16-bit tracks).
    pub(crate) fn active_16bit_dither_mode(&self) -> DitherMode {
        let mode = self.dither_mode();
        if mode == DitherMode::Off {
            return DitherMode::Off;
        }
        let bit_perfect = Self::compute_is_bit_perfect(
            self.source_sample_rate(),
            self.effective_output_mode(),
            self.resampler_active.load(Ordering::Relaxed),
            self.active_dsp_mask.load(Ordering::Relaxed),
            f32::from_bits(self.active_rg_linear_bits.load(Ordering::Relaxed)),
            self.volume(),
        );
        if bit_perfect && self.source_bit_depth() == Some(16) {
            DitherMode::Off
        } else {
            mode
        }
    }

    pub fn signal_path(&self) -> SignalPathSnapshot {
        let source_sample_rate = self.source_sample_rate();
        let source_bit_depth = self.source_bit_depth();
        let output_sample_rate = self.output_sample_rate();
        let output_channels = self.output_channels();
        let output_bits_per_sample = self.output_bits_per_sample.load(Ordering::Relaxed);
        let output_mode = self.effective_output_mode();
        let resampling_active = self.resampler_active.load(Ordering::Relaxed);
        let replay_gain_linear =
            f32::from_bits(self.active_rg_linear_bits.load(Ordering::Relaxed));
        let volume = self.volume();
        let active_dsp_mask = self.active_dsp_mask.load(Ordering::Relaxed);
        let underruns = self.underrun_count.load(Ordering::Relaxed);
        let ring_buffered_ms = self.ring_buffered_ms.load(Ordering::Relaxed);
        let callback_jitters = self.callback_jitter_count.load(Ordering::Relaxed);
        let slow_callbacks = self.slow_callback_count.load(Ordering::Relaxed);
        let max_callback_gap_ms = self.max_callback_gap_us.load(Ordering::Relaxed) as f32 / 1000.0;
        let max_callback_exec_ms = self.max_callback_exec_us.load(Ordering::Relaxed) as f32 / 1000.0;
        let is_bit_perfect = Self::compute_is_bit_perfect(
            source_sample_rate,
            output_mode,
            resampling_active,
            active_dsp_mask,
            replay_gain_linear,
            volume,
        );
        let dither_mode = self.dither_mode();
        let dither_active = source_sample_rate > 0
            && output_bits_per_sample == 16
            && self.active_16bit_dither_mode() != DitherMode::Off;
        SignalPathSnapshot {
            source_sample_rate,
            source_bit_depth,
            output_sample_rate,
            output_channels,
            output_bits_per_sample,
            output_mode,
            resampling_active,
            replay_gain_linear,
            volume,
            active_dsp_mask,
            dither_mode,
            dither_active,
            is_bit_perfect,
            underruns,
            ring_buffered_ms,
            callback_jitters,
            slow_callbacks,
            max_callback_gap_ms,
            max_callback_exec_ms,
        }
    }

    pub fn underruns(&self) -> u64 {
        self.underrun_count.load(Ordering::Relaxed)
    }

    #[inline]
    pub(crate) fn record_underrun(&self, avail_frames: u32, needed_frames: u32) {
        let missing = needed_frames.saturating_sub(avail_frames);
        self.underrun_count.fetch_add(1, Ordering::Relaxed);
        self.underrun_missing_frames
            .fetch_add(missing as u64, Ordering::Relaxed);
        self.last_underrun_missing_frames
            .store(missing, Ordering::Relaxed);
        self.last_underrun_avail_frames
            .store(avail_frames, Ordering::Relaxed);
        self.last_underrun_needed_frames
            .store(needed_frames, Ordering::Relaxed);
    }

    #[inline]
    pub(crate) fn record_callback_timing(
        &self,
        gap_us: Option<u64>,
        expected_prev_us: u64,
        exec_us: u64,
        expected_cur_us: u64,
    ) {
        if let Some(gap) = gap_us {
            self.max_callback_gap_us.fetch_max(gap, Ordering::Relaxed);
            let jitter_thresh = expected_prev_us.saturating_mul(2).saturating_add(12_000).max(25_000);
            if gap > jitter_thresh {
                self.callback_jitter_count.fetch_add(1, Ordering::Relaxed);
                self.last_callback_gap_us.store(gap, Ordering::Relaxed);
                self.last_callback_expected_us
                    .store(expected_prev_us, Ordering::Relaxed);
            }
        }
        self.max_callback_exec_us.fetch_max(exec_us, Ordering::Relaxed);
        if expected_cur_us > 0 && exec_us > expected_cur_us && exec_us > 5_000 {
            self.slow_callback_count.fetch_add(1, Ordering::Relaxed);
            self.last_callback_exec_us.store(exec_us, Ordering::Relaxed);
        }
    }

    #[cfg(target_os = "windows")]
    #[inline]
    pub(crate) fn record_wasapi_timeout(&self) {
        self.wasapi_wait_timeout_count.fetch_add(1, Ordering::Relaxed);
    }

    #[cfg(target_os = "windows")]
    #[inline]
    pub(crate) fn record_wasapi_write(&self, write_us: u64) {
        self.max_wasapi_write_us.fetch_max(write_us, Ordering::Relaxed);
        if write_us > 15_000 {
            self.wasapi_slow_write_count.fetch_add(1, Ordering::Relaxed);
            self.last_wasapi_write_us.store(write_us, Ordering::Relaxed);
        }
    }

    pub(crate) fn set_effective_output_mode(&self, mode: OutputMode) {
        let code = match mode {
            OutputMode::Shared => 0,
            OutputMode::WasapiExclusive => 1,
        };
        self.effective_output_mode.store(code, Ordering::Relaxed);
    }

    pub(crate) fn set_state(&self, st: PlaybackState) {
        let code = match st {
            PlaybackState::Stopped => 0,
            PlaybackState::Playing => 1,
            PlaybackState::Paused => 2,
        };
        self.state.store(code, Ordering::Relaxed);
        self.paused_gate
            .store(st != PlaybackState::Playing, Ordering::Release);
    }

    pub(crate) fn set_output_muted_gate(&self, muted: bool) {
        let effective_mute = muted || self.state() != PlaybackState::Playing;
        self.paused_gate.store(effective_mute, Ordering::Release);
    }

    pub(crate) fn clear_meters(&self) {
        self.peak_left_bits.store(0.0_f32.to_bits(), Ordering::Relaxed);
        self.peak_right_bits.store(0.0_f32.to_bits(), Ordering::Relaxed);
        self.rms_left_bits.store(0.0_f32.to_bits(), Ordering::Relaxed);
        self.rms_right_bits.store(0.0_f32.to_bits(), Ordering::Relaxed);
        for b in &self.spectrum {
            b.store(0, Ordering::Relaxed);
        }
        for s in &self.scope {
            s.store(0, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_metrics_tracks_signal_path_fields() {
        let m = SharedPlaybackMetrics::default();
        assert_eq!(m.effective_output_mode(), OutputMode::Shared);
        assert_eq!(m.source_bit_depth(), None);
        assert_eq!(m.underruns(), 0);
        m.set_effective_output_mode(OutputMode::WasapiExclusive);
        m.output_sample_rate.store(96_000, Ordering::Relaxed);
        m.source_sample_rate.store(96_000, Ordering::Relaxed);
        m.source_bit_depth.store(24, Ordering::Relaxed);
        assert_eq!(m.effective_output_mode(), OutputMode::WasapiExclusive);
        assert_eq!(m.output_sample_rate(), 96_000);
        assert_eq!(m.source_sample_rate(), 96_000);
        assert_eq!(m.source_bit_depth(), Some(24));

        let snap = m.signal_path();
        assert!(snap.is_bit_perfect);
        assert_eq!(snap.underruns, 0);

        m.output_bits_per_sample.store(16, Ordering::Relaxed);
        m.source_bit_depth.store(16, Ordering::Relaxed);
        assert!(!m.signal_path().dither_active);

        m.active_dsp_mask.store(1 << 2, Ordering::Relaxed);
        assert!(!m.signal_path().is_bit_perfect);
        assert!(m.signal_path().dither_active);
        m.set_dither_mode(DitherMode::Shaped);
        assert_eq!(m.signal_path().dither_mode, DitherMode::Shaped);
    }

    #[test]
    fn hardware_clock_position_advances_and_clamps_gapless_lead() {
        let m = SharedPlaybackMetrics::default();
        m.output_sample_rate.store(48_000, Ordering::Relaxed);
        m.duration_ms.store(10_000, Ordering::Relaxed);
        m.reset_clock(2_500);
        assert_eq!(m.position_ms(), 2_500);

        // Advance hardware played frames by 0.5 seconds (24,000 frames @ 48 kHz)
        m.played_frames.store(24_000, Ordering::Relaxed);
        assert_eq!(m.position_ms(), 3_000);

        // Gapless pre-buffered lead (negative offset while previous track tail drains)
        m.clock_offset_ms.store(-1_000, Ordering::Relaxed);
        assert_eq!(m.position_ms(), 0);
        m.played_frames.store(96_000, Ordering::Relaxed);
        assert_eq!(m.position_ms(), 1_000);
    }

    #[test]
    fn output_telemetry_publishes_meters_and_drains_mono_spectrum_ring() {
        let m = SharedPlaybackMetrics::default();
        m.set_spectrum_active(true);
        let stereo = vec![0.5_f32, -0.5, 0.25, 0.75, -0.8, 0.4, 0.1, -0.1];
        m.publish_output_telemetry(&stereo, 2);
        let (pl, pr) = m.peaks();
        assert!((pl - 0.8).abs() < 1e-5);
        assert!((pr - 0.75).abs() < 1e-5);

        let mut cursor = 0_u64;
        let mut mono = Vec::new();
        m.drain_spectrum_samples(&mut cursor, &mut mono);
        assert_eq!(cursor, 4);
        assert_eq!(mono.len(), 4);
        assert!((mono[0] - 0.0).abs() < 1e-5);
        assert!((mono[1] - 0.5).abs() < 1e-5);
    }

    #[test]
    fn playback_anomaly_recorders_track_underruns_and_jitter() {
        let m = SharedPlaybackMetrics::default();
        m.record_underrun(128, 512);
        assert_eq!(m.underruns(), 1);
        assert_eq!(m.underrun_missing_frames.load(Ordering::Relaxed), 384);
        assert_eq!(m.last_underrun_avail_frames.load(Ordering::Relaxed), 128);
        assert_eq!(m.last_underrun_needed_frames.load(Ordering::Relaxed), 512);

        // Normal callback cadence does not increment jitter/slow counts
        m.record_callback_timing(Some(10_500), 10_000, 800, 10_000);
        assert_eq!(m.callback_jitter_count.load(Ordering::Relaxed), 0);
        assert_eq!(m.slow_callback_count.load(Ordering::Relaxed), 0);

        // Severe callback scheduling gap and slow execution are recorded
        m.record_callback_timing(Some(45_000), 10_000, 12_000, 10_000);
        let snap = m.signal_path();
        assert_eq!(snap.callback_jitters, 1);
        assert_eq!(snap.slow_callbacks, 1);
        assert!((snap.max_callback_gap_ms - 45.0).abs() < 0.01);
        assert!((snap.max_callback_exec_ms - 12.0).abs() < 0.01);
    }
}

