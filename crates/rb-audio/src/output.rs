#[cfg(target_os = "windows")]
use crate::wasapi_out;
use crate::{
    AudioCommand, AudioError, AudioEvent, OutputMode, OutputRequest, RING_CAPACITY,
    SharedPlaybackMetrics, SmoothGain,
};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};
use crossbeam_channel::{Receiver, Sender};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tracing::{debug, error, info, warn};

/// Enumerates available audio output device names on the host.
pub fn list_output_devices() -> Vec<String> {
    let host = cpal::default_host();
    let devices = match host.output_devices() {
        Ok(d) => d,
        Err(e) => {
            warn!("Failed to enumerate audio output devices: {e}");
            return Vec::new();
        }
    };
    devices
        .filter_map(|d| match d.description() {
            Ok(desc) => Some(desc.name().to_string()),
            Err(e) => {
                debug!("Skipping unreadable audio output device: {e}");
                None
            }
        })
        .collect()
}

pub(crate) type InitOutputInfo = Option<(rtrb::Producer<f32>, u32, usize)>;

pub(crate) fn output_manager_loop(
    out_rx: Receiver<OutputRequest>,
    cmd_tx: Sender<AudioCommand>,
    evt_tx: Sender<AudioEvent>,
    metrics: Arc<SharedPlaybackMetrics>,
    mut init_done_tx: Option<Sender<InitOutputInfo>>,
) {
    let mut active_stream: Option<Stream> = None;
    #[cfg(target_os = "windows")]
    let mut wasapi_handle: Option<wasapi_out::WasapiExclusiveHandle> = None;
    let mut requested_device: Option<String> = None;
    let mut requested_mode: OutputMode = OutputMode::Shared;
    let mut preferred_rate: Option<u32> = None;

    loop {
        // Drop previous sink before creating a new one so device handles release cleanly.
        active_stream.take();
        #[cfg(target_os = "windows")]
        wasapi_handle.take();

        let (producer, consumer) = rtrb::RingBuffer::<f32>::new(RING_CAPACITY);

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
                    warn!("WASAPI Exclusive failed ({e}); attempting Shared output");
                    let _ = evt_tx.send(AudioEvent::Error(format!("WASAPI Exclusive unavailable: {e}")));
                    Err(returned_consumer)
                }
            }
        } else {
            Err(consumer)
        };

        #[cfg(not(target_os = "windows"))]
        let exclusive_attempt: Result<(u32, usize, String, OutputMode), rtrb::Consumer<f32>> =
            Err(consumer);

        let opened = match exclusive_attempt {
            Ok(ok) => Some(ok),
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
                            Some((r, ch, label, OutputMode::Shared))
                        }
                        Err(e) => {
                            error!("Failed to start output stream ({e}); audio output disabled");
                            let _ = evt_tx.send(AudioEvent::Error(format!(
                                "Audio output stream failed ({e}); no audio device active"
                            )));
                            None
                        }
                    }
                }
                Err(e) => {
                    error!("Audio output unavailable ({e}); audio output disabled");
                    let _ = evt_tx.send(AudioEvent::Error(format!(
                        "Audio output unavailable ({e}); no audio device active"
                    )));
                    None
                }
            },
        };

        let active_rate = match opened {
            Some((rate, channels, dev_label, effective_mode)) => {
                metrics.output_sample_rate.store(rate, Ordering::Relaxed);
                metrics.output_channels.store(channels as u32, Ordering::Relaxed);
                metrics.set_effective_output_mode(effective_mode);

                if let Some(tx) = init_done_tx.take() {
                    if let Err(e) = tx.send(Some((producer, rate, channels))) {
                        debug!("Audio init_done receiver dropped: {e}");
                    }
                } else {
                    if let Err(e) = cmd_tx.send(AudioCommand::SwapOutput {
                        producer,
                        out_rate: rate,
                        out_channels: channels,
                        mode: effective_mode,
                    }) {
                        debug!("Decoder command channel closed during SwapOutput: {e}");
                    }
                    let _ = evt_tx.send(AudioEvent::OutputDeviceChanged(format!(
                        "{dev_label} ({rate} Hz)"
                    )));
                }
                rate
            }
            None => {
                metrics.output_sample_rate.store(0, Ordering::Relaxed);
                metrics.output_channels.store(0, Ordering::Relaxed);
                metrics.set_effective_output_mode(OutputMode::Shared);

                if let Some(tx) = init_done_tx.take() {
                    if let Err(e) = tx.send(None) {
                        debug!("Audio init_done receiver dropped: {e}");
                    }
                } else {
                    if let Err(e) = cmd_tx.send(AudioCommand::DisableOutput) {
                        debug!("Decoder command channel closed during DisableOutput: {e}");
                    }
                    let _ = evt_tx.send(AudioEvent::OutputDeviceChanged(
                        "No Output Device".into(),
                    ));
                }
                0
            }
        };

        loop {
            match out_rx.recv() {
                Ok(OutputRequest::UserConfig { device, mode }) => {
                    requested_device = device;
                    requested_mode = mode;
                    break;
                }
                Ok(OutputRequest::PreferredRate(new_pref)) => {
                    preferred_rate = Some(new_pref);
                    if requested_mode == OutputMode::WasapiExclusive
                        && active_rate > 0
                        && active_rate != new_pref
                    {
                        break;
                    }
                }
                Err(_) => return,
            }
        }
    }
}

