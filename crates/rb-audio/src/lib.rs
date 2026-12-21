pub mod analysis;
mod autoeq;
pub mod convert;
mod decoder;
pub mod dsp;
mod engine;
pub mod opus_codec;
mod output;
pub mod spectrum;
#[cfg(target_os = "windows")]
pub mod wasapi_out;

pub use analysis::{
    AlbumDrSummary, TrackDrResult, TrackReplayGainUpdate, analyze_album_dr, compute_track_dr_range,
    compute_waveform_peaks, compute_waveform_peaks_range, scan_album_replay_gain,
    scan_replay_gain,
};
pub use convert::{
    ConverterFormat, build_ffmpeg_convert_args, convert_track, convert_track_range, stream_as_wav,
};
pub use autoeq::parse_autoeq_txt;
pub use dsp::{
    CrossfeedConfig, DownmixMode, DspKind, EQ_BAND_CENTERS_HZ, EqConfig, ParametricBand,
    ParametricEqConfig, ParametricFilterKind, SkipSilenceConfig, TrackCrossfadeConfig,
    equal_power_gains,
};
pub use spectrum::{SPECTRUM_BANDS, SpectrumAnalyzer};
pub use output::{list_output_devices, lower_background_thread_priority};

pub const SCOPE_SAMPLES: usize = 128;
const SPEC_RING_LEN: usize = 4096;

