use crate::render::RingRenderSink;
use crate::{AudioError, SharedPlaybackMetrics};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Instant;
use tracing::{debug, error, info, warn};
use wasapi::{
    DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat, calculate_period_100ns,
    initialize_mta,
};

pub struct WasapiExclusiveHandle {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl Drop for WasapiExclusiveHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(j) = self.join.take()
            && let Err(e) = j.join()
        {
            error!("WASAPI Exclusive thread panicked during shutdown: {e:?}");
        }
    }
}

pub struct WasapiExclusiveOutput {
    pub handle: WasapiExclusiveHandle,
    pub rate: u32,
    pub channels: usize,
    pub bits_per_sample: u8,
    pub label: String,
}

type WasapiInitResult = Result<(u32, usize, u8, String), AudioError>;

/// Starts a Windows WASAPI Exclusive event-driven render stream on the default or named device.
/// All COM initialization and client objects remain strictly inside the spawned MTA thread.
pub fn start_wasapi_exclusive(
    device_name: Option<&str>,
    preferred_rate: Option<u32>,
    consumer: rtrb::Consumer<f32>,
    metrics: Arc<SharedPlaybackMetrics>,
) -> Result<WasapiExclusiveOutput, Box<(AudioError, rtrb::Consumer<f32>)>> {
    start_wasapi_exclusive_notified(device_name, preferred_rate, consumer, metrics, None)
}

pub(crate) fn start_wasapi_exclusive_notified(
    device_name: Option<&str>,
    preferred_rate: Option<u32>,
    consumer: rtrb::Consumer<f32>,
    metrics: Arc<SharedPlaybackMetrics>,
    err_notify: Option<(crossbeam_channel::Sender<(u64, String)>, u64)>,
) -> Result<WasapiExclusiveOutput, Box<(AudioError, rtrb::Consumer<f32>)>> {
    let target_name = device_name.map(str::to_string);
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = Arc::clone(&stop);
    let (init_tx, init_rx) = crossbeam_channel::bounded::<WasapiInitResult>(1);
    let consumer_slot = Arc::new(Mutex::new(Some(consumer)));
    let thread_consumer_slot = Arc::clone(&consumer_slot);

    let join = match thread::Builder::new()
        .name("rb-wasapi-excl".into())
        .spawn(move || {
            run_wasapi_thread(
                target_name,
                preferred_rate,
                thread_consumer_slot,
                metrics,
                stop_flag,
                init_tx,
                err_notify,
            );
        }) {
        Ok(j) => j,
        Err(e) => {
            error!("Failed to spawn WASAPI Exclusive thread: {e}");
            let returned = consumer_slot
                .lock()
                .ok()
                .and_then(|mut g| g.take())
                .expect("consumer untouched when spawn failed");
            return Err(Box::new((
                AudioError::Cpal(format!("failed to spawn WASAPI thread: {e}")),
                returned,
            )));
        }
    };

    match init_rx.recv() {
        Ok(Ok((rate, channels, bits_per_sample, label))) => Ok(WasapiExclusiveOutput {
            handle: WasapiExclusiveHandle {
                stop,
                join: Some(join),
            },
            rate,
            channels,
            bits_per_sample,
            label,
        }),
        Ok(Err(err)) => {
            if let Err(je) = join.join() {
                error!("WASAPI Exclusive thread panicked after init error: {je:?}");
            }
            let returned = consumer_slot
                .lock()
                .ok()
                .and_then(|mut g| g.take())
                .expect("consumer remains in slot on WASAPI init error");
            Err(Box::new((err, returned)))
        }
        Err(_) => {
            error!("WASAPI Exclusive init thread aborted unexpectedly");
            if let Err(je) = join.join() {
                error!("WASAPI Exclusive thread panicked during init: {je:?}");
            }
            let returned = consumer_slot
                .lock()
                .ok()
                .and_then(|mut g| g.take())
                .expect("consumer remains in slot on WASAPI init abort");
            Err(Box::new((
                AudioError::Cpal("WASAPI exclusive init thread aborted".into()),
                returned,
            )))
        }
    }
}

