use crate::decoder::OpenedDecoder;
use crate::dsp::{DspRack, equal_power_gains};
use crate::output::{TimerPeriodGuard, boost_audio_thread_priority};
use crate::spectrum::SpectrumAnalyzer;
use crate::{
    AudioCommand, AudioError, AudioEvent, OutputMode, OutputRequest, RING_CAPACITY,
    SCOPE_SAMPLES, SharedPlaybackMetrics, TrackCrossfadeConfig,
};
use crossbeam_channel::{Receiver, Sender, TryRecvError, unbounded};
use rb_core::{PlaybackState, Track};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;
use tracing::{debug, error, warn};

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
    producer: rtrb::Producer<f32>,
    out_rate: u32,
    out_channels: usize,

    current: Option<OpenedDecoder>,
    next_queued: Option<(Track, f32)>,
    preloaded_next: Option<OpenedDecoder>,
    active_xfade: Option<ActiveCrossfade>,
    crossfade_cfg: TrackCrossfadeConfig,
    xfade_mix_buf: Vec<f32>,
    preload_gen: u64,
    preload_latest_gen: Arc<AtomicU64>,
    preload_in_flight: bool,
    preload_req_tx: Sender<PreloadReq>,
    preload_rx: Receiver<PreloadMsg>,
    dsp: DspRack,
    spectrum: SpectrumAnalyzer,
    output_mode: OutputMode,
    last_negotiated_rate: Option<u32>,
    pending_cmd: Option<AudioCommand>,
}