use crossbeam_channel::{Receiver, Sender, unbounded};
use engine::decoder_loop;
pub(crate) use output::boost_audio_thread_priority;
use output::{InitOutputInfo, output_manager_loop};
use rb_core::{PlaybackState, Track, TrackId};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use tracing::{error, warn};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AudioError {
    #[error("no audio output device available")]
    NoOutputDevice,
    #[error("cpal error: {0}")]
    Cpal(String),
    #[error("decode error: {0}")]
    Decode(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum OutputMode {
    #[default]
    Shared,
    WasapiExclusive,
}

#[derive(Debug)]
pub enum AudioCommand {
    PlayTrack {
        track: Track,
        replay_gain_linear: f32,
    },
    QueueNext(Option<(Track, f32)>),
    Pause,
    Resume,
    Stop,
    SeekMs(u64),
    SetVolume(f32),
    SetEq(EqConfig),
    SetParametricEq(ParametricEqConfig),
    SetCrossfeed(CrossfeedConfig),
    SetSkipSilence(SkipSilenceConfig),
    SetDownmix(DownmixMode),
    SetDspOrder(Vec<DspKind>),
    SetLimiter(bool),
    SetTrackCrossfade(TrackCrossfadeConfig),
    SetOutputConfig {
        device: Option<String>,
        mode: OutputMode,
    },
    SwapOutput {
        producer: rtrb::Producer<f32>,
        out_rate: u32,
        out_channels: usize,
        mode: OutputMode,
    },
    DisableOutput,
    Shutdown,
}

#[derive(Debug, Clone)]
pub(crate) enum OutputRequest {
    UserConfig {
        device: Option<String>,
        mode: OutputMode,
    },
    PreferredRate(u32),
}

#[derive(Debug, Clone)]
pub enum AudioEvent {
    TrackStarted(TrackId),
    TrackFinished(TrackId),
    StreamMetadata { track_id: TrackId, title: String },
    OutputDeviceChanged(String),
    Error(String),
}

/// Lock-free playback telemetry read by the UI thread.
pub struct SharedPlaybackMetrics {
    pub(crate) clock_offset_ms: AtomicI64,
    pub(crate) played_frames: AtomicU64,
    pub(crate) duration_ms: AtomicU64,
    state: AtomicU8,
    paused_gate: AtomicBool,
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
    output_sample_rate: AtomicU32,
    output_channels: AtomicU32,
    effective_output_mode: AtomicU8,
    pub(crate) source_sample_rate: AtomicU32,
    pub(crate) source_bit_depth: AtomicU8,
    pub(crate) resampler_active: AtomicBool,
    pub(crate) active_rg_linear_bits: AtomicU32,
    pub(crate) active_dsp_mask: AtomicU32,
    pub(crate) underrun_count: AtomicU64,
    pub(crate) spectrum: [AtomicU32; SPECTRUM_BANDS],
    pub(crate) scope: [AtomicU32; SCOPE_SAMPLES],
    spec_ring: [AtomicU32; SPEC_RING_LEN],
    spec_write_pos: AtomicU64,
}

#[derive(Debug, Clone)]
pub struct SignalPathSnapshot {
    pub source_sample_rate: u32,
    pub source_bit_depth: Option<u8>,
    pub output_sample_rate: u32,
    pub output_channels: u32,
    pub output_mode: OutputMode,
    pub resampling_active: bool,
    pub replay_gain_linear: f32,
    pub volume: f32,
    pub active_dsp_mask: u32,
    pub is_bit_perfect: bool,
    pub underruns: u64,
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
            effective_output_mode: AtomicU8::new(0),
            source_sample_rate: AtomicU32::new(0),
            source_bit_depth: AtomicU8::new(0),
            resampler_active: AtomicBool::new(false),
            active_rg_linear_bits: AtomicU32::new(1.0_f32.to_bits()),
            active_dsp_mask: AtomicU32::new(0),
            underrun_count: AtomicU64::new(0),
            spectrum: std::array::from_fn(|_| AtomicU32::new(0)),
            scope: std::array::from_fn(|_| AtomicU32::new(0)),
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
            for (i, slot) in self.scope.iter().enumerate() {
                let f_idx = (i * frames) / SCOPE_SAMPLES;
                let base = f_idx * ch;
                let l = slice[base];
                let r = if ch > 1 { slice[base + 1] } else { l };
                slot.store((0.5 * (l + r)).to_bits(), Ordering::Relaxed);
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

    pub fn signal_path(&self) -> SignalPathSnapshot {
        let source_sample_rate = self.source_sample_rate();
        let source_bit_depth = self.source_bit_depth();
        let output_sample_rate = self.output_sample_rate();
        let output_channels = self.output_channels();
        let output_mode = self.effective_output_mode();
        let resampling_active = self.resampler_active.load(Ordering::Relaxed);
        let replay_gain_linear =
            f32::from_bits(self.active_rg_linear_bits.load(Ordering::Relaxed));
        let volume = self.volume();
        let active_dsp_mask = self.active_dsp_mask.load(Ordering::Relaxed);
        let underruns = self.underrun_count.load(Ordering::Relaxed);
        let is_bit_perfect = source_sample_rate > 0
            && output_mode == OutputMode::WasapiExclusive
            && !resampling_active
            && active_dsp_mask == 0
            && (replay_gain_linear - 1.0).abs() < 1e-4
            && (volume - 1.0).abs() < 1e-4;
        SignalPathSnapshot {
            source_sample_rate,
            source_bit_depth,
            output_sample_rate,
            output_channels,
            output_mode,
            resampling_active,
            replay_gain_linear,
            volume,
            active_dsp_mask,
            is_bit_perfect,
            underruns,
        }
    }

    pub fn underruns(&self) -> u64 {
        self.underrun_count.load(Ordering::Relaxed)
    }

    fn set_effective_output_mode(&self, mode: OutputMode) {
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

pub(crate) const RING_CAPACITY: usize = 192_000 * 2 * 2;

pub(crate) struct SmoothGain {
    pub(crate) current: f32,
}

impl SmoothGain {
    pub(crate) fn new(initial: f32) -> Self {
        Self { current: initial }
    }

    #[inline]
    pub(crate) fn apply_interleaved(&mut self, samples: &mut [f32], channels: usize, target: f32) {
        let ch = channels.max(1);
        if (self.current - target).abs() < 1e-5 {
            self.current = target;
            if (target - 1.0).abs() > 1e-5 {
                for s in samples.iter_mut() {
                    *s *= target;
                }
            }
            return;
        }
        for frame in samples.chunks_mut(ch) {
            self.current += (target - self.current) * 0.01;
            if (self.current - target).abs() < 1e-5 {
                self.current = target;
            }
            let g = self.current;
            for s in frame {
                *s *= g;
            }
        }
    }
}

pub struct AudioEngine {
    cmd_tx: Option<Sender<AudioCommand>>,
    out_tx: Option<Sender<OutputRequest>>,
    pub events: Receiver<AudioEvent>,
    pub metrics: Arc<SharedPlaybackMetrics>,
    worker: Option<JoinHandle<()>>,
    output_mgr: Option<JoinHandle<()>>,
}

impl AudioEngine {
    /// Initializes the audio output manager and decoder thread.
    pub fn start() -> Result<Self, AudioError> {
        let (cmd_tx, cmd_rx) = unbounded::<AudioCommand>();
        let (evt_tx, evt_rx) = unbounded::<AudioEvent>();
        let (out_tx, out_rx) = unbounded::<OutputRequest>();
        let metrics = Arc::new(SharedPlaybackMetrics::default());

        // Spawn output manager thread that owns the active cpal::Stream and handles hot device switches.
        let (init_done_tx, init_done_rx) = crossbeam_channel::bounded::<InitOutputInfo>(1);
        let out_metrics = Arc::clone(&metrics);
        let out_cmd_tx = cmd_tx.clone();
        let out_evt_tx = evt_tx.clone();
        let output_mgr = thread::Builder::new()
            .name("rb-audio-out".into())
            .spawn(move || {
                output_manager_loop(
                    out_rx,
                    out_cmd_tx,
                    out_evt_tx,
                    out_metrics,
                    Some(init_done_tx),
                );
            })?;

        let init_output = init_done_rx.recv().map_err(|_| {
            AudioError::Cpal("audio output manager thread terminated during startup".into())
        })?;
        let (producer, out_rate, out_channels) = match init_output {
            Some((prod, rate, ch)) => (Some(prod), rate, ch),
            None => (None, 0, 2),
        };

        metrics.output_sample_rate.store(out_rate, Ordering::Relaxed);

        let worker_metrics = Arc::clone(&metrics);
        let worker_out_tx = out_tx.clone();
        let worker = thread::Builder::new()
            .name("rb-audio-decoder".into())
            .spawn(move || {
                decoder_loop(
                    cmd_rx,
                    worker_out_tx,
                    evt_tx,
                    worker_metrics,
                    producer,
                    out_rate,
                    out_channels,
                );
            })?;

        Ok(Self {
            cmd_tx: Some(cmd_tx),
            out_tx: Some(out_tx),
            events: evt_rx,
            metrics,
            worker: Some(worker),
            output_mgr: Some(output_mgr),
        })
    }

    pub fn send(&self, cmd: AudioCommand) {
        match cmd {
            AudioCommand::SetVolume(v) => {
                self.metrics
                    .volume_bits
                    .store(v.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
            }
            AudioCommand::SetOutputConfig { device, mode } => {
                if let Some(ref out_tx) = self.out_tx
                    && let Err(e) = out_tx.send(OutputRequest::UserConfig { device, mode })
                {
                    error!("AudioEngine failed to send OutputRequest: {e}");
                }
                if let Some(ref cmd_tx) = self.cmd_tx
                    && let Err(e) = cmd_tx.send(AudioCommand::SetOutputConfig { device: None, mode })
                {
                    warn!("AudioEngine failed to send SetOutputConfig: {e}");
                }
            }
            other => {
                if let Some(ref cmd_tx) = self.cmd_tx
                    && let Err(e) = cmd_tx.send(other)
                {
                    warn!("AudioEngine failed to send AudioCommand: {e}");
                }
            }
        }
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        if let Some(cmd_tx) = self.cmd_tx.take() {
            if let Err(e) = cmd_tx.send(AudioCommand::Shutdown) {
                warn!("AudioEngine failed to send Shutdown command: {e}");
            }
            drop(cmd_tx);
        }
        if let Some(handle) = self.worker.take()
            && handle.join().is_err()
        {
            error!("Audio decoder thread panicked during shutdown");
        }
        self.out_tx.take();
        if let Some(handle) = self.output_mgr.take()
            && handle.join().is_err()
        {
            error!("Audio output manager thread panicked during shutdown");
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smooth_gain_converges_and_interpolates_without_overshoot() {
        let mut g = SmoothGain::new(0.0);
        let mut buf = vec![1.0_f32; 2048];
        g.apply_interleaved(&mut buf, 2, 1.0);
        assert!(buf[0] > 0.0 && buf[0] < 0.05);
        assert!(buf[buf.len() - 1] > 0.98 && buf[buf.len() - 1] <= 1.0);
    }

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

        m.active_dsp_mask.store(1 << 2, Ordering::Relaxed);
        assert!(!m.signal_path().is_bit_perfect);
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
}
