use crate::decoder::OpenedDecoder;
use crate::dsp::{DspRack, equal_power_gains};
use crate::platform::{TimerPeriodGuard, boost_audio_thread_priority};
use crate::{
    AudioCommand, AudioError, AudioEvent, OutputMode, OutputRequest, RING_CAPACITY,
    SharedPlaybackMetrics, TrackCrossfadeConfig,
};
use crossbeam_channel::{Receiver, Sender, TryRecvError, select, unbounded};
use rb_core::{PlaybackState, Track};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use tracing::{debug, error, warn};

fn emit_event(evt_tx: &Sender<AudioEvent>, evt: AudioEvent) {
    if let Err(e) = evt_tx.send(evt) {
        debug!("AudioEvent dropped (receiver closed): {e}");
    }
}

fn trigger_flush(metrics: &SharedPlaybackMetrics) {
    let next = metrics.flush_req.fetch_add(1, Ordering::AcqRel) + 1;
    let deadline = Instant::now() + Duration::from_millis(45);
    while metrics.flush_ack.load(Ordering::Acquire) < next {
        if Instant::now() >= deadline {
            debug!("Audio ringbuffer flush timed out after 45 ms");
            break;
        }
        thread::sleep(Duration::from_millis(1));
    }
}

pub(crate) fn coalesce_commands(
    first: AudioCommand,
    rx: &Receiver<AudioCommand>,
) -> Vec<AudioCommand> {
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

type PreloadMsg = (u64, u32, Result<OpenedDecoder, AudioError>);
type PreloadReq = (u64, Track, f32, u32);

struct DecoderLoopState {
    cmd_rx: Receiver<AudioCommand>,
    out_tx: Sender<OutputRequest>,
    evt_tx: Sender<AudioEvent>,
    metrics: Arc<SharedPlaybackMetrics>,
    producer: Option<rtrb::Producer<f32>>,
    out_rate: u32,
    out_channels: usize,

    current: Option<OpenedDecoder>,
    next_queued: Option<(Track, f32)>,
    preloaded_next: Option<OpenedDecoder>,
    active_xfade: Option<ActiveCrossfade>,
    crossfade_cfg: TrackCrossfadeConfig,
    xfade_mix_buf: Vec<f32>,
    open_gen: u64,
    open_latest_gen: Arc<AtomicU64>,
    open_in_flight: bool,
    pending_open_seek_ms: Option<u64>,
    pending_open_paused: bool,
    open_req_tx: Sender<PreloadReq>,
    open_rx: Receiver<PreloadMsg>,
    preload_gen: u64,
    preload_latest_gen: Arc<AtomicU64>,
    preload_in_flight: bool,
    preload_req_tx: Sender<PreloadReq>,
    preload_rx: Receiver<PreloadMsg>,
    dsp: DspRack,
    output_mode: OutputMode,
    last_negotiated_rate: Option<u32>,
    scrub_active_until: Option<Instant>,
    last_seek_at: Option<Instant>,
    pending_cmd: Option<AudioCommand>,
}

fn spawn_open_worker(
    name: &str,
    latest_gen: Arc<AtomicU64>,
) -> (Sender<PreloadReq>, Receiver<PreloadMsg>) {
    let (res_tx, res_rx) = unbounded::<PreloadMsg>();
    let (req_tx, req_rx) = unbounded::<PreloadReq>();
    if let Err(e) = thread::Builder::new().name(name.into()).spawn(move || {
        while let Ok((gen_id, track, rg, target_rate)) = req_rx.recv() {
            if latest_gen.load(Ordering::Acquire) != gen_id {
                continue;
            }
            let res = OpenedDecoder::open(track, rg, target_rate);
            if res_tx.send((gen_id, target_rate, res)).is_err() {
                break;
            }
        }
    }) {
        error!("Failed to spawn audio worker thread {name}: {e}");
    }
    (req_tx, res_rx)
}

impl DecoderLoopState {
    fn new(
        cmd_rx: Receiver<AudioCommand>,
        out_tx: Sender<OutputRequest>,
        evt_tx: Sender<AudioEvent>,
        metrics: Arc<SharedPlaybackMetrics>,
        producer: Option<rtrb::Producer<f32>>,
        out_rate: u32,
        out_channels: usize,
    ) -> Self {
        let dsp_rate = if out_rate >= 8000 { out_rate } else { 44100 };
        let open_latest_gen = Arc::new(AtomicU64::new(0));
        let (open_req_tx, open_rx) =
            spawn_open_worker("rb-audio-opener", Arc::clone(&open_latest_gen));
        let preload_latest_gen = Arc::new(AtomicU64::new(0));
        let (preload_req_tx, preload_rx) =
            spawn_open_worker("rb-audio-preload", Arc::clone(&preload_latest_gen));
        Self {
            cmd_rx,
            out_tx,
            evt_tx,
            metrics,
            producer,
            out_rate,
            out_channels,
            current: None,
            next_queued: None,
            preloaded_next: None,
            active_xfade: None,
            crossfade_cfg: TrackCrossfadeConfig::default(),
            xfade_mix_buf: Vec::new(),
            open_gen: 0,
            open_latest_gen,
            open_in_flight: false,
            pending_open_seek_ms: None,
            pending_open_paused: false,
            open_req_tx,
            open_rx,
            preload_gen: 0,
            preload_latest_gen,
            preload_in_flight: false,
            preload_req_tx,
            preload_rx,
            dsp: DspRack::new(dsp_rate),
            output_mode: OutputMode::Shared,
            last_negotiated_rate: None,
            scrub_active_until: None,
            last_seek_at: None,
            pending_cmd: None,
        }
    }

    fn bump_open_gen(&mut self) {
        self.open_gen = self.open_gen.wrapping_add(1);
        self.open_latest_gen.store(self.open_gen, Ordering::Release);
        self.open_in_flight = false;
        self.pending_open_seek_ms = None;
        self.pending_open_paused = false;
    }

    fn bump_preload_gen(&mut self) {
        self.preload_gen = self.preload_gen.wrapping_add(1);
        self.preload_latest_gen
            .store(self.preload_gen, Ordering::Release);
        self.preload_in_flight = false;
    }

    fn maybe_request_native_rate(&mut self, src_rate: u32) -> bool {
        if self.output_mode == OutputMode::WasapiExclusive
            && src_rate >= 8_000
            && src_rate != self.out_rate
            && self.last_negotiated_rate != Some(src_rate)
        {
            self.last_negotiated_rate = Some(src_rate);
            debug!(
                "Requesting WASAPI Exclusive native sample rate {src_rate} Hz (current {} Hz)",
                self.out_rate
            );
            if let Err(e) = self.out_tx.send(OutputRequest::PreferredRate(src_rate)) {
                warn!("Failed to send PreferredRate({src_rate}): {e}");
                return false;
            }
            return true;
        }
        false
    }

    fn prefill_current(&mut self, target_ms: usize) {
        let (Some(mut cur), Some(ref mut producer)) = (self.current.take(), self.producer.as_mut()) else {
            return;
        };
        let ch = self.out_channels.max(1);
        let target_frames = (self.out_rate as usize * target_ms) / 1000;
        let avail_frames = producer.slots() / ch;
        let cap = target_frames.min(avail_frames) * ch;
        let mut prefilled = 0_usize;
        while prefilled < cap {
            if cur.out_pending_pos >= cur.out_pending.len() {
                match cur.decode_more(ch, &mut self.dsp) {
                    Ok(true) => {}
                    _ => break,
                }
            }
            let rem = &cur.out_pending[cur.out_pending_pos..];
            let slots_aligned = (producer.slots() / ch) * ch;
            let n = ((rem.len().min(cap - prefilled).min(slots_aligned)) / ch) * ch;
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
        self.current = Some(cur);
    }

    fn apply_swap_output(
        &mut self,
        new_prod: rtrb::Producer<f32>,
        new_rate: u32,
        new_ch: usize,
        mode: OutputMode,
    ) {
        let cur_pos = self.metrics.position_ms();
        self.output_mode = mode;
        self.producer = Some(new_prod);
        self.out_rate = new_rate;
        self.out_channels = new_ch;
        self.dsp.set_sample_rate(self.out_rate);
        if self.current.is_some() {
            self.metrics.reset_clock(cur_pos);
        }
        if let Some(ref mut cur) = self.current
            && let Err(e) = cur.reconfigure_output_rate(self.out_rate)
        {
            warn!("Failed to reconfigure current resampler to {new_rate} Hz: {e}");
        }
        if let Some(ref cur) = self.current {
            self.metrics
                .resampler_active
                .store(cur.src_rate != self.out_rate, Ordering::Relaxed);
        }
        if let Some(ref mut nxt) = self.preloaded_next
            && let Err(e) = nxt.reconfigure_output_rate(self.out_rate)
        {
            warn!("Failed to reconfigure preloaded resampler to {new_rate} Hz: {e}");
        }
        if let Some(ref mut xf) = self.active_xfade {
            xf.next_dsp.set_sample_rate(self.out_rate);
            if let Err(e) = xf.next.reconfigure_output_rate(self.out_rate) {
                warn!("Failed to reconfigure crossfade resampler to {new_rate} Hz: {e}");
            }
        }
    }

    fn disable_output(&mut self) {
        self.producer = None;
        self.out_rate = 0;
        self.stop_playback();
    }

    /// Briefly waits for `SwapOutput` after requesting a WASAPI Exclusive rate switch so the
    /// initial 60 ms prefill writes directly to the new sample-rate stream without dropping samples.
    fn wait_for_swap_output(&mut self) -> bool {
        let deadline = Instant::now() + Duration::from_millis(250);
        loop {
            let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                return true;
            };
            match self.cmd_rx.recv_timeout(rem) {
                Ok(AudioCommand::SwapOutput {
                    producer,
                    out_rate,
                    out_channels,
                    mode,
                }) => {
                    self.apply_swap_output(producer, out_rate, out_channels, mode);
                    return true;
                }
                Ok(AudioCommand::DisableOutput) => {
                    self.disable_output();
                    return false;
                }
                Ok(cmd @ (AudioCommand::PlayTrack { .. }
                | AudioCommand::Stop
                | AudioCommand::Shutdown)) => {
                    self.pending_cmd = Some(cmd);
                    return false;
                }
                Ok(AudioCommand::Pause) => {
                    self.pending_open_paused = true;
                }
                Ok(AudioCommand::Resume) => {
                    self.pending_open_paused = false;
                }
                Ok(AudioCommand::SeekMs(ms)) => {
                    self.pending_open_seek_ms = Some(ms);
                }
                Ok(other) => {
                    if self.handle_commands(other) {
                        return false;
                    }
                }
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => return true,
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                    warn!("Audio command channel closed while waiting for SwapOutput");
                    return false;
                }
            }
        }
    }

    fn finish_pending_open(&mut self, opened_rate: u32, res: Result<OpenedDecoder, AudioError>) -> bool {
        match res {
            Ok(mut opened) => {
                if self.maybe_request_native_rate(opened.src_rate) && !self.wait_for_swap_output() {
                    return false;
                }
                if let Some(ms) = self.pending_open_seek_ms.take()
                    && ms > 0
                {
                    opened.seek_relative_ms(ms);
                }
                if opened_rate != self.out_rate
                    && let Err(e) = opened.reconfigure_output_rate(self.out_rate)
                {
                    warn!(
                        "Failed to reconfigure newly opened resampler to {} Hz: {e}",
                        self.out_rate
                    );
                }

                let dur = opened.track.effective_duration_ms();
                let tid = opened.track.id;
                let start_ms = opened.current_relative_ms();
                self.metrics
                    .source_sample_rate
                    .store(opened.reported_src_rate, Ordering::Relaxed);
                self.metrics.source_bit_depth.store(
                    opened.track.audio.bit_depth.unwrap_or(0),
                    Ordering::Relaxed,
                );
                self.metrics
                    .resampler_active
                    .store(opened.src_rate != self.out_rate, Ordering::Relaxed);
                self.metrics
                    .active_rg_linear_bits
                    .store(opened.rg_linear().to_bits(), Ordering::Relaxed);
                self.metrics
                    .playing_uses_ffmpeg
                    .store(opened.is_ffmpeg(), Ordering::Relaxed);
                self.metrics.duration_ms.store(dur, Ordering::Relaxed);
                self.metrics.reset_clock(start_ms);
                self.current = Some(opened);
                self.prefill_current(60);
                let paused = self.pending_open_paused;
                self.pending_open_paused = false;
                self.metrics.set_state(if paused {
                    PlaybackState::Paused
                } else {
                    PlaybackState::Playing
                });
                emit_event(&self.evt_tx, AudioEvent::TrackStarted(tid));
                true
            }
            Err(e) => {
                error!("Failed to open track: {e}");
                emit_event(&self.evt_tx, AudioEvent::Error(e.to_string()));
                self.current = None;
                self.pending_open_seek_ms = None;
                self.pending_open_paused = false;
                self.metrics.playing_uses_ffmpeg.store(false, Ordering::Relaxed);
                self.metrics.set_state(PlaybackState::Stopped);
                self.metrics.clear_meters();
                false
            }
        }
    }

    fn activate_next_track(&mut self, opened: OpenedDecoder) {
        let dur = opened.track.effective_duration_ms();
        let tid = opened.track.id;
        let pos_ms = opened.current_relative_ms();
        self.maybe_request_native_rate(opened.src_rate);
        let buffered = self
            .producer
            .as_ref()
            .map(|p| RING_CAPACITY.saturating_sub(p.slots()))
            .unwrap_or(0);
        let ch = self.out_channels.max(1);
        let buffered_ms = (buffered as u64 * 1000) / (self.out_rate as u64 * ch as u64).max(1);
        let played_ms = self.metrics.played_ms(self.out_rate);
        let dac_pos_ms = pos_ms.saturating_sub(buffered_ms);
        let target_offset = if pos_ms < buffered_ms {
            -((played_ms + (buffered_ms - pos_ms)) as i64)
        } else {
            (dac_pos_ms as i64) - (played_ms as i64)
        };
        self.metrics
            .clock_offset_ms
            .store(target_offset, Ordering::Release);
        self.metrics
            .source_sample_rate
            .store(opened.reported_src_rate, Ordering::Relaxed);
        self.metrics.source_bit_depth.store(
            opened.track.audio.bit_depth.unwrap_or(0),
            Ordering::Relaxed,
        );
        self.metrics
            .resampler_active
            .store(opened.src_rate != self.out_rate, Ordering::Relaxed);
        self.metrics
            .active_rg_linear_bits
            .store(opened.rg_linear().to_bits(), Ordering::Relaxed);
        self.metrics
            .playing_uses_ffmpeg
            .store(opened.is_ffmpeg(), Ordering::Relaxed);
        self.current = Some(opened);
        self.metrics.duration_ms.store(dur, Ordering::Relaxed);
        emit_event(&self.evt_tx, AudioEvent::TrackStarted(tid));
        debug!("Transitioned playback to track {}", tid.0);
    }

    fn stop_playback(&mut self) {
        self.current = None;
        self.next_queued = None;
        self.preloaded_next = None;
        self.active_xfade = None;
        self.bump_open_gen();
        self.bump_preload_gen();
        self.dsp.reset();
        self.metrics.set_state(PlaybackState::Stopped);
        self.metrics.source_sample_rate.store(0, Ordering::Relaxed);
        self.metrics.source_bit_depth.store(0, Ordering::Relaxed);
        self.metrics.resampler_active.store(false, Ordering::Relaxed);
        self.metrics.playing_uses_ffmpeg.store(false, Ordering::Relaxed);
        self.metrics
            .active_rg_linear_bits
            .store(1.0_f32.to_bits(), Ordering::Relaxed);
        self.metrics.clear_meters();
        trigger_flush(&self.metrics);
        self.metrics.reset_clock(0);
    }

    /// Handles a coalesced batch of commands; returns `true` if the loop should exit.
    fn handle_commands(&mut self, first: AudioCommand) -> bool {
        let mut should_exit = false;
        for c in coalesce_commands(first, &self.cmd_rx) {
            match c {
                AudioCommand::Shutdown => {
                    should_exit = true;
                    break;
                }
                AudioCommand::SetOutputConfig { mode, .. } => {
                    self.output_mode = mode;
                    self.last_negotiated_rate = None;
                }
                AudioCommand::SwapOutput {
                    producer: new_prod,
                    out_rate: new_rate,
                    out_channels: new_ch,
                    mode,
                } => {
                    self.apply_swap_output(new_prod, new_rate, new_ch, mode);
                }
                AudioCommand::DisableOutput => {
                    self.disable_output();
                }
                AudioCommand::SetVolume(v) => {
                    self.metrics
                        .volume_bits
                        .store(v.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
                }
                AudioCommand::SetEq(cfg) => {
                    if let Some(ref mut xf) = self.active_xfade {
                        xf.next_dsp.eq.recompute(cfg.clone());
                    }
                    self.dsp.eq.recompute(cfg);
                }
                AudioCommand::SetParametricEq(cfg) => {
                    if let Some(ref mut xf) = self.active_xfade {
                        xf.next_dsp.parametric_eq.recompute(cfg.clone());
                    }
                    self.dsp.parametric_eq.recompute(cfg);
                }
                AudioCommand::SetCrossfeed(cfg) => {
                    if let Some(ref mut xf) = self.active_xfade {
                        xf.next_dsp.crossfeed.recompute(cfg.clone());
                    }
                    self.dsp.crossfeed.recompute(cfg);
                }
                AudioCommand::SetSkipSilence(cfg) => {
                    if let Some(ref mut xf) = self.active_xfade {
                        xf.next_dsp.skip_silence.recompute(cfg.clone());
                    }
                    self.dsp.skip_silence.recompute(cfg);
                }
                AudioCommand::SetDownmix(mode) => {
                    if let Some(ref mut xf) = self.active_xfade {
                        xf.next_dsp.downmix.mode = mode;
                    }
                    self.dsp.downmix.mode = mode;
                }
                AudioCommand::SetDspOrder(order) => {
                    if !order.is_empty() {
                        if let Some(ref mut xf) = self.active_xfade {
                            xf.next_dsp.order = order.clone();
                        }
                        self.dsp.order = order;
                    }
                }
                AudioCommand::SetLimiter(enabled) => {
                    if let Some(ref mut xf) = self.active_xfade {
                        xf.next_dsp.limiter.enabled = enabled;
                    }
                    self.dsp.limiter.enabled = enabled;
                }
                AudioCommand::SetTrackCrossfade(cfg) => {
                    self.crossfade_cfg = cfg;
                }
                AudioCommand::Pause => {
                    if self.current.is_some() {
                        self.metrics.set_state(PlaybackState::Paused);
                    } else if self.open_in_flight {
                        self.pending_open_paused = true;
                        self.metrics.set_state(PlaybackState::Paused);
                    }
                }
                AudioCommand::Resume => {
                    if self.producer.is_none() || self.out_rate == 0 {
                        error!("Cannot resume playback: no active audio output device");
                        emit_event(
                            &self.evt_tx,
                            AudioEvent::Error("Playback aborted: no audio output device active".into()),
                        );
                        self.stop_playback();
                    } else if self.current.is_some() {
                        self.metrics.set_state(PlaybackState::Playing);
                    } else if self.open_in_flight {
                        self.pending_open_paused = false;
                    }
                }
                AudioCommand::Stop => self.stop_playback(),
                AudioCommand::SeekMs(ms) => {
                    if let Some(ref mut cur) = self.current {
                        self.active_xfade = None;
                        self.metrics.set_output_muted_gate(true);
                        trigger_flush(&self.metrics);
                        self.metrics.reset_clock(ms);
                        self.dsp.reset();
                        cur.seek_relative_ms(ms);
                        let now = Instant::now();
                        let rapid_scrub = self
                            .last_seek_at
                            .is_some_and(|prev| now.duration_since(prev) < Duration::from_millis(350));
                        self.last_seek_at = Some(now);
                        self.scrub_active_until =
                            rapid_scrub.then(|| now + Duration::from_millis(240));
                        self.prefill_current(60);
                        self.metrics.set_output_muted_gate(false);
                    } else if self.open_in_flight {
                        self.pending_open_seek_ms = Some(ms);
                        self.metrics.reset_clock(ms);
                    }
                }
                AudioCommand::QueueNext(next) => {
                    self.next_queued = next;
                    self.preloaded_next = None;
                    self.active_xfade = None;
                    self.bump_preload_gen();
                }
                AudioCommand::PlayTrack {
                    track,
                    replay_gain_linear,
                } => {
                    if self.producer.is_none() || self.out_rate == 0 {
                        error!("Cannot start playback: no active audio output device");
                        emit_event(
                            &self.evt_tx,
                            AudioEvent::Error("Playback aborted: no audio output device active".into()),
                        );
                        self.stop_playback();
                        continue;
                    }
                    self.metrics.set_output_muted_gate(true);
                    trigger_flush(&self.metrics);
                    self.metrics.reset_clock(0);
                    self.current = None;
                    self.dsp.reset();
                    self.preloaded_next = None;
                    self.active_xfade = None;
                    self.scrub_active_until = None;
                    self.last_seek_at = None;
                    self.bump_preload_gen();
                    self.open_gen = self.open_gen.wrapping_add(1);
                    self.open_latest_gen.store(self.open_gen, Ordering::Release);
                    self.open_in_flight = true;
                    self.pending_open_seek_ms = None;
                    self.pending_open_paused = false;
                    self.metrics
                        .duration_ms
                        .store(track.effective_duration_ms(), Ordering::Relaxed);
                    self.metrics
                        .playing_uses_ffmpeg
                        .store(track.is_stream(), Ordering::Relaxed);
                    if let Err(e) = self.open_req_tx.send((
                        self.open_gen,
                        track,
                        replay_gain_linear,
                        self.out_rate,
                    )) {
                        error!("Audio opener worker channel closed: {e}");
                        self.open_in_flight = false;
                        self.metrics.set_state(PlaybackState::Stopped);
                        emit_event(
                            &self.evt_tx,
                            AudioEvent::Error("Audio opener worker unavailable".into()),
                        );
                    }
                }
            }
        }
        self.metrics
            .active_dsp_mask
            .store(self.dsp.active_mask(), Ordering::Relaxed);
        should_exit
    }

    fn drain_preload_and_maybe_spawn(&mut self) {
        while let Ok((pgen, pre_rate, res)) = self.preload_rx.try_recv() {
            if pgen != self.preload_gen {
                continue;
            }
            self.preload_in_flight = false;
            match res {
                Ok(mut opened) => {
                    if pre_rate != self.out_rate
                        && let Err(e) = opened.reconfigure_output_rate(self.out_rate)
                    {
                        warn!(
                            "Failed to reconfigure preloaded resampler to {} Hz: {e}",
                            self.out_rate
                        );
                    }
                    self.preloaded_next = Some(opened);
                }
                Err(e) => {
                    emit_event(&self.evt_tx, AudioEvent::Error(e.to_string()));
                }
            }
        }

        if let Some(ref mut cur) = self.current
            && let Some(title) = cur.poll_stream_title()
        {
            emit_event(
                &self.evt_tx,
                AudioEvent::StreamMetadata {
                    track_id: cur.track.id,
                    title,
                },
            );
        }

        // Pre-open queued track off-thread ahead of EOF (or crossfade window) so disk I/O / probing never stalls playback.
        let preload_lead_ms = (self.crossfade_cfg.duration_ms as u64 + 3_000).max(8_000);
        if self.active_xfade.is_none()
            && self.preloaded_next.is_none()
            && !self.preload_in_flight
            && let Some(ref cur) = self.current
            && !cur.track.is_stream()
            && cur.remaining_ms() <= preload_lead_ms
            && let Some((next_track, next_rg)) = self.next_queued.take()
        {
            self.preload_in_flight = true;
            if let Err(e) =
                self.preload_req_tx
                    .send((self.preload_gen, next_track, next_rg, self.out_rate))
            {
                warn!("Audio preload worker channel closed: {e}");
                self.preload_in_flight = false;
            }
        }
    }

    fn run(&mut self) {
        let mut _timer_guard: Option<TimerPeriodGuard> = None;
        loop {
            let actively_playing =
                self.current.is_some() && self.metrics.state() == PlaybackState::Playing;
            if actively_playing && _timer_guard.is_none() {
                _timer_guard = Some(TimerPeriodGuard::acquire(1));
            } else if !actively_playing && _timer_guard.is_some() {
                _timer_guard = None;
            }

            while let Ok((ogen, opened_rate, res)) = self.open_rx.try_recv() {
                if ogen == self.open_gen {
                    self.open_in_flight = false;
                    self.finish_pending_open(opened_rate, res);
                }
            }

            let first_cmd = if let Some(c) = self.pending_cmd.take() {
                Some(c)
            } else if self.current.is_some() && self.metrics.state() == PlaybackState::Playing {
                match self.cmd_rx.try_recv() {
                    Ok(c) => Some(c),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => Some(AudioCommand::Shutdown),
                }
            } else if self.open_in_flight {
                select! {
                    recv(self.cmd_rx) -> msg => match msg {
                        Ok(c) => Some(c),
                        Err(_) => Some(AudioCommand::Shutdown),
                    },
                    recv(self.open_rx) -> msg => {
                        if let Ok((ogen, opened_rate, res)) = msg
                            && ogen == self.open_gen
                        {
                            self.open_in_flight = false;
                            self.finish_pending_open(opened_rate, res);
                        }
                        None
                    }
                }
            } else {
                match self.cmd_rx.recv() {
                    Ok(c) => Some(c),
                    Err(_) => Some(AudioCommand::Shutdown),
                }
            };

            if let Some(first) = first_cmd {
                if self.handle_commands(first) {
                    break;
                }
                continue;
            }

            if self.metrics.state() != PlaybackState::Playing {
                continue;
            }

            self.drain_preload_and_maybe_spawn();

            if self.current.is_none() {
                continue;
            }
            let Some(ref producer) = self.producer else {
                self.stop_playback();
                continue;
            };

            // Use a tight ~220 ms buffer only while actively scrubbing for instant responsiveness,
            // maintaining ~800 ms steady-state for dropout immunity.
            let is_scrubbing = self
                .scrub_active_until
                .is_some_and(|until| Instant::now() < until);
            let target_ms = if is_scrubbing { 220 } else { 800 };
            let wake_min = if is_scrubbing { 1024 } else { 2048 };
            let ch = self.out_channels.max(1);
            let free = (producer.slots() / ch) * ch;
            let target_buffered =
                ((self.out_rate as usize * ch * target_ms) / 1000)
                    .clamp(4096, RING_CAPACITY.saturating_sub(2048));
            let buffered = RING_CAPACITY.saturating_sub(producer.slots());
            let headroom = ((target_buffered.saturating_sub(buffered).min(free)) / ch) * ch;
            if headroom < wake_min {
                let wait_ms = if is_scrubbing { 8 } else { 20 };
                match self.cmd_rx.recv_timeout(Duration::from_millis(wait_ms)) {
                    Ok(c) => self.pending_cmd = Some(c),
                    Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                }
                continue;
            }

            if self.active_xfade.is_none()
                && self.crossfade_cfg.enabled
                && self.crossfade_cfg.duration_ms >= 200
                && let Some(ref cur) = self.current
                && !cur.track.is_stream()
                && cur.remaining_ms() <= self.crossfade_cfg.duration_ms as u64
                && let Some(nxt) = self.preloaded_next.take()
            {
                if self.crossfade_cfg.skip_same_album && tracks_share_album(&cur.track, &nxt.track) {
                    self.preloaded_next = Some(nxt);
                } else {
                    let total_frames = ((self.crossfade_cfg.duration_ms as u64 * self.out_rate as u64)
                        / 1000)
                        .max(1);
                    debug!(
                        "Starting {} ms crossfade from track {} to {}",
                        self.crossfade_cfg.duration_ms, cur.track.id.0, nxt.track.id.0
                    );
                    self.active_xfade = Some(ActiveCrossfade {
                        next: nxt,
                        next_dsp: self.dsp.clone_reset(self.out_rate),
                        total_frames,
                        elapsed_frames: 0,
                    });
                }
            }

            let Some(cur) = self.current.as_mut() else {
                continue;
            };
            if cur.out_pending_pos >= cur.out_pending.len() {
                match cur.decode_more(self.out_channels, &mut self.dsp) {
                    Ok(true) => {}
                    Ok(false) => {
                        let finished_id = cur.track.id;
                        emit_event(&self.evt_tx, AudioEvent::TrackFinished(finished_id));

                        if let Some(xf) = self.active_xfade.take() {
                            self.dsp = xf.next_dsp;
                            self.activate_next_track(xf.next);
                            continue;
                        }

                        let next_opened = self.preloaded_next.take().or_else(|| {
                            let (t, rg) = self.next_queued.take()?;
                            match OpenedDecoder::open(t, rg, self.out_rate) {
                                Ok(opened) => Some(opened),
                                Err(e) => {
                                    error!("Failed to open next gapless track: {e}");
                                    emit_event(&self.evt_tx, AudioEvent::Error(e.to_string()));
                                    None
                                }
                            }
                        });

                        if let Some(opened) = next_opened {
                            self.activate_next_track(opened);
                            continue;
                        }

                        self.current = None;
                        self.dsp.reset();
                        self.metrics.set_state(PlaybackState::Stopped);
                        self.metrics.reset_clock(0);
                        self.metrics.playing_uses_ffmpeg.store(false, Ordering::Relaxed);
                        self.metrics.clear_meters();
                        continue;
                    }
                    Err(e) => {
                        self.active_xfade = None;
                        emit_event(&self.evt_tx, AudioEvent::Error(e.to_string()));
                        self.current = None;
                        self.metrics.set_state(PlaybackState::Stopped);
                        self.metrics.clear_meters();
                        continue;
                    }
                }
            }

            if let Some(mut xf) = self.active_xfade.take() {
                let mut next_eof = false;
                if xf.next.out_pending_pos >= xf.next.out_pending.len() {
                    match xf.next.decode_more(self.out_channels, &mut xf.next_dsp) {
                        Ok(true) => {}
                        Ok(false) => next_eof = true,
                        Err(e) => {
                            warn!("Crossfade next track decode error: {e}");
                            emit_event(&self.evt_tx, AudioEvent::Error(e.to_string()));
                            next_eof = true;
                        }
                    }
                }

                if !next_eof {
                    let ch = self.out_channels.max(1);
                    let max_frames = (headroom / ch).clamp(1, 1024);
                    let (mix_frames, rel_pos_ms) = {
                        let cur = self.current.as_ref().expect("current active");
                        let cur_avail_frames = (cur.out_pending.len() - cur.out_pending_pos) / ch;
                        let next_avail_frames =
                            (xf.next.out_pending.len() - xf.next.out_pending_pos) / ch;
                        let rem_xfade_frames =
                            xf.total_frames.saturating_sub(xf.elapsed_frames) as usize;
                        (
                            max_frames
                                .min(cur_avail_frames)
                                .min(next_avail_frames)
                                .min(rem_xfade_frames),
                            cur.current_relative_ms(),
                        )
                    };

                    let mut committed_samples = 0_usize;
                    if mix_frames > 0 {
                        let mix_samples = mix_frames * ch;
                        self.xfade_mix_buf.resize(mix_samples, 0.0);
                        {
                            let cur = self.current.as_ref().expect("current active");
                            let cur_slice = &cur.out_pending
                                [cur.out_pending_pos..cur.out_pending_pos + mix_samples];
                            let next_slice = &xf.next.out_pending
                                [xf.next.out_pending_pos..xf.next.out_pending_pos + mix_samples];
                            for (f, ((out_frame, cur_frame), next_frame)) in self
                                .xfade_mix_buf
                                .chunks_exact_mut(ch)
                                .zip(cur_slice.chunks_exact(ch))
                                .zip(next_slice.chunks_exact(ch))
                                .enumerate()
                            {
                                let progress =
                                    (xf.elapsed_frames + f as u64) as f32 / xf.total_frames as f32;
                                let (g_out, g_in) = equal_power_gains(progress);
                                for c in 0..ch {
                                    out_frame[c] =
                                        cur_frame[c] * g_out + next_frame[c] * g_in;
                                }
                            }
                        }

                        if let Some(ref mut producer) = self.producer
                            && let Ok(mut chunk) = producer.write_chunk(mix_samples)
                        {
                            let (d1, d2) = chunk.as_mut_slices();
                            let n1 = d1.len();
                            d1.copy_from_slice(&self.xfade_mix_buf[..n1]);
                            d2.copy_from_slice(&self.xfade_mix_buf[n1..]);
                            chunk.commit_all();
                            if let Some(cur) = self.current.as_mut() {
                                cur.out_pending_pos += mix_samples;
                            }
                            xf.next.out_pending_pos += mix_samples;
                            xf.elapsed_frames += mix_frames as u64;
                            committed_samples = mix_samples;
                        }
                    }

                    if committed_samples > 0 {
                        sync_hardware_clock(
                            &self.metrics,
                            self.out_channels,
                            self.out_rate,
                            buffered + committed_samples,
                            rel_pos_ms,
                        );
                    }

                    if xf.elapsed_frames >= xf.total_frames {
                        let finished_id = self.current.as_ref().expect("current active").track.id;
                        emit_event(&self.evt_tx, AudioEvent::TrackFinished(finished_id));
                        self.dsp = xf.next_dsp;
                        self.activate_next_track(xf.next);
                    } else {
                        self.active_xfade = Some(xf);
                    }
                    continue;
                }
            }

            if let Some(cur) = self.current.as_mut() {
                let remaining = &cur.out_pending[cur.out_pending_pos..];
                let ch = self.out_channels.max(1);
                let max_step = 4096 * ch;
                let to_write = ((remaining.len().min(headroom).min(max_step)) / ch) * ch;
                if to_write > 0
                    && let Some(ref mut producer) = self.producer
                    && let Ok(mut chunk) = producer.write_chunk(to_write)
                {
                    let slice = &remaining[..to_write];
                    let (d1, d2) = chunk.as_mut_slices();
                    let n1 = d1.len();
                    d1.copy_from_slice(&slice[..n1]);
                    d2.copy_from_slice(&slice[n1..]);
                    chunk.commit_all();
                    cur.out_pending_pos += to_write;
                    sync_hardware_clock(
                        &self.metrics,
                        self.out_channels,
                        self.out_rate,
                        buffered + to_write,
                        cur.current_relative_ms(),
                    );
                }
            }
        }
    }
}

fn sync_hardware_clock(
    metrics: &SharedPlaybackMetrics,
    out_channels: usize,
    out_rate: u32,
    new_buffered: usize,
    rel_pos_ms: u64,
) {
    let ch = out_channels.max(1);
    let buffered_ms = (new_buffered as u64 * 1000) / (out_rate as u64 * ch as u64).max(1);
    let dac_pos_ms = rel_pos_ms.saturating_sub(buffered_ms);
    let clock_pos_ms = metrics.position_ms();
    if dac_pos_ms > 0 && dac_pos_ms.abs_diff(clock_pos_ms) > 45 {
        let played_ms = metrics.played_ms(out_rate);
        let new_offset = (dac_pos_ms as i64) - (played_ms as i64);
        metrics.clock_offset_ms.store(new_offset, Ordering::Release);
    }
}

pub(crate) fn decoder_loop(
    cmd_rx: Receiver<AudioCommand>,
    out_tx: Sender<OutputRequest>,
    evt_tx: Sender<AudioEvent>,
    metrics: Arc<SharedPlaybackMetrics>,
    producer: Option<rtrb::Producer<f32>>,
    out_rate: u32,
    out_channels: usize,
) {
    boost_audio_thread_priority(false);

    let mut state = DecoderLoopState::new(
        cmd_rx,
        out_tx,
        evt_tx,
        metrics,
        producer,
        out_rate,
        out_channels,
    );
    state.run();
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
}