fn find_wasapi_device(
    enumerator: &DeviceEnumerator,
    target_name: Option<&str>,
) -> Result<wasapi::Device, AudioError> {
    if let Some(target) = target_name {
        let col = enumerator
            .get_device_collection(Direction::Render)
            .map_err(|e| {
                warn!("WASAPI failed to enumerate render devices: {e}");
                AudioError::Cpal(format!("WASAPI enumerate devices: {e}"))
            })?;
        let count = match col.get_nbr_devices() {
            Ok(n) => n,
            Err(e) => {
                warn!("WASAPI get_nbr_devices failed: {e}");
                return Err(AudioError::Cpal(format!("WASAPI device count: {e}")));
            }
        };
        for i in 0..count {
            match col.get_device_at_index(i) {
                Ok(dev) => match dev.get_friendlyname() {
                    Ok(name) if name == target => return Ok(dev),
                    Ok(_) => {}
                    Err(e) => debug!("WASAPI device[{i}] get_friendlyname failed: {e}"),
                },
                Err(e) => debug!("WASAPI get_device_at_index({i}) failed: {e}"),
            }
        }
        return Err(AudioError::Cpal(format!(
            "Configured audio output device '{target}' not found"
        )));
    }

    enumerator
        .get_default_device(Direction::Render)
        .map_err(|e| {
            warn!("WASAPI get_default_device failed: {e}");
            AudioError::NoOutputDevice
        })
}

