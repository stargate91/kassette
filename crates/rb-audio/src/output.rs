#[cfg(target_os = "windows")]
use crate::wasapi_out;
use crate::render::RingRenderSink;
use crate::{
    AudioCommand, AudioError, AudioEvent, OutputMode, OutputRequest, RING_CAPACITY,
    SharedPlaybackMetrics,
};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, SampleFormat, Stream, StreamConfig};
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
    #[cfg(target_os = "windows")]
    let mut preferred_rate: Option<u32> = None;

    loop {
        // Drop previous sink before creating a new one so device handles release cleanly.
        active_stream.take();
        #[cfg(target_os = "windows")]
        wasapi_handle.take();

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
                    Ok((
                        out.rate,
                        out.channels,
                        out.bits_per_sample,
                        out.label,
                        OutputMode::WasapiExclusive,
                    ))
                }
                Err(boxed) => {
                    let (e, returned_consumer) = *boxed;
                    warn!("WASAPI Exclusive failed ({e}); attempting Shared output");
                    crate::emit_audio_event(
                        &evt_tx,
                        AudioEvent::Error(format!("WASAPI Exclusive unavailable: {e}")),
                    );
                    Err(returned_consumer)
                }
            }
        } else {
            Err(consumer)
        };

        #[cfg(not(target_os = "windows"))]
        let exclusive_attempt: Result<(u32, usize, u8, String, OutputMode), rtrb::Consumer<f32>> =
            Err(consumer);

        let opened = match exclusive_attempt {
            Ok(ok) => Some(ok),
            Err(consumer) => match open_cpal_device(requested_device.as_deref()) {
                Ok((device, config, sample_format, label)) => {
                    let r = config.sample_rate;
                    let ch = config.channels as usize;
                    let bps = match sample_format {
                        SampleFormat::I16 | SampleFormat::U16 => 16,
                        SampleFormat::I32 | SampleFormat::F32 => 32,
                        _ => 0,
                    };
                    let mut stream_res = build_cpal_stream(
                        &device,
                        &with_shared_buffer(&config),
                        sample_format,
                        consumer,
                        Arc::clone(&metrics),
                    );
                    if let Err(e) = stream_res {
                        debug!("Fixed 80 ms CPAL buffer rejected ({e}); retrying with default buffer");
                        let (fallback_prod, fallback_cons) =
                            rtrb::RingBuffer::<f32>::new(RING_CAPACITY);
                        producer = fallback_prod;
                        stream_res = build_cpal_stream(
                            &device,
                            &config,
                            sample_format,
                            fallback_cons,
                            Arc::clone(&metrics),
                        );
                    }
                    match stream_res {
                        Ok(stream) => {
                            active_stream = Some(stream);
                            info!(
                                "CPAL output started: {label} ({r} Hz, {ch} ch, {sample_format:?})"
                            );
                            Some((r, ch, bps, label, OutputMode::Shared))
                        }
                        Err(e) => {
                            error!("Failed to start output stream ({e}); audio output disabled");
                            crate::emit_audio_event(
                                &evt_tx,
                                AudioEvent::Error(format!(
                                    "Audio output stream failed ({e}); no audio device active"
                                )),
                            );
                            None
                        }
                    }
                }
                Err(e) => {
                    error!("Audio output unavailable ({e}); audio output disabled");
                    crate::emit_audio_event(
                        &evt_tx,
                        AudioEvent::Error(format!(
                            "Audio output unavailable ({e}); no audio device active"
                        )),
                    );
                    None
                }
            },
        };

        let active_rate = match opened {
            Some((rate, channels, bits_per_sample, dev_label, effective_mode)) => {
                metrics.output_sample_rate.store(rate, Ordering::Relaxed);
                metrics.output_channels.store(channels as u32, Ordering::Relaxed);
                metrics
                    .output_bits_per_sample
                    .store(bits_per_sample, Ordering::Relaxed);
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
                    crate::emit_audio_event(
                        &evt_tx,
                        AudioEvent::OutputDeviceChanged(format!("{dev_label} ({rate} Hz)")),
                    );
                }
                rate
            }
            None => {
                metrics.output_sample_rate.store(0, Ordering::Relaxed);
                metrics.output_channels.store(0, Ordering::Relaxed);
                metrics.output_bits_per_sample.store(0, Ordering::Relaxed);
                metrics.set_effective_output_mode(OutputMode::Shared);

                if let Some(tx) = init_done_tx.take() {
                    if let Err(e) = tx.send(None) {
                        debug!("Audio init_done receiver dropped: {e}");
                    }
                } else {
                    if let Err(e) = cmd_tx.send(AudioCommand::DisableOutput) {
                        debug!("Decoder command channel closed during DisableOutput: {e}");
                    }
                    crate::emit_audio_event(
                        &evt_tx,
                        AudioEvent::OutputDeviceChanged("No Output Device".into()),
                    );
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
                    #[cfg(target_os = "windows")]
                    {
                        preferred_rate = Some(new_pref);
                    }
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

fn with_shared_buffer(base: &StreamConfig) -> StreamConfig {
    let target_frames = ((base.sample_rate as u64 * 80) / 1000).clamp(1024, 16_384) as u32;
    let mut cfg = *base;
    cfg.buffer_size = BufferSize::Fixed(target_frames);
    cfg
}

fn build_cpal_stream(
    device: &cpal::Device,
    config: &StreamConfig,
    sample_format: SampleFormat,
    consumer: rtrb::Consumer<f32>,
    metrics: Arc<SharedPlaybackMetrics>,
) -> Result<Stream, AudioError> {
    let err_fn = |err| error!("cpal stream error: {err}");
    let out_channels = config.channels as usize;
    let dither_metrics = Arc::clone(&metrics);
    let mut state = CpalRenderState::new(consumer, metrics, out_channels);

    let stream = match sample_format {
        SampleFormat::F32 => device.build_output_stream(
            *config,
            move |data: &mut [f32], _| {
                state.render_slice(data);
            },
            err_fn,
            None,
        ),
        SampleFormat::I16 => {
            let mut ditherer = crate::dither::Pcm16Ditherer::new();
            device.build_output_stream(
                *config,
                move |data: &mut [i16], _| {
                    let len = data.len();
                    state.render_into(len);
                    let mode = dither_metrics.active_16bit_dither_mode();
                    ditherer.encode_i16_slice(&state.scratch[..len], out_channels, mode, data);
                },
                err_fn,
                None,
            )
        }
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
    sink: RingRenderSink,
    scratch: Vec<f32>,
    thread_boosted: bool,
}

impl CpalRenderState {
    fn new(
        consumer: rtrb::Consumer<f32>,
        metrics: Arc<SharedPlaybackMetrics>,
        out_ch: usize,
    ) -> Self {
        Self {
            sink: RingRenderSink::new(consumer, metrics, out_ch),
            scratch: Vec::with_capacity(32_768),
            thread_boosted: false,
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
        if !self.thread_boosted {
            self.thread_boosted = true;
            crate::platform::boost_cpal_callback_thread();
        }
        self.sink.render_block(buf);
    }
}

