use crate::output::{record_last_frame, ramp_tail_to_zero};
use crate::{AudioError, SharedPlaybackMetrics, SmoothGain};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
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
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

pub struct WasapiExclusiveOutput {
    pub handle: WasapiExclusiveHandle,
    pub rate: u32,
    pub channels: usize,
    pub label: String,
}

type WasapiInitResult = Result<(u32, usize, String), AudioError>;

/// Starts a Windows WASAPI Exclusive event-driven render stream on the default or named device.
/// All COM initialization and client objects remain strictly inside the spawned MTA thread.
pub fn start_wasapi_exclusive(
    device_name: Option<&str>,
    preferred_rate: Option<u32>,
    consumer: rtrb::Consumer<f32>,
    metrics: Arc<SharedPlaybackMetrics>,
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
        Ok(Ok((rate, channels, label))) => Ok(WasapiExclusiveOutput {
            handle: WasapiExclusiveHandle {
                stop,
                join: Some(join),
            },
            rate,
            channels,
            label,
        }),
        Ok(Err(err)) => {
            let _ = join.join();
            let returned = consumer_slot
                .lock()
                .ok()
                .and_then(|mut g| g.take())
                .expect("consumer remains in slot on WASAPI init error");
            Err(Box::new((err, returned)))
        }
        Err(_) => {
            error!("WASAPI Exclusive init thread aborted unexpectedly");
            let _ = join.join();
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
        if let Ok(supported) = audio_client.is_supported_exclusive_with_quirks(cand)
            && let Ok(st) = supported.get_subformat()
        {
            let bps = supported.get_bitspersample();
            if matches!(
                (st, bps),
                (SampleType::Float, 32) | (SampleType::Int, 32) | (SampleType::Int, 16)
            ) {
                chosen = Some((supported, st, bps));
                break;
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
    let out_channels = format.get_nchannels() as usize;
    let blockalign = format.get_blockalign() as usize;

    let (_, min_period) = audio_client.get_device_period().unwrap_or((100_000, 30_000));
    let mut period = audio_client
        .calculate_aligned_period_near((min_period * 2).max(100_000), Some(128), &format)
        .unwrap_or(100_000);

    let mut mode = StreamMode::EventsExclusive { period_hns: period };
    if let Err(e) = audio_client.initialize_client(&format, Direction::Render, mode, None) {
        if let Ok(buf_frames) = audio_client.get_buffer_size() {
            period = calculate_period_100ns(buf_frames as i64, out_rate as i64);
            mode = StreamMode::EventsExclusive { period_hns: period };
            if let Ok(new_client) = device.get_iaudioclient() {
                audio_client = new_client;
                if let Err(e2) =
                    audio_client.initialize_client(&format, Direction::Render, mode, None)
                {
                    let _ = init_tx.send(Err(AudioError::Cpal(format!(
                        "WASAPI exclusive init retry failed: {e2}"
                    ))));
                    return;
                }
            } else {
                let _ = init_tx.send(Err(AudioError::Cpal(format!("WASAPI init: {e}"))));
                return;
            }
        } else {
            let _ = init_tx.send(Err(AudioError::Cpal(format!("WASAPI init: {e}"))));
            return;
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
    let buffer_frames = audio_client.get_buffer_size().unwrap_or(480) as usize;

    let silence = vec![0u8; buffer_frames * blockalign];
    if let Err(e) = render_client.write_to_device(&silence, None) {
        warn!("WASAPI pre-roll silence write failed: {e}");
    }
    if let Err(e) = audio_client.start_stream() {
        let _ = init_tx.send(Err(AudioError::Cpal(format!("WASAPI start: {e}"))));
        return;
    }

    let Some(mut consumer) = consumer_slot.lock().ok().and_then(|mut g| g.take()) else {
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
        format!("{label} [Exclusive]"),
    )));

    crate::boost_audio_thread_priority(true);

    let mut local_gen = metrics.flush_req.load(Ordering::Relaxed);
    let mut smooth_gain = SmoothGain::new(metrics.volume());
    let mut float_buf = vec![0.0_f32; buffer_frames * out_channels];
    let mut byte_buf = vec![0_u8; buffer_frames * blockalign];
    let mut last_frame = [0.0_f32; 8];

    while !stop_flag.load(Ordering::Relaxed) {
        if h_event.wait_for_event(250).is_err() {
            continue;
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

        let req = metrics.flush_req.load(Ordering::Acquire);
        if req != local_gen {
            let drop_n = consumer.slots();
            if drop_n > 0
                && let Ok(chunk) = consumer.read_chunk(drop_n)
            {
                chunk.commit_all();
            }
            local_gen = req;
            smooth_gain.current = 0.0;
            metrics.played_frames.store(0, Ordering::Release);
            metrics.flush_ack.store(req, Ordering::Release);
            float_buf.fill(0.0);
            ramp_tail_to_zero(&mut float_buf, out_channels, &mut last_frame);
            metrics.clear_meters();
            encode_wasapi_samples(&float_buf, sample_type, bits_per_sample, &mut byte_buf);
            if let Err(e) = render_client.write_to_device(&byte_buf, None) {
                warn!("WASAPI exclusive flush write error: {e}");
                break;
            }
            continue;
        }

        let ch = out_channels.max(1);
        if metrics.paused_gate.load(Ordering::Acquire) {
            if smooth_gain.current > 1e-4 {
                let avail = (consumer.slots().min(samples_needed) / ch) * ch;
                if avail > 0
                    && let Ok(chunk) = consumer.read_chunk(avail)
                {
                    let (s1, s2) = chunk.as_slices();
                    let n1 = s1.len();
                    float_buf[..n1].copy_from_slice(s1);
                    float_buf[n1..avail].copy_from_slice(s2);
                    chunk.commit_all();
                    smooth_gain.apply_interleaved(&mut float_buf[..avail], ch, 0.0);
                    metrics
                        .played_frames
                        .fetch_add((avail / ch) as u64, Ordering::Relaxed);
                    metrics.publish_output_telemetry(&float_buf[..avail], ch);
                } else {
                    smooth_gain.current = 0.0;
                    metrics.clear_meters();
                }
                if avail < samples_needed {
                    float_buf[avail..].fill(0.0);
                }
                record_last_frame(&float_buf, ch, &mut last_frame);
                encode_wasapi_samples(&float_buf, sample_type, bits_per_sample, &mut byte_buf);
            } else {
                smooth_gain.current = 0.0;
                last_frame.fill(0.0);
                byte_buf.fill(0);
                metrics.clear_meters();
            }
        } else {
            let avail = (consumer.slots().min(samples_needed) / ch) * ch;
            if avail > 0
                && let Ok(chunk) = consumer.read_chunk(avail)
            {
                let (s1, s2) = chunk.as_slices();
                let n1 = s1.len();
                float_buf[..n1].copy_from_slice(s1);
                float_buf[n1..avail].copy_from_slice(s2);
                chunk.commit_all();
                metrics
                    .played_frames
                    .fetch_add((avail / ch) as u64, Ordering::Relaxed);
            }
            if avail < samples_needed {
                metrics.underrun_count.fetch_add(1, Ordering::Relaxed);
                float_buf[avail..].fill(0.0);
                if avail == 0 {
                    metrics.clear_meters();
                }
            }
            if avail > 0 {
                smooth_gain.apply_interleaved(&mut float_buf[..avail], ch, metrics.volume());
                metrics.publish_output_telemetry(&float_buf[..avail], ch);
            }
            record_last_frame(&float_buf, ch, &mut last_frame);
            encode_wasapi_samples(&float_buf, sample_type, bits_per_sample, &mut byte_buf);
        }

        if let Err(e) = render_client.write_to_device(&byte_buf, None) {
            warn!("WASAPI exclusive write error: {e}");
            break;
        }
    }
    let _ = audio_client.stop_stream();
}

fn encode_wasapi_samples(
    samples: &[f32],
    sample_type: SampleType,
    bits_per_sample: u16,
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
            for (chunk, &s) in dst.as_chunks_mut::<2>().0.iter_mut().zip(samples.iter()) {
                let v = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                *chunk = v.to_le_bytes();
            }
        }
        other => {
            unreachable!("unsupported WASAPI sample format negotiated: {other:?}");
        }
    }
}
