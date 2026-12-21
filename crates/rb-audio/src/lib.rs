pub mod analysis;
mod decoder;
pub mod dsp;
pub mod opus_codec;
#[cfg(target_os = "windows")]
pub mod wasapi_out;

pub use analysis::{
    AlbumDrSummary, TrackDrResult, TrackReplayGainUpdate, analyze_album_dr, compute_track_dr_range,
    compute_waveform_peaks, compute_waveform_peaks_range, scan_album_replay_gain,
    scan_replay_gain, stream_as_wav,
};
pub use dsp::{
    CrossfeedConfig, DownmixMode, DspKind, EQ_BAND_CENTERS_HZ, EqConfig, ParametricBand,
    ParametricEqConfig, ParametricFilterKind, SPECTRUM_BANDS, SkipSilenceConfig,
    TrackCrossfadeConfig, equal_power_gains, parse_autoeq_txt,
};

pub const SCOPE_SAMPLES: usize = 128;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};
use crossbeam_channel::{Receiver, Sender, TryRecvError, unbounded};
use decoder::OpenedDecoder;
use dsp::{DspRack, SpectrumAnalyzer};
use rb_core::{PlaybackState, Track, TrackId};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use thiserror::Error;
use tracing::{debug, error, info, warn};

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
    Shutdown,
}

#[derive(Debug, Clone)]
enum OutputRequest {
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
    position_ms: AtomicU64,
    duration_ms: AtomicU64,
    state: AtomicU8,
    paused_gate: AtomicBool,
    flush_req: AtomicU64,
    flush_ack: AtomicU64,
    volume_bits: AtomicU32,
    peak_left_bits: AtomicU32,
    peak_right_bits: AtomicU32,
    rms_left_bits: AtomicU32,
    rms_right_bits: AtomicU32,
    output_sample_rate: AtomicU32,
    output_channels: AtomicU32,
    effective_output_mode: AtomicU8,
    source_sample_rate: AtomicU32,
    source_bit_depth: AtomicU8,
    resampler_active: AtomicBool,
    active_rg_linear_bits: AtomicU32,
    active_dsp_mask: AtomicU32,
    pub(crate) underrun_count: AtomicU64,
    spectrum: [AtomicU32; SPECTRUM_BANDS],
    scope: [AtomicU32; SCOPE_SAMPLES],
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
            position_ms: AtomicU64::new(0),
            duration_ms: AtomicU64::new(0),
            state: AtomicU8::new(0),
            paused_gate: AtomicBool::new(true),
            flush_req: AtomicU64::new(0),
            flush_ack: AtomicU64::new(0),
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
        }
    }
}

