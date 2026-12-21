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
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;
use tracing::{error, info, warn};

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

pub(crate) fn output_manager_loop(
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
                            error!("Failed to start output stream ({e}); falling back to silent sink");
                            let _ = evt_tx.send(AudioEvent::Error(format!(
                                "Audio output stream failed ({e}); no audio device active"
                            )));
                            let (fb_prod, fb_cons) = rtrb::RingBuffer::<f32>::new(RING_CAPACITY);
                            producer = fb_prod;
                            null_stop = Some(spawn_null_sink(fb_cons, Arc::clone(&metrics)));
                            (44100, 2, "Silent Fallback".into(), OutputMode::Shared)
                        }
                    }
                }
                Err(e) => {
                    error!("Audio output unavailable ({e}); falling back to silent sink");
                    let _ = evt_tx.send(AudioEvent::Error(format!(
                        "Audio output unavailable ({e}); no audio device active"
                    )));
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
    if let Err(e) = thread::Builder::new().name("rb-null-sink".into()).spawn(move || {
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
    }) {
        error!("Failed to spawn rb-null-sink thread: {e}");
    }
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