fn open_cpal_device(
    target_name: Option<&str>,
) -> Result<(cpal::Device, StreamConfig, SampleFormat, String), AudioError> {
    let host = cpal::default_host();
    let device = if let Some(name) = target_name {
        host.output_devices()
            .map_err(|e| AudioError::Cpal(e.to_string()))?
            .find(|d| d.description().is_ok_and(|desc| desc.name() == name))
            .ok_or_else(|| {
                AudioError::Cpal(format!("Configured audio output device '{name}' not found"))
            })?
    } else {
        host.default_output_device()
            .ok_or(AudioError::NoOutputDevice)?
    };

    let label = match device.description() {
        Ok(d) => d.name().to_string(),
        Err(e) => {
            warn!("Failed to inspect selected audio output device name: {e}");
            "Default Output".into()
        }
    };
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
    consumer: rtrb::Consumer<f32>,
    metrics: Arc<SharedPlaybackMetrics>,
) -> Result<Stream, AudioError> {
    let err_fn = |err| error!("cpal stream error: {err}");
    let mut state = CpalRenderState::new(consumer, metrics, config.channels as usize);

    let stream = match sample_format {
        SampleFormat::F32 => device.build_output_stream(
            *config,
            move |data: &mut [f32], _| {
                state.render_slice(data);
            },
            err_fn,
            None,
        ),
        SampleFormat::I16 => device.build_output_stream(
            *config,
            move |data: &mut [i16], _| {
                let len = data.len();
                state.render_into(len);
                for (dst, &s) in data.iter_mut().zip(state.scratch[..len].iter()) {
                    *dst = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                }
            },
            err_fn,
            None,
        ),
        SampleFormat::I32 => device.build_output_stream(
            *config,
            move |data: &mut [i32], _| {
                let len = data.len();
                state.render_into(len);
                for (dst, &s) in data.iter_mut().zip(state.scratch[..len].iter()) {
                    *dst = (s.clamp(-1.0, 1.0) as f64 * i32::MAX as f64) as i32;
                }
            },
            err_fn,
            None,
        ),
        SampleFormat::U16 => device.build_output_stream(
            *config,
            move |data: &mut [u16], _| {
                let len = data.len();
                state.render_into(len);
                for (dst, &s) in data.iter_mut().zip(state.scratch[..len].iter()) {
                    let norm = (s.clamp(-1.0, 1.0) * 0.5 + 0.5) * u16::MAX as f32;
                    *dst = norm.round() as u16;
                }
            },
            err_fn,
            None,
        ),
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

struct CpalRenderState {
    consumer: rtrb::Consumer<f32>,
    metrics: Arc<SharedPlaybackMetrics>,
    smooth_gain: SmoothGain,
    local_gen: u64,
    out_ch: usize,
    scratch: Vec<f32>,
    last_frame: [f32; 8],
}

impl CpalRenderState {
    fn new(
        consumer: rtrb::Consumer<f32>,
        metrics: Arc<SharedPlaybackMetrics>,
        out_ch: usize,
    ) -> Self {
        let initial_vol = metrics.volume();
        let local_gen = metrics.flush_req.load(Ordering::Relaxed);
        Self {
            consumer,
            metrics,
            smooth_gain: SmoothGain::new(initial_vol),
            local_gen,
            out_ch: out_ch.max(1),
            scratch: Vec::with_capacity(32_768),
            last_frame: [0.0; 8],
        }
    }

    fn render_into(&mut self, len: usize) {
        if self.scratch.len() < len {
            self.scratch.resize(len, 0.0);
        }
        let mut scratch = std::mem::take(&mut self.scratch);
        self.render_slice(&mut scratch[..len]);
        self.scratch = scratch;
    }

    fn render_slice(&mut self, buf: &mut [f32]) {
        let len = buf.len();
        let ch = self.out_ch.max(1);
        let req = self.metrics.flush_req.load(Ordering::Acquire);
        if req != self.local_gen {
            let drop_n = self.consumer.slots();
            if drop_n > 0
                && let Ok(chunk) = self.consumer.read_chunk(drop_n)
            {
                chunk.commit_all();
            }
            self.local_gen = req;
            self.smooth_gain.current = 0.0;
            self.metrics.played_frames.store(0, Ordering::Release);
            self.metrics.flush_ack.store(req, Ordering::Release);
            buf.fill(0.0);
            ramp_tail_to_zero(buf, ch, &mut self.last_frame);
            self.metrics.clear_meters();
            return;
        }

        if self.metrics.paused_gate.load(Ordering::Acquire) {
            if self.smooth_gain.current > 1e-4 {
                let avail = (self.consumer.slots().min(len) / ch) * ch;
                if avail > 0
                    && let Ok(chunk) = self.consumer.read_chunk(avail)
                {
                    let (s1, s2) = chunk.as_slices();
                    let n1 = s1.len();
                    buf[..n1].copy_from_slice(s1);
                    buf[n1..avail].copy_from_slice(s2);
                    chunk.commit_all();
                    self.smooth_gain.apply_interleaved(&mut buf[..avail], ch, 0.0);
                    self.metrics
                        .played_frames
                        .fetch_add((avail / ch) as u64, Ordering::Relaxed);
                    self.metrics.publish_output_telemetry(&buf[..avail], ch);
                } else {
                    self.smooth_gain.current = 0.0;
                    self.metrics.clear_meters();
                }
                if avail < len {
                    buf[avail..].fill(0.0);
                }
            } else {
                self.smooth_gain.current = 0.0;
                buf.fill(0.0);
                self.metrics.clear_meters();
            }
            record_last_frame(buf, ch, &mut self.last_frame);
            return;
        }

        let avail = (self.consumer.slots().min(len) / ch) * ch;
        if avail > 0
            && let Ok(chunk) = self.consumer.read_chunk(avail)
        {
            let (s1, s2) = chunk.as_slices();
            let n1 = s1.len();
            buf[..n1].copy_from_slice(s1);
            buf[n1..avail].copy_from_slice(s2);
            chunk.commit_all();
            self.smooth_gain
                .apply_interleaved(&mut buf[..avail], ch, self.metrics.volume());
            self.metrics
                .played_frames
                .fetch_add((avail / ch) as u64, Ordering::Relaxed);
            self.metrics.publish_output_telemetry(&buf[..avail], ch);
        }
        if avail < len {
            self.metrics.underrun_count.fetch_add(1, Ordering::Relaxed);
            buf[avail..].fill(0.0);
            if avail == 0 {
                self.metrics.clear_meters();
            }
        }
        record_last_frame(buf, ch, &mut self.last_frame);
    }
}

pub(crate) fn record_last_frame(buf: &[f32], ch: usize, last_frame: &mut [f32; 8]) {
    let c = ch.clamp(1, 8);
    if buf.len() >= ch {
        let base = buf.len() - ch;
        last_frame[..c].copy_from_slice(&buf[base..base + c]);
    } else {
        last_frame[..c].fill(0.0);
    }
}

pub(crate) fn ramp_tail_to_zero(buf: &mut [f32], ch: usize, last_frame: &mut [f32; 8]) {
    let c = ch.clamp(1, 8);
    let has_tail = last_frame[..c].iter().any(|&v| v.abs() > 1e-4);
    if has_tail {
        let total_frames = buf.len() / ch.max(1);
        let ramp_frames = total_frames.min(64);
        if ramp_frames > 0 {
            for (f_idx, frame) in buf[..ramp_frames * ch.max(1)]
                .chunks_exact_mut(ch.max(1))
                .enumerate()
            {
                let g = 1.0 - (f_idx + 1) as f32 / ramp_frames as f32;
                for i in 0..c {
                    frame[i] = last_frame[i] * g;
                }
            }
        }
    }
    last_frame.fill(0.0);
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
        if SetThreadPriority(GetCurrentThread(), prio) == 0 {
            tracing::debug!("SetThreadPriority({prio}) failed");
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn boost_audio_thread_priority(_highest: bool) {}

/// Lowers background worker thread priority so waveform/analysis I/O never stalls audio decoding.
#[cfg(target_os = "windows")]
pub fn lower_background_thread_priority() {
    const THREAD_PRIORITY_BELOW_NORMAL: i32 = -1;
    unsafe extern "system" {
        fn GetCurrentThread() -> isize;
        fn SetThreadPriority(h_thread: isize, n_priority: i32) -> i32;
    }
    unsafe {
        if SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) == 0 {
            tracing::debug!("SetThreadPriority(BELOW_NORMAL) failed");
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn lower_background_thread_priority() {}

#[cfg(target_os = "windows")]
pub(crate) struct TimerPeriodGuard(u32);

#[cfg(target_os = "windows")]
impl TimerPeriodGuard {
    pub(crate) fn acquire(period_ms: u32) -> Self {
        #[link(name = "winmm")]
        unsafe extern "system" {
            fn timeBeginPeriod(u_period: u32) -> u32;
        }
        unsafe {
            let res = timeBeginPeriod(period_ms);
            if res != 0 {
                tracing::debug!("timeBeginPeriod({period_ms}) returned {res}");
            }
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
            let res = timeEndPeriod(self.0);
            if res != 0 {
                tracing::debug!("timeEndPeriod({}) returned {res}", self.0);
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub(crate) struct TimerPeriodGuard;

#[cfg(not(target_os = "windows"))]
impl TimerPeriodGuard {
    pub(crate) fn acquire(_period_ms: u32) -> Self {
        Self
    }
}