impl SharedPlaybackMetrics {
    pub fn position_ms(&self) -> u64 {
        self.position_ms.load(Ordering::Relaxed)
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

    fn set_state(&self, st: PlaybackState) {
        let code = match st {
            PlaybackState::Stopped => 0,
            PlaybackState::Playing => 1,
            PlaybackState::Paused => 2,
        };
        self.state.store(code, Ordering::Relaxed);
        self.paused_gate
            .store(st != PlaybackState::Playing, Ordering::Relaxed);
    }

    fn clear_meters(&self) {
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

/// Enumerates available audio output device names on the host.
pub fn list_output_devices() -> Vec<String> {
    let host = cpal::default_host();
    let Ok(devices) = host.output_devices() else {
        return Vec::new();
    };
    devices
        .filter_map(|d| d.description().ok().map(|desc| desc.name().to_string()))
        .collect()
}

const RING_CAPACITY: usize = 48_000 * 2 * 4;

pub(crate) struct SmoothGain {
    current: f32,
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

    #[inline]
    pub(crate) fn step_frame(&mut self, target: f32) -> f32 {
        if (self.current - target).abs() < 1e-5 {
            self.current = target;
        } else {
            self.current += (target - self.current) * 0.01;
        }
        self.current
    }
}

pub struct AudioEngine {
    cmd_tx: Sender<AudioCommand>,
    out_tx: Sender<OutputRequest>,
    pub events: Receiver<AudioEvent>,
    pub metrics: Arc<SharedPlaybackMetrics>,
    worker: Option<JoinHandle<()>>,
    output_mgr: Option<JoinHandle<()>>,
}

impl AudioEngine {
    /// Initializes the audio output manager and decoder thread.
    /// Falls back to a headless silent sink if no hardware output device exists.
    pub fn start() -> Result<Self, AudioError> {
        let (cmd_tx, cmd_rx) = unbounded::<AudioCommand>();
        let (evt_tx, evt_rx) = unbounded::<AudioEvent>();
        let (out_tx, out_rx) = unbounded::<OutputRequest>();
        let metrics = Arc::new(SharedPlaybackMetrics::default());

        // Spawn output manager thread that owns the active cpal::Stream and handles hot device switches.
        let (init_done_tx, init_done_rx) = crossbeam_channel::bounded::<(rtrb::Producer<f32>, u32, usize)>(1);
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

        let (producer, out_rate, out_channels) = init_done_rx
            .recv()
            .unwrap_or_else(|_| {
                let (p, _) = rtrb::RingBuffer::<f32>::new(RING_CAPACITY);
                (p, 44100, 2)
            });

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
            cmd_tx,
            out_tx,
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
                let _ = self.out_tx.send(OutputRequest::UserConfig { device, mode });
                let _ = self.cmd_tx.send(AudioCommand::SetOutputConfig { device: None, mode });
            }
            other => {
                let _ = self.cmd_tx.send(other);
            }
        }
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(AudioCommand::Shutdown);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
        drop(self.out_tx.clone());
        if let Some(handle) = self.output_mgr.take() {
            // Unblock out_rx by dropping AudioEngine fields after signal
            let _ = handle;
        }
    }
}

fn output_manager_loop(
    out_rx: Receiver<OutputRequest>,
    cmd_tx: Sender<AudioCommand>,
    evt_tx: Sender<AudioEvent>,
    metrics: Arc<SharedPlaybackMetrics>,
    mut init_done_tx: Option<Sender<(rtrb::Producer<f32>, u32, usize)>>,
) {
    let mut active_stream: Option<Stream> = None;
    #[cfg(target_os = "windows")]
    let mut wasapi_handle: Option<wasapi_out::WasapiExclusiveHandle> = None;
    let mut null_stop: Option<Arc<AtomicBool>> = None;
    let mut requested_device: Option<String> = None;
    let mut requested_mode: OutputMode = OutputMode::Shared;
    let mut preferred_rate: Option<u32> = None;

    loop {
        // Drop previous sink before creating a new one so device handles release cleanly.
        active_stream.take();
        #[cfg(target_os = "windows")]
        wasapi_handle.take();
        if let Some(stop_flag) = null_stop.take() {
            stop_flag.store(true, Ordering::Relaxed);
        }

        let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(RING_CAPACITY);

        #[cfg(target_os = "windows")]
        let exclusive_attempt = if requested_mode == OutputMode::WasapiExclusive {
            match wasapi_out::start_wasapi_exclusive(
                requested_device.as_deref(),
                preferred_rate,
                consumer,
                Arc::clone(&metrics),
            ) {
                Ok(out) => {
                    wasapi_handle = Some(out.handle);
                    Ok((out.rate, out.channels, out.label, OutputMode::WasapiExclusive))
                }
                Err(boxed) => {
                    let (e, returned_consumer) = *boxed;
                    warn!("WASAPI Exclusive failed ({e}); falling back to Shared output");
                    let _ = evt_tx.send(AudioEvent::Error(format!("WASAPI Exclusive fallback: {e}")));
                    Err(returned_consumer)
                }
            }
        } else {
            Err(consumer)
        };

        #[cfg(not(target_os = "windows"))]
        let exclusive_attempt: Result<(u32, usize, String, OutputMode), rtrb::Consumer<f32>> =
            Err(consumer);

        let (rate, channels, dev_label, effective_mode) = match exclusive_attempt {
            Ok(ok) => ok,
            Err(consumer) => match open_cpal_device(requested_device.as_deref()) {
                Ok((device, config, sample_format, label)) => {
                    let r = config.sample_rate;
                    let ch = config.channels as usize;
                    match build_cpal_stream(
                        &device,
                        &config,
                        sample_format,
                        consumer,
                        Arc::clone(&metrics),
                    ) {
                        Ok(stream) => {
                            active_stream = Some(stream);
                            info!(
                                "CPAL output started: {label} ({r} Hz, {ch} ch, {sample_format:?})"
                            );
                            (r, ch, label, OutputMode::Shared)
                        }
                        Err(e) => {
                            warn!("Failed to start output stream ({e}); silent fallback");
                            let (fb_prod, fb_cons) = rtrb::RingBuffer::<f32>::new(RING_CAPACITY);
                            producer = fb_prod;
                            null_stop = Some(spawn_null_sink(fb_cons, Arc::clone(&metrics)));
                            (44100, 2, "Silent Fallback".into(), OutputMode::Shared)
                        }
                    }
                }
                Err(e) => {
                    warn!("Audio output unavailable ({e}); silent fallback");
                    null_stop = Some(spawn_null_sink(consumer, Arc::clone(&metrics)));
                    (44100, 2, "Silent Fallback".into(), OutputMode::Shared)
                }
            },
        };

        let active_rate = rate;
        metrics.output_sample_rate.store(rate, Ordering::Relaxed);
        metrics.output_channels.store(channels as u32, Ordering::Relaxed);
        metrics.set_effective_output_mode(effective_mode);

        if let Some(tx) = init_done_tx.take() {
            let _ = tx.send((producer, rate, channels));
        } else {
            let _ = cmd_tx.send(AudioCommand::SwapOutput {
                producer,
                out_rate: rate,
                out_channels: channels,
                mode: effective_mode,
            });
            let _ = evt_tx.send(AudioEvent::OutputDeviceChanged(format!("{dev_label} ({rate} Hz)")));
        }

        loop {
            match out_rx.recv() {
                Ok(OutputRequest::UserConfig { device, mode }) => {
                    requested_device = device;
                    requested_mode = mode;
                    break;
                }
                Ok(OutputRequest::PreferredRate(new_pref)) => {
                    preferred_rate = Some(new_pref);
                    if requested_mode == OutputMode::WasapiExclusive && active_rate != new_pref {
                        break;
                    }
                }
                Err(_) => return,
            }
        }
    }
}

fn spawn_null_sink(
    mut consumer: rtrb::Consumer<f32>,
    metrics: Arc<SharedPlaybackMetrics>,
) -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    let stop_clone = Arc::clone(&stop);
    let _ = thread::Builder::new().name("rb-null-sink".into()).spawn(move || {
        let mut local_gen = metrics.flush_req.load(Ordering::Relaxed);
        while !stop_clone.load(Ordering::Relaxed) {
            let req = metrics.flush_req.load(Ordering::Acquire);
            if req != local_gen {
                let avail = consumer.slots();
                if avail > 0
                    && let Ok(chunk) = consumer.read_chunk(avail)
                {
                    chunk.commit_all();
                }
                local_gen = req;
                metrics.flush_ack.store(req, Ordering::Release);
            } else {
                let avail = consumer.slots().min(2048);
                if avail > 0
                    && let Ok(chunk) = consumer.read_chunk(avail)
                {
                    chunk.commit_all();
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
    });
    stop
}

fn open_cpal_device(
    target_name: Option<&str>,
) -> Result<(cpal::Device, StreamConfig, SampleFormat, String), AudioError> {
    let host = cpal::default_host();
    let device = if let Some(name) = target_name {
        host.output_devices()
            .map_err(|e| AudioError::Cpal(e.to_string()))?
            .find(|d| d.description().is_ok_and(|desc| desc.name() == name))
            .or_else(|| host.default_output_device())
    } else {
        host.default_output_device()
    }
    .ok_or(AudioError::NoOutputDevice)?;

    let label = device
        .description()
        .map(|d| d.name().to_string())
        .unwrap_or_else(|_| "Default Output".into());
    let supported = device
        .default_output_config()
        .map_err(|e| AudioError::Cpal(e.to_string()))?;
    let sample_format = supported.sample_format();
    let config: StreamConfig = supported.into();
    Ok((device, config, sample_format, label))
}

fn build_cpal_stream(
    device: &cpal::Device,
    config: &StreamConfig,
    sample_format: SampleFormat,
    mut consumer: rtrb::Consumer<f32>,
    metrics: Arc<SharedPlaybackMetrics>,
) -> Result<Stream, AudioError> {
    let err_fn = |err| error!("cpal stream error: {err}");
    let mut local_gen = metrics.flush_req.load(Ordering::Relaxed);
    let out_ch = config.channels as usize;

    let stream = match sample_format {
        SampleFormat::F32 => {
            let fb_metrics = Arc::clone(&metrics);
            let mut smooth_gain = SmoothGain::new(fb_metrics.volume());
            device.build_output_stream(
                *config,
                move |data: &mut [f32], _| {
                    let req = fb_metrics.flush_req.load(Ordering::Acquire);
                    if req != local_gen {
                        let drop_n = consumer.slots();
                        if drop_n > 0
                            && let Ok(chunk) = consumer.read_chunk(drop_n)
                        {
                            chunk.commit_all();
                        }
                        local_gen = req;
                        smooth_gain.current = 0.0;
                        fb_metrics.flush_ack.store(req, Ordering::Release);
                        data.fill(0.0);
                        return;
                    }
                    if fb_metrics.paused_gate.load(Ordering::Relaxed) {
                        if smooth_gain.current > 1e-4 {
                            let avail = consumer.slots().min(data.len());
                            if avail > 0
                                && let Ok(chunk) = consumer.read_chunk(avail)
                            {
                                let (s1, s2) = chunk.as_slices();
                                let n1 = s1.len();
                                data[..n1].copy_from_slice(s1);
                                data[n1..avail].copy_from_slice(s2);
                                chunk.commit_all();
                                smooth_gain.apply_interleaved(&mut data[..avail], out_ch, 0.0);
                            } else {
                                smooth_gain.current = 0.0;
                            }
                            if avail < data.len() {
                                data[avail..].fill(0.0);
                            }
                        } else {
                            smooth_gain.current = 0.0;
                            data.fill(0.0);
                        }
                        return;
                    }
                    let avail = consumer.slots().min(data.len());
                    if avail > 0
                        && let Ok(chunk) = consumer.read_chunk(avail)
                    {
                        let (s1, s2) = chunk.as_slices();
                        let n1 = s1.len();
                        data[..n1].copy_from_slice(s1);
                        data[n1..avail].copy_from_slice(s2);
                        chunk.commit_all();
                        smooth_gain.apply_interleaved(
                            &mut data[..avail],
                            out_ch,
                            fb_metrics.volume(),
                        );
                    }
                    if avail < data.len() {
                        fb_metrics.underrun_count.fetch_add(1, Ordering::Relaxed);
                        data[avail..].fill(0.0);
                    }
                },
                err_fn,
                None,
            )
        }
        SampleFormat::I16 => {
            let fb_metrics = Arc::clone(&metrics);
            let mut smooth_gain = SmoothGain::new(fb_metrics.volume());
            device.build_output_stream(
                *config,
                move |data: &mut [i16], _| {
                    let req = fb_metrics.flush_req.load(Ordering::Acquire);
                    if req != local_gen {
                        let drop_n = consumer.slots();
                        if drop_n > 0
                            && let Ok(chunk) = consumer.read_chunk(drop_n)
                        {
                            chunk.commit_all();
                        }
                        local_gen = req;
                        smooth_gain.current = 0.0;
                        fb_metrics.flush_ack.store(req, Ordering::Release);
                        data.fill(0);
                        return;
                    }
                    if fb_metrics.paused_gate.load(Ordering::Relaxed) {
                        if smooth_gain.current > 1e-4 {
                            let ch = out_ch.max(1);
                            let avail = consumer.slots().min(data.len());
                            if avail > 0
                                && let Ok(chunk) = consumer.read_chunk(avail)
                            {
                                let (s1, s2) = chunk.as_slices();
                                let mut g = smooth_gain.current;
                                for (idx, (dst, &src)) in data[..avail]
                                    .iter_mut()
                                    .zip(s1.iter().chain(s2.iter()))
                                    .enumerate()
                                {
                                    if idx % ch == 0 {
                                        g = smooth_gain.step_frame(0.0);
                                    }
                                    *dst = ((src * g).clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                                }
                                chunk.commit_all();
                            } else {
                                smooth_gain.current = 0.0;
                            }
                            if avail < data.len() {
                                data[avail..].fill(0);
                            }
                        } else {
                            smooth_gain.current = 0.0;
                            data.fill(0);
                        }
                        return;
                    }
                    let target_vol = fb_metrics.volume();
                    let ch = out_ch.max(1);
                    let avail = consumer.slots().min(data.len());
                    if avail > 0
                        && let Ok(chunk) = consumer.read_chunk(avail)
                    {
                        let (s1, s2) = chunk.as_slices();
                        let mut g = smooth_gain.current;
                        for (idx, (dst, &src)) in
                            data[..avail].iter_mut().zip(s1.iter().chain(s2.iter())).enumerate()
                        {
                            if idx % ch == 0 {
                                g = smooth_gain.step_frame(target_vol);
                            }
                            *dst = ((src * g).clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                        }
                        chunk.commit_all();
                    }
                    if avail < data.len() {
                        fb_metrics.underrun_count.fetch_add(1, Ordering::Relaxed);
                        data[avail..].fill(0);
                    }
                },
                err_fn,
                None,
            )
        }
        other => {
            return Err(AudioError::Cpal(format!(
                "unsupported output sample format: {other:?}"
            )));
        }
    }
    .map_err(|e| AudioError::Cpal(e.to_string()))?;

    stream.play().map_err(|e| AudioError::Cpal(e.to_string()))?;
    Ok(stream)
}

fn trigger_flush(metrics: &SharedPlaybackMetrics) {
    let next = metrics.flush_req.fetch_add(1, Ordering::AcqRel) + 1;
    let deadline = std::time::Instant::now() + Duration::from_millis(15);
    while metrics.flush_ack.load(Ordering::Acquire) < next {
        if std::time::Instant::now() >= deadline {
            debug!("Audio ringbuffer flush timed out after 15 ms");
            break;
        }
        thread::sleep(Duration::from_millis(1));
    }
}

fn coalesce_commands(first: AudioCommand, rx: &Receiver<AudioCommand>) -> Vec<AudioCommand> {
    let mut out = Vec::with_capacity(4);
    for cmd in std::iter::once(first).chain(rx.try_iter()) {
        match &cmd {
            AudioCommand::SeekMs(_) => {
                if let Some(pos) = out.iter().rposition(|c| matches!(c, AudioCommand::SeekMs(_))) {
                    let has_reset_after = out[pos + 1..]
                        .iter()
                        .any(|c| matches!(c, AudioCommand::PlayTrack { .. } | AudioCommand::Stop));
                    if !has_reset_after {
                        out.remove(pos);
                    }
                }
            }
            AudioCommand::PlayTrack { .. } | AudioCommand::Stop => {
                out.retain(|c| !matches!(c, AudioCommand::SeekMs(_)));
            }
            AudioCommand::SetEq(_) => out.retain(|c| !matches!(c, AudioCommand::SetEq(_))),
            AudioCommand::SetCrossfeed(_) => {
                out.retain(|c| !matches!(c, AudioCommand::SetCrossfeed(_)));
            }
            AudioCommand::SetLimiter(_) => {
                out.retain(|c| !matches!(c, AudioCommand::SetLimiter(_)));
            }
            AudioCommand::QueueNext(_) => {
                out.retain(|c| !matches!(c, AudioCommand::QueueNext(_)));
            }
            _ => {}
        }
        out.push(cmd);
    }
    out
}

fn maybe_request_native_rate(
    src_rate: u32,
    out_rate: u32,
    output_mode: OutputMode,
    last_negotiated_rate: &mut Option<u32>,
    out_tx: &Sender<OutputRequest>,
) {
    if output_mode == OutputMode::WasapiExclusive
        && src_rate >= 8_000
        && src_rate != out_rate
        && *last_negotiated_rate != Some(src_rate)
    {
        *last_negotiated_rate = Some(src_rate);
        debug!("Requesting WASAPI Exclusive native sample rate {src_rate} Hz (current {out_rate} Hz)");
        let _ = out_tx.send(OutputRequest::PreferredRate(src_rate));
    }
}

struct ActiveCrossfade {
    next: OpenedDecoder,
    next_dsp: DspRack,
    total_frames: u64,
    elapsed_frames: u64,
}

fn tracks_share_album(a: &Track, b: &Track) -> bool {
    let Some(alb_a) = a.tags.get_first("ALBUM").map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let Some(alb_b) = b.tags.get_first("ALBUM").map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    if !alb_a.eq_ignore_ascii_case(alb_b) {
        return false;
    }
    let art_a = a
        .tags
        .get_first("ALBUMARTIST")
        .or_else(|| a.tags.get_first("ARTIST"))
        .unwrap_or("")
        .trim();
    let art_b = b
        .tags
        .get_first("ALBUMARTIST")
        .or_else(|| b.tags.get_first("ARTIST"))
        .unwrap_or("")
        .trim();
    art_a.eq_ignore_ascii_case(art_b)
}

#[allow(clippy::too_many_arguments)]
fn publish_audio_telemetry(
    slice: &[f32],
    out_channels: usize,
    out_rate: u32,
    new_buffered: usize,
    rel_pos_ms: u64,
    spectrum: &mut SpectrumAnalyzer,
    metrics: &SharedPlaybackMetrics,
) {
    let vol = metrics.volume();
    let (mut pl, mut pr) = (0.0_f32, 0.0_f32);
    let (mut sum_sq_l, mut sum_sq_r) = (0.0_f32, 0.0_f32);
    let ch = out_channels.max(1);
    let mut frames = 0_usize;
    for frame in slice.chunks(ch) {
        let l = frame[0] * vol;
        let r = if frame.len() > 1 { frame[1] * vol } else { l };
        pl = pl.max(l.abs());
        pr = pr.max(r.abs());
        sum_sq_l += l * l;
        sum_sq_r += r * r;
        frames += 1;
    }
    let (rms_l, rms_r) = if frames > 0 {
        (
            (sum_sq_l / frames as f32).sqrt(),
            (sum_sq_r / frames as f32).sqrt(),
        )
    } else {
        (0.0, 0.0)
    };
    metrics.peak_left_bits.store(pl.to_bits(), Ordering::Relaxed);
    metrics.peak_right_bits.store(pr.to_bits(), Ordering::Relaxed);
    metrics.rms_left_bits.store(rms_l.to_bits(), Ordering::Relaxed);
    metrics.rms_right_bits.store(rms_r.to_bits(), Ordering::Relaxed);

    if frames > 0 {
        for (i, slot) in metrics.scope.iter().enumerate() {
            let f_idx = (i * frames) / SCOPE_SAMPLES;
            let base = f_idx * ch;
            let l = slice[base] * vol;
            let r = if ch > 1 { slice[base + 1] * vol } else { l };
            slot.store((0.5 * (l + r)).to_bits(), Ordering::Relaxed);
        }
    }

    let bands = spectrum.push_interleaved(slice, out_channels, out_rate);
    for (i, &val) in bands.iter().enumerate() {
        metrics.spectrum[i].store(val.to_bits(), Ordering::Relaxed);
    }

    let buffered_ms =
        (new_buffered as u64 * 1000) / (out_rate as u64 * ch as u64).max(1);
    let dac_pos_ms = rel_pos_ms.saturating_sub(buffered_ms);
    metrics.position_ms.store(dac_pos_ms, Ordering::Relaxed);
}

#[allow(clippy::too_many_arguments)]
fn activate_next_track(
    opened: OpenedDecoder,
    current: &mut Option<OpenedDecoder>,
    out_rate: u32,
    output_mode: OutputMode,
    last_negotiated_rate: &mut Option<u32>,
    out_tx: &Sender<OutputRequest>,
    metrics: &SharedPlaybackMetrics,
    evt_tx: &Sender<AudioEvent>,
) {
    let dur = opened.track.effective_duration_ms();
    let tid = opened.track.id;
    let pos_ms = opened.current_relative_ms();
    maybe_request_native_rate(
        opened.src_rate,
        out_rate,
        output_mode,
        last_negotiated_rate,
        out_tx,
    );
    *current = Some(opened);
    if let Some(cur) = current.as_ref() {
        metrics
            .source_sample_rate
            .store(cur.src_rate, Ordering::Relaxed);
        metrics.source_bit_depth.store(
            cur.track.audio.bit_depth.unwrap_or(0),
            Ordering::Relaxed,
        );
        metrics
            .resampler_active
            .store(cur.src_rate != out_rate, Ordering::Relaxed);
        metrics
            .active_rg_linear_bits
            .store(cur.rg_linear().to_bits(), Ordering::Relaxed);
    }
    metrics.duration_ms.store(dur, Ordering::Relaxed);
    metrics.position_ms.store(pos_ms, Ordering::Relaxed);
    let _ = evt_tx.send(AudioEvent::TrackStarted(tid));
    debug!("Transitioned playback to track {}", tid.0);
}

fn decoder_loop(
    cmd_rx: Receiver<AudioCommand>,
    out_tx: Sender<OutputRequest>,
    evt_tx: Sender<AudioEvent>,
    metrics: Arc<SharedPlaybackMetrics>,
    mut producer: rtrb::Producer<f32>,
    mut out_rate: u32,
    mut out_channels: usize,
) {
    boost_audio_thread_priority(false);
    let _timer_guard = TimerPeriodGuard::acquire(1);

    let mut current: Option<OpenedDecoder> = None;
    let mut next_queued: Option<(Track, f32)> = None;
    let mut preloaded_next: Option<OpenedDecoder> = None;
    let mut active_xfade: Option<ActiveCrossfade> = None;
    let mut crossfade_cfg = TrackCrossfadeConfig::default();
    let mut xfade_mix_buf: Vec<f32> = Vec::new();
    let mut preload_gen: u64 = 0;
    let mut preload_in_flight = false;
    let (preload_tx, preload_rx) = unbounded::<(u64, u32, Result<OpenedDecoder, AudioError>)>();
    let mut dsp = DspRack::new(out_rate);
    let mut spectrum = SpectrumAnalyzer::new();
    let mut output_mode = OutputMode::Shared;
    let mut last_negotiated_rate: Option<u32> = None;
    let mut pending_cmd: Option<AudioCommand> = None;

    loop {
        let first_cmd = if let Some(c) = pending_cmd.take() {
            Some(c)
        } else if current.is_some() && metrics.state() == PlaybackState::Playing {
            match cmd_rx.try_recv() {
                Ok(c) => Some(c),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(AudioCommand::Shutdown),
            }
        } else {
            match cmd_rx.recv_timeout(Duration::from_millis(25)) {
                Ok(c) => Some(c),
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => None,
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                    Some(AudioCommand::Shutdown)
                }
            }
        };

        if let Some(first) = first_cmd {
            let mut should_exit = false;
            for c in coalesce_commands(first, &cmd_rx) {
                match c {
                    AudioCommand::Shutdown => {
                        should_exit = true;
                        break;
                    }
                    AudioCommand::SetOutputConfig { mode, .. } => {
                        output_mode = mode;
                        last_negotiated_rate = None;
                    }
                    AudioCommand::SwapOutput {
                        producer: new_prod,
                        out_rate: new_rate,
                        out_channels: new_ch,
                        mode,
                    } => {
                        output_mode = mode;
                        producer = new_prod;
                        out_rate = new_rate;
                        out_channels = new_ch;
                        dsp.set_sample_rate(out_rate);
                        if let Some(ref mut cur) = current
                            && let Err(e) = cur.reconfigure_output_rate(out_rate)
                        {
                            warn!("Failed to reconfigure current resampler to {out_rate} Hz: {e}");
                        }
                        if let Some(ref cur) = current {
                            metrics
                                .resampler_active
                                .store(cur.src_rate != out_rate, Ordering::Relaxed);
                        }
                        if let Some(ref mut nxt) = preloaded_next
                            && let Err(e) = nxt.reconfigure_output_rate(out_rate)
                        {
                            warn!("Failed to reconfigure preloaded resampler to {out_rate} Hz: {e}");
                        }
                        if let Some(ref mut xf) = active_xfade {
                            xf.next_dsp.set_sample_rate(out_rate);
                            if let Err(e) = xf.next.reconfigure_output_rate(out_rate) {
                                warn!("Failed to reconfigure crossfade resampler to {out_rate} Hz: {e}");
                            }
                        }
                    }
                    AudioCommand::SetVolume(v) => {
                        metrics
                            .volume_bits
                            .store(v.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
                    }
                    AudioCommand::SetEq(cfg) => {
                        if let Some(ref mut xf) = active_xfade {
                            xf.next_dsp.eq.recompute(cfg.clone());
                        }
                        dsp.eq.recompute(cfg);
                    }
                    AudioCommand::SetParametricEq(cfg) => {
                        if let Some(ref mut xf) = active_xfade {
                            xf.next_dsp.parametric_eq.recompute(cfg.clone());
                        }
                        dsp.parametric_eq.recompute(cfg);
                    }
                    AudioCommand::SetCrossfeed(cfg) => {
                        if let Some(ref mut xf) = active_xfade {
                            xf.next_dsp.crossfeed.recompute(cfg.clone());
                        }
                        dsp.crossfeed.recompute(cfg);
                    }
                    AudioCommand::SetSkipSilence(cfg) => {
                        if let Some(ref mut xf) = active_xfade {
                            xf.next_dsp.skip_silence.recompute(cfg.clone());
                        }
                        dsp.skip_silence.recompute(cfg);
                    }
                    AudioCommand::SetDownmix(mode) => {
                        if let Some(ref mut xf) = active_xfade {
                            xf.next_dsp.downmix.mode = mode;
                        }
                        dsp.downmix.mode = mode;
                    }
                    AudioCommand::SetDspOrder(order) => {
                        if !order.is_empty() {
                            if let Some(ref mut xf) = active_xfade {
                                xf.next_dsp.order = order.clone();
                            }
                            dsp.order = order;
                        }
                    }
                    AudioCommand::SetLimiter(enabled) => {
                        if let Some(ref mut xf) = active_xfade {
                            xf.next_dsp.limiter.enabled = enabled;
                        }
                        dsp.limiter.enabled = enabled;
                    }
                    AudioCommand::SetTrackCrossfade(cfg) => {
                        crossfade_cfg = cfg;
                    }
                    AudioCommand::Pause => {
                        if current.is_some() {
                            metrics.set_state(PlaybackState::Paused);
                        }
                    }
                    AudioCommand::Resume => {
                        if current.is_some() {
                            metrics.set_state(PlaybackState::Playing);
                        }
                    }
                    AudioCommand::Stop => {
                        current = None;
                        next_queued = None;
                        preloaded_next = None;
                        active_xfade = None;
                        preload_gen = preload_gen.wrapping_add(1);
                        preload_in_flight = false;
                        dsp.reset();
                        spectrum.reset();
                        metrics.set_state(PlaybackState::Stopped);
                        metrics.position_ms.store(0, Ordering::Relaxed);
                        metrics.source_sample_rate.store(0, Ordering::Relaxed);
                        metrics.source_bit_depth.store(0, Ordering::Relaxed);
                        metrics.resampler_active.store(false, Ordering::Relaxed);
                        metrics
                            .active_rg_linear_bits
                            .store(1.0_f32.to_bits(), Ordering::Relaxed);
                        metrics.clear_meters();
                        trigger_flush(&metrics);
                    }
                    AudioCommand::SeekMs(ms) => {
                        if let Some(ref mut cur) = current {
                            active_xfade = None;
                            trigger_flush(&metrics);
                            dsp.reset();
                            cur.seek_relative_ms(ms);
                            metrics.position_ms.store(ms, Ordering::Relaxed);
                        }
                    }
                    AudioCommand::QueueNext(next) => {
                        next_queued = next;
                        preloaded_next = None;
                        active_xfade = None;
                        preload_gen = preload_gen.wrapping_add(1);
                        preload_in_flight = false;
                    }
                    AudioCommand::PlayTrack {
                        track,
                        replay_gain_linear,
                    } => {
                        trigger_flush(&metrics);
                        dsp.reset();
                        spectrum.reset();
                        preloaded_next = None;
                        active_xfade = None;
                        preload_gen = preload_gen.wrapping_add(1);
                        preload_in_flight = false;
                        let dur = track.effective_duration_ms();
                        let tid = track.id;
                        match OpenedDecoder::open(track, replay_gain_linear, out_rate) {
                            Ok(opened) => {
                                maybe_request_native_rate(
                                    opened.src_rate,
                                    out_rate,
                                    output_mode,
                                    &mut last_negotiated_rate,
                                    &out_tx,
                                );
                                current = Some(opened);
                                if let Some(ref mut cur) = current {
                                    // Pre-fill ~60 ms before unmuting hardware output so Play never triggers a startup underrun.
                                    let prefill_cap =
                                        ((out_rate as usize * out_channels.max(1) * 6) / 100)
                                            .min(producer.slots());
                                    let mut prefilled = 0_usize;
                                    while prefilled < prefill_cap {
                                        if cur.out_pending_pos >= cur.out_pending.len() {
                                            match cur.decode_more(out_channels, &mut dsp) {
                                                Ok(true) => {}
                                                _ => break,
                                            }
                                        }
                                        let rem = &cur.out_pending[cur.out_pending_pos..];
                                        let n = rem.len().min(prefill_cap - prefilled).min(producer.slots());
                                        if n == 0 {
                                            break;
                                        }
                                        if let Ok(mut chunk) = producer.write_chunk(n) {
                                            let slice = &rem[..n];
                                            let (d1, d2) = chunk.as_mut_slices();
                                            let n1 = d1.len();
                                            d1.copy_from_slice(&slice[..n1]);
                                            d2.copy_from_slice(&slice[n1..]);
                                            chunk.commit_all();
                                            cur.out_pending_pos += n;
                                            prefilled += n;
                                        } else {
                                            break;
                                        }
                                    }

                                    metrics
                                        .source_sample_rate
                                        .store(cur.src_rate, Ordering::Relaxed);
                                    metrics.source_bit_depth.store(
                                        cur.track.audio.bit_depth.unwrap_or(0),
                                        Ordering::Relaxed,
                                    );
                                    metrics
                                        .resampler_active
                                        .store(cur.src_rate != out_rate, Ordering::Relaxed);
                                    metrics
                                        .active_rg_linear_bits
                                        .store(cur.rg_linear().to_bits(), Ordering::Relaxed);
                                }
                                metrics.duration_ms.store(dur, Ordering::Relaxed);
                                metrics.position_ms.store(0, Ordering::Relaxed);
                                metrics.set_state(PlaybackState::Playing);
                                let _ = evt_tx.send(AudioEvent::TrackStarted(tid));
                            }
                            Err(e) => {
                                error!("Failed to open track: {e}");
                                let _ = evt_tx.send(AudioEvent::Error(e.to_string()));
                                current = None;
                                metrics.set_state(PlaybackState::Stopped);
                                metrics.clear_meters();
                            }
                        }
                    }
                }
            }
            metrics
                .active_dsp_mask
                .store(dsp.active_mask(), Ordering::Relaxed);
            if should_exit {
                break;
            }
            continue;
        }

        if metrics.state() != PlaybackState::Playing {
            continue;
        }

        // Drain completed off-thread gapless preloads without blocking playback.
        while let Ok((pgen, pre_rate, res)) = preload_rx.try_recv() {
            if pgen != preload_gen {
                continue;
            }
            preload_in_flight = false;
            match res {
                Ok(mut opened) => {
                    if pre_rate != out_rate
                        && let Err(e) = opened.reconfigure_output_rate(out_rate)
                    {
                        warn!("Failed to reconfigure preloaded resampler to {out_rate} Hz: {e}");
                    }
                    preloaded_next = Some(opened);
                }
                Err(e) => {
                    let _ = evt_tx.send(AudioEvent::Error(e.to_string()));
                }
            }
        }

        if let Some(ref mut cur) = current
            && let Some(title) = cur.poll_stream_title()
        {
            let _ = evt_tx.send(AudioEvent::StreamMetadata {
                track_id: cur.track.id,
                title,
            });
        }

        // Pre-open queued track off-thread ahead of EOF (or crossfade window) so disk I/O / probing never stalls playback.
        let preload_lead_ms = (crossfade_cfg.duration_ms as u64 + 3_000).max(8_000);
        if active_xfade.is_none()
            && preloaded_next.is_none()
            && !preload_in_flight
            && let Some(ref cur) = current
            && !cur.track.is_stream()
            && cur.remaining_ms() <= preload_lead_ms
            && let Some((next_track, next_rg)) = next_queued.take()
        {
            preload_in_flight = true;
            let pgen = preload_gen;
            let tx = preload_tx.clone();
            let target_rate = out_rate;
            let _ = thread::Builder::new().name("rb-audio-preload".into()).spawn(move || {
                let res = OpenedDecoder::open(next_track, next_rg, target_rate);
                let _ = tx.send((pgen, target_rate, res));
            });
        }

        if current.is_none() {
            continue;
        }

        // Maintain ~800 ms ringbuffer fill to absorb OS/disk/GPU scheduling spikes without dropouts.
        let free = producer.slots();
        let target_buffered = ((out_rate as usize * out_channels.max(1) * 80) / 100)
            .clamp(16384, RING_CAPACITY.saturating_sub(2048));
        let buffered = RING_CAPACITY.saturating_sub(free);
        let headroom = target_buffered.saturating_sub(buffered).min(free);
        if headroom < 512 {
            match cmd_rx.recv_timeout(Duration::from_millis(4)) {
                Ok(c) => pending_cmd = Some(c),
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            }
            continue;
        }

        if active_xfade.is_none()
            && crossfade_cfg.enabled
            && crossfade_cfg.duration_ms >= 200
            && let Some(ref cur) = current
            && !cur.track.is_stream()
            && cur.remaining_ms() <= crossfade_cfg.duration_ms as u64
            && let Some(nxt) = preloaded_next.take()
        {
            if crossfade_cfg.skip_same_album && tracks_share_album(&cur.track, &nxt.track) {
                preloaded_next = Some(nxt);
            } else {
                let total_frames =
                    ((crossfade_cfg.duration_ms as u64 * out_rate as u64) / 1000).max(1);
                debug!(
                    "Starting {} ms crossfade from track {} to {}",
                    crossfade_cfg.duration_ms, cur.track.id.0, nxt.track.id.0
                );
                active_xfade = Some(ActiveCrossfade {
                    next: nxt,
                    next_dsp: dsp.clone_reset(out_rate),
                    total_frames,
                    elapsed_frames: 0,
                });
            }
        }

        let Some(cur) = current.as_mut() else {
            continue;
        };
        if cur.out_pending_pos >= cur.out_pending.len() {
            match cur.decode_more(out_channels, &mut dsp) {
                Ok(true) => {}
                Ok(false) => {
                    let finished_id = cur.track.id;
                    let _ = evt_tx.send(AudioEvent::TrackFinished(finished_id));

                    if let Some(xf) = active_xfade.take() {
                        dsp = xf.next_dsp;
                        activate_next_track(
                            xf.next,
                            &mut current,
                            out_rate,
                            output_mode,
                            &mut last_negotiated_rate,
                            &out_tx,
                            &metrics,
                            &evt_tx,
                        );
                        continue;
                    }

                    let next_opened = preloaded_next.take().or_else(|| {
                        let (t, rg) = next_queued.take()?;
                        match OpenedDecoder::open(t, rg, out_rate) {
                            Ok(opened) => Some(opened),
                            Err(e) => {
                                error!("Failed to open next gapless track: {e}");
                                let _ = evt_tx.send(AudioEvent::Error(e.to_string()));
                                None
                            }
                        }
                    });

                    if let Some(opened) = next_opened {
                        activate_next_track(
                            opened,
                            &mut current,
                            out_rate,
                            output_mode,
                            &mut last_negotiated_rate,
                            &out_tx,
                            &metrics,
                            &evt_tx,
                        );
                        continue;
                    }

                    current = None;
                    dsp.reset();
                    spectrum.reset();
                    metrics.set_state(PlaybackState::Stopped);
                    metrics.position_ms.store(0, Ordering::Relaxed);
                    metrics.clear_meters();
                    continue;
                }
                Err(e) => {
                    active_xfade = None;
                    let _ = evt_tx.send(AudioEvent::Error(e.to_string()));
                    current = None;
                    metrics.set_state(PlaybackState::Stopped);
                    metrics.clear_meters();
                    continue;
                }
            }
        }

        let Some(cur) = current.as_mut() else {
            continue;
        };

        if let Some(mut xf) = active_xfade.take() {
            let mut next_eof = false;
            if xf.next.out_pending_pos >= xf.next.out_pending.len() {
                match xf.next.decode_more(out_channels, &mut xf.next_dsp) {
                    Ok(true) => {}
                    Ok(false) => next_eof = true,
                    Err(e) => {
                        warn!("Crossfade next track decode error: {e}");
                        let _ = evt_tx.send(AudioEvent::Error(e.to_string()));
                        next_eof = true;
                    }
                }
            }

            if !next_eof {
                let ch = out_channels.max(1);
                let max_frames = (headroom / ch).max(1);
                let cur_avail_frames = (cur.out_pending.len() - cur.out_pending_pos) / ch;
                let next_avail_frames = (xf.next.out_pending.len() - xf.next.out_pending_pos) / ch;
                let rem_xfade_frames = xf.total_frames.saturating_sub(xf.elapsed_frames) as usize;
                let mix_frames = max_frames
                    .min(cur_avail_frames)
                    .min(next_avail_frames)
                    .min(rem_xfade_frames);

                if mix_frames > 0 {
                    let mix_samples = mix_frames * ch;
                    xfade_mix_buf.clear();
                    xfade_mix_buf.reserve(mix_samples);
                    let cur_slice = &cur.out_pending[cur.out_pending_pos..cur.out_pending_pos + mix_samples];
                    let next_slice =
                        &xf.next.out_pending[xf.next.out_pending_pos..xf.next.out_pending_pos + mix_samples];
                    for f in 0..mix_frames {
                        let progress = (xf.elapsed_frames + f as u64) as f32 / xf.total_frames as f32;
                        let (g_out, g_in) = equal_power_gains(progress);
                        let base = f * ch;
                        for c in 0..ch {
                            xfade_mix_buf.push(cur_slice[base + c] * g_out + next_slice[base + c] * g_in);
                        }
                    }

                    if let Ok(mut chunk) = producer.write_chunk(mix_samples) {
                        let (d1, d2) = chunk.as_mut_slices();
                        let n1 = d1.len();
                        d1.copy_from_slice(&xfade_mix_buf[..n1]);
                        d2.copy_from_slice(&xfade_mix_buf[n1..]);
                        chunk.commit_all();
                        cur.out_pending_pos += mix_samples;
                        xf.next.out_pending_pos += mix_samples;
                        xf.elapsed_frames += mix_frames as u64;
                        publish_audio_telemetry(
                            &xfade_mix_buf,
                            out_channels,
                            out_rate,
                            buffered + mix_samples,
                            cur.current_relative_ms(),
                            &mut spectrum,
                            &metrics,
                        );
                    }
                }

                if xf.elapsed_frames >= xf.total_frames {
                    let finished_id = cur.track.id;
                    let _ = evt_tx.send(AudioEvent::TrackFinished(finished_id));
                    dsp = xf.next_dsp;
                    activate_next_track(
                        xf.next,
                        &mut current,
                        out_rate,
                        output_mode,
                        &mut last_negotiated_rate,
                        &out_tx,
                        &metrics,
                        &evt_tx,
                    );
                } else {
                    active_xfade = Some(xf);
                }
                continue;
            }
        }

        let remaining = &cur.out_pending[cur.out_pending_pos..];
        let to_write = remaining.len().min(headroom);
        if to_write > 0
            && let Ok(mut chunk) = producer.write_chunk(to_write)
        {
            let slice = &remaining[..to_write];
            let (d1, d2) = chunk.as_mut_slices();
            let n1 = d1.len();
            d1.copy_from_slice(&slice[..n1]);
            d2.copy_from_slice(&slice[n1..]);
            chunk.commit_all();
            cur.out_pending_pos += to_write;
            publish_audio_telemetry(
                slice,
                out_channels,
                out_rate,
                buffered + to_write,
                cur.current_relative_ms(),
                &mut spectrum,
                &metrics,
            );
        }
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn boost_audio_thread_priority(highest: bool) {
    const THREAD_PRIORITY_ABOVE_NORMAL: i32 = 1;
    const THREAD_PRIORITY_HIGHEST: i32 = 2;
    unsafe extern "system" {
        fn GetCurrentThread() -> isize;
        fn SetThreadPriority(h_thread: isize, n_priority: i32) -> i32;
    }
    let prio = if highest {
        THREAD_PRIORITY_HIGHEST
    } else {
        THREAD_PRIORITY_ABOVE_NORMAL
    };
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), prio);
    }
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn boost_audio_thread_priority(_highest: bool) {}

#[cfg(target_os = "windows")]
struct TimerPeriodGuard(u32);

#[cfg(target_os = "windows")]
impl TimerPeriodGuard {
    fn acquire(period_ms: u32) -> Self {
        #[link(name = "winmm")]
        unsafe extern "system" {
            fn timeBeginPeriod(u_period: u32) -> u32;
        }
        unsafe {
            let _ = timeBeginPeriod(period_ms);
        }
        Self(period_ms)
    }
}

#[cfg(target_os = "windows")]
impl Drop for TimerPeriodGuard {
    fn drop(&mut self) {
        #[link(name = "winmm")]
        unsafe extern "system" {
            fn timeEndPeriod(u_period: u32) -> u32;
        }
        unsafe {
            let _ = timeEndPeriod(self.0);
        }
    }
}

#[cfg(not(target_os = "windows"))]
struct TimerPeriodGuard;

#[cfg(not(target_os = "windows"))]
impl TimerPeriodGuard {
    fn acquire(_period_ms: u32) -> Self {
        Self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalesce_commands_collapses_scrub_seeks_but_preserves_play_then_seek() {
        let (tx, rx) = unbounded();
        tx.send(AudioCommand::SeekMs(200)).unwrap();
        tx.send(AudioCommand::SeekMs(500)).unwrap();
        tx.send(AudioCommand::Stop).unwrap();
        tx.send(AudioCommand::SeekMs(900)).unwrap();
        let out = coalesce_commands(AudioCommand::SeekMs(100), &rx);
        assert_eq!(out.len(), 2);
        assert!(matches!(out[0], AudioCommand::Stop));
        assert!(matches!(out[1], AudioCommand::SeekMs(900)));
    }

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
}