fn run_wasapi_thread(
    target_name: Option<String>,
    preferred_rate: Option<u32>,
    consumer_slot: Arc<Mutex<Option<rtrb::Consumer<f32>>>>,
    metrics: Arc<SharedPlaybackMetrics>,
    stop_flag: Arc<AtomicBool>,
    init_tx: crossbeam_channel::Sender<WasapiInitResult>,
    err_notify: Option<(crossbeam_channel::Sender<(u64, String)>, u64)>,
) {
    let hr = initialize_mta();
    if hr.is_err() {
        debug!("WASAPI initialize_mta returned HRESULT: {hr:?}");
    }

    let enumerator = match DeviceEnumerator::new() {
        Ok(e) => e,
        Err(e) => {
            let _ = init_tx.send(Err(AudioError::Cpal(format!("WASAPI enum: {e}"))));
            return;
        }
    };

    let device = match find_wasapi_device(&enumerator, target_name.as_deref()) {
        Ok(d) => d,
        Err(e) => {
            let _ = init_tx.send(Err(e));
            return;
        }
    };

    let label = match device.get_friendlyname() {
        Ok(name) => name,
        Err(e) => {
            warn!("Failed to read WASAPI device friendly name: {e}");
            "WASAPI Exclusive".into()
        }
    };

    let mut audio_client = match device.get_iaudioclient() {
        Ok(c) => c,
        Err(e) => {
            let _ = init_tx.send(Err(AudioError::Cpal(format!("WASAPI client: {e}"))));
            return;
        }
    };

    let mut candidate_rates = Vec::with_capacity(8);
    if let Some(pref) = preferred_rate
        && pref >= 8_000
    {
        candidate_rates.push(pref);
    }
    for &fallback in &[48_000_u32, 44_100, 96_000, 88_200, 192_000, 176_400] {
        if !candidate_rates.contains(&fallback) {
            candidate_rates.push(fallback);
        }
    }

    let mut candidates = Vec::with_capacity(candidate_rates.len() * 3);
    for rate in candidate_rates {
        let r = rate as usize;
        candidates.push(WaveFormat::new(32, 32, SampleType::Float, r, 2, None));
        candidates.push(WaveFormat::new(32, 24, SampleType::Int, r, 2, None));
        candidates.push(WaveFormat::new(16, 16, SampleType::Int, r, 2, None));
    }

    let mut chosen: Option<(WaveFormat, SampleType, u16)> = None;
    for cand in &candidates {
        match audio_client.is_supported_exclusive_with_quirks(cand) {
            Ok(supported) => match supported.get_subformat() {
                Ok(st) => {
                    let bps = supported.get_bitspersample();
                    if matches!(
                        (st, bps),
                        (SampleType::Float, 32) | (SampleType::Int, 32) | (SampleType::Int, 16)
                    ) {
                        chosen = Some((supported, st, bps));
                        break;
                    }
                    debug!(
                        "WASAPI Exclusive rejected unsupported subformat {} Hz {bps}-bit {st:?}",
                        supported.get_samplespersec()
                    );
                }
                Err(e) => {
                    debug!(
                        "WASAPI Exclusive get_subformat failed for {} Hz {}-bit: {e}",
                        supported.get_samplespersec(),
                        supported.get_bitspersample()
                    );
                }
            },
            Err(e) => {
                debug!(
                    "WASAPI Exclusive candidate rejected ({} Hz {}-bit): {e}",
                    cand.get_samplespersec(),
                    cand.get_bitspersample()
                );
            }
        }
    }
    let Some((format, sample_type, bits_per_sample)) = chosen else {
        let _ = init_tx.send(Err(AudioError::Cpal(
            "No supported WASAPI Exclusive stereo format found".into(),
        )));
        return;
    };

    let out_rate = format.get_samplespersec();
    if let Some(pref) = preferred_rate
        && pref >= 8_000
        && out_rate != pref
    {
        warn!(
            "WASAPI Exclusive falling back from preferred {pref} Hz to {out_rate} Hz ({bits_per_sample}-bit {sample_type:?})"
        );
    }
    let out_channels = format.get_nchannels() as usize;
    let blockalign = format.get_blockalign() as usize;

    let (_, min_period) = match audio_client.get_device_period() {
        Ok(p) => p,
        Err(e) => {
            let _ = init_tx.send(Err(AudioError::Cpal(format!(
                "WASAPI get_device_period failed: {e}"
            ))));
            return;
        }
    };
    let mut period = match audio_client.calculate_aligned_period_near(
        (min_period * 2).max(100_000),
        Some(128),
        &format,
    ) {
        Ok(p) => p,
        Err(e) => {
            let _ = init_tx.send(Err(AudioError::Cpal(format!(
                "WASAPI aligned period calculation failed: {e}"
            ))));
            return;
        }
    };

    let mut mode = StreamMode::EventsExclusive { period_hns: period };
    if let Err(e) = audio_client.initialize_client(&format, Direction::Render, mode, None) {
        warn!("WASAPI exclusive initial client setup failed (retrying with device buffer): {e}");
        match audio_client.get_buffer_size() {
            Ok(buf_frames) => {
                period = calculate_period_100ns(buf_frames as i64, out_rate as i64);
                mode = StreamMode::EventsExclusive { period_hns: period };
                match device.get_iaudioclient() {
                    Ok(new_client) => {
                        audio_client = new_client;
                        if let Err(e2) =
                            audio_client.initialize_client(&format, Direction::Render, mode, None)
                        {
                            let _ = init_tx.send(Err(AudioError::Cpal(format!(
                                "WASAPI exclusive init retry failed: {e2}"
                            ))));
                            return;
                        }
                    }
                    Err(e2) => {
                        warn!("WASAPI retry get_iaudioclient failed: {e2}");
                        let _ = init_tx.send(Err(AudioError::Cpal(format!(
                            "WASAPI init: {e}; retry client: {e2}"
                        ))));
                        return;
                    }
                }
            }
            Err(e2) => {
                warn!("WASAPI retry get_buffer_size failed: {e2}");
                let _ = init_tx.send(Err(AudioError::Cpal(format!(
                    "WASAPI init: {e}; buffer size: {e2}"
                ))));
                return;
            }
        }
    }

    let h_event = match audio_client.set_get_eventhandle() {
        Ok(h) => h,
        Err(e) => {
            let _ = init_tx.send(Err(AudioError::Cpal(format!("WASAPI event: {e}"))));
            return;
        }
    };
    let render_client = match audio_client.get_audiorenderclient() {
        Ok(r) => r,
        Err(e) => {
            let _ = init_tx.send(Err(AudioError::Cpal(format!("WASAPI render client: {e}"))));
            return;
        }
    };
    let buffer_frames = match audio_client.get_buffer_size() {
        Ok(n) => n as usize,
        Err(e) => {
            let _ = init_tx.send(Err(AudioError::Cpal(format!(
                "WASAPI get_buffer_size failed: {e}"
            ))));
            return;
        }
    };

    let silence = vec![0u8; buffer_frames * blockalign];
    if let Err(e) = render_client.write_to_device(&silence, None) {
        warn!("WASAPI pre-roll silence write failed: {e}");
    }
    if let Err(e) = audio_client.start_stream() {
        let _ = init_tx.send(Err(AudioError::Cpal(format!("WASAPI start: {e}"))));
        return;
    }

    let Some(consumer) = consumer_slot.lock().ok().and_then(|mut g| g.take()) else {
        let _ = init_tx.send(Err(AudioError::Cpal(
            "WASAPI audio consumer slot unexpectedly empty".into(),
        )));
        return;
    };

    info!(
        "WASAPI Exclusive started: {label} ({out_rate} Hz, {bits_per_sample}-bit {sample_type:?})"
    );
    let _ = init_tx.send(Ok((
        out_rate,
        out_channels,
        bits_per_sample as u8,
        format!("{label} [Exclusive]"),
    )));

    let _mmcss_guard = crate::platform::promote_realtime_audio_thread();

    let mut sink = RingRenderSink::new(consumer, Arc::clone(&metrics), out_channels);
    let mut ditherer = crate::dither::Pcm16Ditherer::new();
    let mut float_buf = vec![0.0_f32; buffer_frames * out_channels];
    let mut byte_buf = vec![0_u8; buffer_frames * blockalign];

    while !stop_flag.load(Ordering::Relaxed) {
        if let Err(e) = h_event.wait_for_event(250) {
            let msg = e.to_string();
            if msg.to_ascii_lowercase().contains("timeout") {
                if !metrics.paused_gate.load(Ordering::Relaxed) {
                    metrics.record_wasapi_timeout();
                }
                continue;
            }
            error!("WASAPI Exclusive event wait failed: {msg}");
            if !stop_flag.load(Ordering::Relaxed)
                && let Some((ref tx, gen_id)) = err_notify
                && let Err(send_err) = tx.send((gen_id, format!("WASAPI Exclusive event wait failed: {msg}")))
            {
                debug!("Failed to notify output manager of WASAPI wait failure: {send_err}");
            }
            break;
        }
        if stop_flag.load(Ordering::Relaxed) {
            break;
        }

        let samples_needed = buffer_frames * out_channels;
        if float_buf.len() != samples_needed {
            float_buf.resize(samples_needed, 0.0);
        }
        if byte_buf.len() != buffer_frames * blockalign {
            byte_buf.resize(buffer_frames * blockalign, 0);
        }

        if sink.render_block(&mut float_buf) {
            let dither_mode = metrics.active_16bit_dither_mode();
            encode_wasapi_samples(
                &float_buf,
                sample_type,
                bits_per_sample,
                out_channels,
                dither_mode,
                &mut ditherer,
                &mut byte_buf,
            );
        } else {
            byte_buf.fill(0);
        }

        let write_t0 = Instant::now();
        if let Err(e) = render_client.write_to_device(&byte_buf, None) {
            warn!("WASAPI exclusive write error: {e}");
            if !stop_flag.load(Ordering::Relaxed)
                && let Some((ref tx, gen_id)) = err_notify
                && let Err(send_err) = tx.send((gen_id, format!("WASAPI exclusive write failed: {e}")))
            {
                debug!("Failed to notify output manager of WASAPI failure: {send_err}");
            }
            break;
        }
        metrics.record_wasapi_write(write_t0.elapsed().as_micros() as u64);
    }
    if let Err(e) = audio_client.stop_stream() {
        warn!("WASAPI stop_stream failed: {e}");
    }
}

fn encode_wasapi_samples(
    samples: &[f32],
    sample_type: SampleType,
    bits_per_sample: u16,
    channels: usize,
    dither_mode: crate::dither::DitherMode,
    ditherer: &mut crate::dither::Pcm16Ditherer,
    dst: &mut [u8],
) {
    match (sample_type, bits_per_sample) {
        (SampleType::Float, 32) => {
            for (chunk, &s) in dst.as_chunks_mut::<4>().0.iter_mut().zip(samples.iter()) {
                *chunk = s.clamp(-1.0, 1.0).to_le_bytes();
            }
        }
        (SampleType::Int, 32) => {
            for (chunk, &s) in dst.as_chunks_mut::<4>().0.iter_mut().zip(samples.iter()) {
                let v = (s.clamp(-1.0, 1.0) * i32::MAX as f32) as i32;
                *chunk = v.to_le_bytes();
            }
        }
        (SampleType::Int, 16) => {
            ditherer.encode_le_bytes(samples, channels, dither_mode, dst);
        }
        other => {
            unreachable!("unsupported WASAPI sample format negotiated: {other:?}");
        }
    }
}