impl DecoderLoopState {
    fn new(
        cmd_rx: Receiver<AudioCommand>,
        out_tx: Sender<OutputRequest>,
        evt_tx: Sender<AudioEvent>,
        metrics: Arc<SharedPlaybackMetrics>,
        producer: rtrb::Producer<f32>,
        out_rate: u32,
        out_channels: usize,
    ) -> Self {
        let (preload_tx, preload_rx) = unbounded::<PreloadMsg>();
        let (preload_req_tx, preload_req_rx) = unbounded::<PreloadReq>();
        let preload_latest_gen = Arc::new(AtomicU64::new(0));
        let worker_latest_gen = Arc::clone(&preload_latest_gen);
        if let Err(e) = thread::Builder::new()
            .name("rb-audio-preload".into())
            .spawn(move || {
                while let Ok((pgen, next_track, next_rg, target_rate)) = preload_req_rx.recv() {
                    if worker_latest_gen.load(Ordering::Acquire) != pgen {
                        continue;
                    }
                    let res = OpenedDecoder::open(next_track, next_rg, target_rate);
                    if preload_tx.send((pgen, target_rate, res)).is_err() {
                        break;
                    }
                }
            })
        {
            error!("Failed to spawn audio preload worker thread: {e}");
        }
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
            preload_gen: 0,
            preload_latest_gen,
            preload_in_flight: false,
            preload_req_tx,
            preload_rx,
            dsp: DspRack::new(out_rate),
            spectrum: SpectrumAnalyzer::new(),
            output_mode: OutputMode::Shared,
            last_negotiated_rate: None,
            pending_cmd: None,
        }
    }

    fn bump_preload_gen(&mut self) {
        self.preload_gen = self.preload_gen.wrapping_add(1);
        self.preload_latest_gen
            .store(self.preload_gen, Ordering::Release);
        self.preload_in_flight = false;
    }

    fn maybe_request_native_rate(&mut self, src_rate: u32) {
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
            }
        }
    }

    fn activate_next_track(&mut self, opened: OpenedDecoder) {
        let dur = opened.track.effective_duration_ms();
        let tid = opened.track.id;
        let pos_ms = opened.current_relative_ms();
        self.maybe_request_native_rate(opened.src_rate);
        self.metrics
            .source_sample_rate
            .store(opened.src_rate, Ordering::Relaxed);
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
        self.current = Some(opened);
        self.metrics.duration_ms.store(dur, Ordering::Relaxed);
        self.metrics.position_ms.store(pos_ms, Ordering::Relaxed);
        let _ = self.evt_tx.send(AudioEvent::TrackStarted(tid));
        debug!("Transitioned playback to track {}", tid.0);
    }

    fn stop_playback(&mut self) {
        self.current = None;
        self.next_queued = None;
        self.preloaded_next = None;
        self.active_xfade = None;
        self.bump_preload_gen();
        self.dsp.reset();
        self.spectrum.reset();
        self.metrics.set_state(PlaybackState::Stopped);
        self.metrics.position_ms.store(0, Ordering::Relaxed);
        self.metrics.source_sample_rate.store(0, Ordering::Relaxed);
        self.metrics.source_bit_depth.store(0, Ordering::Relaxed);
        self.metrics.resampler_active.store(false, Ordering::Relaxed);
        self.metrics
            .active_rg_linear_bits
            .store(1.0_f32.to_bits(), Ordering::Relaxed);
        self.metrics.clear_meters();
        trigger_flush(&self.metrics);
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
                    self.output_mode = mode;
                    self.producer = new_prod;
                    self.out_rate = new_rate;
                    self.out_channels = new_ch;
                    self.dsp.set_sample_rate(self.out_rate);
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
                    }
                }
                AudioCommand::Resume => {
                    if self.current.is_some() {
                        self.metrics.set_state(PlaybackState::Playing);
                    }
                }
                AudioCommand::Stop => self.stop_playback(),
                AudioCommand::SeekMs(ms) => {
                    if let Some(ref mut cur) = self.current {
                        self.active_xfade = None;
                        trigger_flush(&self.metrics);
                        self.dsp.reset();
                        cur.seek_relative_ms(ms);
                        self.metrics.position_ms.store(ms, Ordering::Relaxed);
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
                    trigger_flush(&self.metrics);
                    self.dsp.reset();
                    self.spectrum.reset();
                    self.preloaded_next = None;
                    self.active_xfade = None;
                    self.bump_preload_gen();
                    let dur = track.effective_duration_ms();
                    let tid = track.id;
                    match OpenedDecoder::open(track, replay_gain_linear, self.out_rate) {
                        Ok(mut opened) => {
                            self.maybe_request_native_rate(opened.src_rate);
                            // Pre-fill ~60 ms before unmuting hardware output so Play never triggers a startup underrun.
                            let prefill_cap =
                                ((self.out_rate as usize * self.out_channels.max(1) * 6) / 100)
                                    .min(self.producer.slots());
                            let mut prefilled = 0_usize;
                            while prefilled < prefill_cap {
                                if opened.out_pending_pos >= opened.out_pending.len() {
                                    match opened.decode_more(self.out_channels, &mut self.dsp) {
                                        Ok(true) => {}
                                        _ => break,
                                    }
                                }
                                let rem = &opened.out_pending[opened.out_pending_pos..];
                                let n = rem
                                    .len()
                                    .min(prefill_cap - prefilled)
                                    .min(self.producer.slots());
                                if n == 0 {
                                    break;
                                }
                                if let Ok(mut chunk) = self.producer.write_chunk(n) {
                                    let slice = &rem[..n];
                                    let (d1, d2) = chunk.as_mut_slices();
                                    let n1 = d1.len();
                                    d1.copy_from_slice(&slice[..n1]);
                                    d2.copy_from_slice(&slice[n1..]);
                                    chunk.commit_all();
                                    opened.out_pending_pos += n;
                                    prefilled += n;
                                } else {
                                    break;
                                }
                            }

                            self.metrics
                                .source_sample_rate
                                .store(opened.src_rate, Ordering::Relaxed);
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
                            self.current = Some(opened);
                            self.metrics.duration_ms.store(dur, Ordering::Relaxed);
                            self.metrics.position_ms.store(0, Ordering::Relaxed);
                            self.metrics.set_state(PlaybackState::Playing);
                            let _ = self.evt_tx.send(AudioEvent::TrackStarted(tid));
                        }
                        Err(e) => {
                            error!("Failed to open track: {e}");
                            let _ = self.evt_tx.send(AudioEvent::Error(e.to_string()));
                            self.current = None;
                            self.metrics.set_state(PlaybackState::Stopped);
                            self.metrics.clear_meters();
                        }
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
                    let _ = self.evt_tx.send(AudioEvent::Error(e.to_string()));
                }
            }
        }

        if let Some(ref mut cur) = self.current
            && let Some(title) = cur.poll_stream_title()
        {
            let _ = self.evt_tx.send(AudioEvent::StreamMetadata {
                track_id: cur.track.id,
                title,
            });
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
            let _ = self
                .preload_req_tx
                .send((self.preload_gen, next_track, next_rg, self.out_rate));
        }
    }

    fn run(&mut self) {
        loop {
            let first_cmd = if let Some(c) = self.pending_cmd.take() {
                Some(c)
            } else if self.current.is_some() && self.metrics.state() == PlaybackState::Playing {
                match self.cmd_rx.try_recv() {
                    Ok(c) => Some(c),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => Some(AudioCommand::Shutdown),
                }
            } else {
                match self.cmd_rx.recv_timeout(Duration::from_millis(25)) {
                    Ok(c) => Some(c),
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => None,
                    Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                        Some(AudioCommand::Shutdown)
                    }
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

            // Maintain ~800 ms ringbuffer fill to absorb OS/disk/GPU scheduling spikes without dropouts.
            let free = self.producer.slots();
            let target_buffered = ((self.out_rate as usize * self.out_channels.max(1) * 80) / 100)
                .clamp(16384, RING_CAPACITY.saturating_sub(2048));
            let buffered = RING_CAPACITY.saturating_sub(free);
            let headroom = target_buffered.saturating_sub(buffered).min(free);
            if headroom < 2048 {
                match self.cmd_rx.recv_timeout(Duration::from_millis(12)) {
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
                        let _ = self.evt_tx.send(AudioEvent::TrackFinished(finished_id));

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
                                    let _ = self.evt_tx.send(AudioEvent::Error(e.to_string()));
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
                        self.spectrum.reset();
                        self.metrics.set_state(PlaybackState::Stopped);
                        self.metrics.position_ms.store(0, Ordering::Relaxed);
                        self.metrics.clear_meters();
                        continue;
                    }
                    Err(e) => {
                        self.active_xfade = None;
                        let _ = self.evt_tx.send(AudioEvent::Error(e.to_string()));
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
                            let _ = self.evt_tx.send(AudioEvent::Error(e.to_string()));
                            next_eof = true;
                        }
                    }
                }

                if !next_eof {
                    let ch = self.out_channels.max(1);
                    let max_frames = (headroom / ch).max(1);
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

                        if let Ok(mut chunk) = self.producer.write_chunk(mix_samples) {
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
                        publish_telemetry(
                            &mut self.spectrum,
                            &self.metrics,
                            self.out_channels,
                            self.out_rate,
                            &self.xfade_mix_buf,
                            buffered + committed_samples,
                            rel_pos_ms,
                        );
                    }

                    if xf.elapsed_frames >= xf.total_frames {
                        let finished_id = self.current.as_ref().expect("current active").track.id;
                        let _ = self.evt_tx.send(AudioEvent::TrackFinished(finished_id));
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
                let to_write = remaining.len().min(headroom);
                if to_write > 0
                    && let Ok(mut chunk) = self.producer.write_chunk(to_write)
                {
                    let slice = &remaining[..to_write];
                    let (d1, d2) = chunk.as_mut_slices();
                    let n1 = d1.len();
                    d1.copy_from_slice(&slice[..n1]);
                    d2.copy_from_slice(&slice[n1..]);
                    chunk.commit_all();
                    cur.out_pending_pos += to_write;
                    publish_telemetry(
                        &mut self.spectrum,
                        &self.metrics,
                        self.out_channels,
                        self.out_rate,
                        slice,
                        buffered + to_write,
                        cur.current_relative_ms(),
                    );
                }
            }
        }
    }
}

fn publish_telemetry(
    spectrum: &mut SpectrumAnalyzer,
    metrics: &SharedPlaybackMetrics,
    out_channels: usize,
    out_rate: u32,
    slice: &[f32],
    new_buffered: usize,
    rel_pos_ms: u64,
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

    let buffered_ms = (new_buffered as u64 * 1000) / (out_rate as u64 * ch as u64).max(1);
    let dac_pos_ms = rel_pos_ms.saturating_sub(buffered_ms);
    metrics.position_ms.store(dac_pos_ms, Ordering::Relaxed);
}

pub(crate) fn decoder_loop(
    cmd_rx: Receiver<AudioCommand>,
    out_tx: Sender<OutputRequest>,
    evt_tx: Sender<AudioEvent>,
    metrics: Arc<SharedPlaybackMetrics>,
    producer: rtrb::Producer<f32>,
    out_rate: u32,
    out_channels: usize,
) {
    boost_audio_thread_priority(false);
    let _timer_guard = TimerPeriodGuard::acquire(1);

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

