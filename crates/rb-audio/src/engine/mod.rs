mod commands;
mod crossfade;
mod diag;
mod opener;

pub use crossfade::{TrackCrossfadeConfig, equal_power_gains};

use crate::decoder::OpenedDecoder;
use crate::dsp::DspRack;
use crate::platform::{TimerPeriodGuard, boost_audio_thread_priority};
use crate::{
    AudioCommand, AudioError, AudioEvent, OutputMode, OutputRequest, RING_CAPACITY,
    SharedPlaybackMetrics,
};
use commands::coalesce_commands;
use crossbeam_channel::{Receiver, Sender, TryRecvError, select};
use crossfade::{CrossfadeMixer, CrossfadeStepOutcome, open_gapless_fallback};
use diag::{DiagContext, PlaybackDiagTracker};
use opener::TrackOpener;
use rb_core::PlaybackState;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};
use tracing::{debug, error, warn};

use crate::emit_audio_event as emit_event;

fn trigger_flush(metrics: &SharedPlaybackMetrics) {
    let t0 = Instant::now();
    let next = metrics.flush_req.fetch_add(1, Ordering::AcqRel) + 1;
    let deadline = t0 + Duration::from_millis(45);
    while metrics.flush_ack.load(Ordering::Acquire) < next {
        if Instant::now() >= deadline {
            warn!("Audio ringbuffer flush timed out after 45 ms");
            return;
        }
        thread::sleep(Duration::from_millis(1));
    }
    let elapsed_ms = t0.elapsed().as_millis();
    if elapsed_ms >= 15 {
        warn!("Audio ringbuffer flush took {elapsed_ms} ms");
    }
}

struct PendingTransition {
    finished_id: Option<rb_core::TrackId>,
    started_id: rb_core::TrackId,
    due_played_frames: u64,
}

struct DecoderLoopState {
    cmd_rx: Receiver<AudioCommand>,
    out_tx: Sender<OutputRequest>,
    evt_tx: Sender<AudioEvent>,
    metrics: Arc<SharedPlaybackMetrics>,
    producer: Option<rtrb::Producer<f32>>,
    out_rate: u32,
    out_channels: usize,

    current: Option<OpenedDecoder>,
    next_queued: Option<(rb_core::Track, f32)>,
    preloaded_next: Option<OpenedDecoder>,
    crossfade: CrossfadeMixer,
    opener: TrackOpener,
    dsp: DspRack,
    output_mode: OutputMode,
    last_negotiated_rate: Option<u32>,
    scrub_active_until: Option<Instant>,
    last_seek_at: Option<Instant>,
    pending_cmd: Option<AudioCommand>,
    pending_transitions: VecDeque<PendingTransition>,
    draining_eof: Option<(rb_core::TrackId, u64, Instant)>,
    diag: PlaybackDiagTracker,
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
            crossfade: CrossfadeMixer::default(),
            opener: TrackOpener::new(),
            dsp: DspRack::new(dsp_rate),
            output_mode: OutputMode::Shared,
            last_negotiated_rate: None,
            scrub_active_until: None,
            last_seek_at: None,
            pending_cmd: None,
            pending_transitions: VecDeque::new(),
            draining_eof: None,
            diag: PlaybackDiagTracker::default(),
        }
    }

    fn due_played_frame_now(&self) -> u64 {
        let ch = self.out_channels.max(1);
        let buffered_frames = (self.current_buffered_samples() / ch) as u64;
        self.metrics
            .played_frames
            .load(Ordering::Acquire)
            .saturating_add(buffered_frames)
    }

    fn flush_due_transitions(&mut self) {
        let played = self.metrics.played_frames.load(Ordering::Acquire);
        while let Some(front) = self.pending_transitions.front() {
            if played < front.due_played_frames {
                break;
            }
            if let Some(tr) = self.pending_transitions.pop_front() {
                if let Some(fin) = tr.finished_id {
                    emit_event(&self.evt_tx, AudioEvent::TrackFinished(fin));
                }
                emit_event(&self.evt_tx, AudioEvent::TrackStarted(tr.started_id));
            }
        }
    }

    fn flush_all_pending_transitions(&mut self) {
        while let Some(tr) = self.pending_transitions.pop_front() {
            if let Some(fin) = tr.finished_id {
                emit_event(&self.evt_tx, AudioEvent::TrackFinished(fin));
            }
            emit_event(&self.evt_tx, AudioEvent::TrackStarted(tr.started_id));
        }
    }

    fn current_buffered_samples(&self) -> usize {
        self.producer
            .as_ref()
            .map(|p| RING_CAPACITY.saturating_sub(p.slots()))
            .unwrap_or(0)
    }

    fn samples_to_ms(&self, samples: usize) -> u64 {
        let ch = self.out_channels.max(1) as u64;
        (samples as u64 * 1000) / (self.out_rate as u64 * ch).max(1)
    }

    fn diag_context(&self, buffered_samples: usize) -> DiagContext {
        DiagContext {
            is_ffmpeg: self.current.as_ref().is_some_and(|c| c.is_ffmpeg()),
            src_rate: self.current.as_ref().map_or(0, |c| c.src_rate),
            out_rate: self.out_rate,
            output_mode: self.output_mode,
            dsp_mask: self.dsp.active_mask(),
            crossfade_active: self.crossfade.is_active(),
            scrubbing: self
                .scrub_active_until
                .is_some_and(|until| Instant::now() < until),
            buffered_ms: self.samples_to_ms(buffered_samples),
        }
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
                    Ok(false) => break,
                    Err(e) => {
                        warn!("Decode error during prefill for {}: {e}", cur.track.path.display());
                        emit_event(&self.evt_tx, AudioEvent::Error(e.to_string()));
                        break;
                    }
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
        self.crossfade.reconfigure_output_rate(self.out_rate);
        let now_due = self.due_played_frame_now();
        for tr in &mut self.pending_transitions {
            tr.due_played_frames = tr.due_played_frames.min(now_due);
        }
        self.flush_due_transitions();
    }

    fn disable_output(&mut self) {
        self.producer = None;
        self.out_rate = 0;
        self.stop_playback();
    }

    /// Briefly waits for `SwapOutput` after requesting a WASAPI Exclusive rate switch so the
    /// initial 60 ms prefill writes directly to the new sample-rate stream without dropping samples.
    fn wait_for_swap_output(&mut self, expected_rate: Option<u32>) -> bool {
        let started = Instant::now();
        let deadline = started + Duration::from_millis(350);
        loop {
            let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                warn!(
                    "Timed out waiting 350 ms for audio output swap; continuing with {} Hz",
                    self.out_rate
                );
                return true;
            };
            match self.cmd_rx.recv_timeout(rem) {
                Ok(AudioCommand::SwapOutput {
                    producer,
                    out_rate,
                    out_channels,
                    mode,
                }) => {
                    let elapsed_ms = started.elapsed().as_millis();
                    if elapsed_ms >= 50 {
                        warn!(
                            "Audio output swap took {elapsed_ms} ms ({} Hz -> {out_rate} Hz, {mode:?})",
                            self.out_rate
                        );
                    }
                    self.apply_swap_output(producer, out_rate, out_channels, mode);
                    // If UserConfig's initial exclusive stream arrived right before our PreferredRate
                    // swap completed, wait briefly for the second SwapOutput carrying the requested rate.
                    if let Some(exp) = expected_rate
                        && mode == OutputMode::WasapiExclusive
                        && out_rate != exp
                        && Instant::now() < deadline
                        && let Ok(Some(AudioCommand::SwapOutput {
                            producer: p2,
                            out_rate: r2,
                            out_channels: c2,
                            mode: m2,
                        })) = self.drain_one_swap_within(deadline)
                    {
                        self.apply_swap_output(p2, r2, c2, m2);
                    }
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
                    self.opener.pending_paused = true;
                }
                Ok(AudioCommand::Resume) => {
                    self.opener.pending_paused = false;
                }
                Ok(AudioCommand::SeekMs(ms)) => {
                    self.opener.pending_seek_ms = Some(ms);
                }
                Ok(other) => {
                    if self.handle_commands(other) {
                        return false;
                    }
                }
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                    warn!(
                        "Timed out waiting 350 ms for audio output swap; continuing with {} Hz",
                        self.out_rate
                    );
                    return true;
                }
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                    warn!("Audio command channel closed while waiting for SwapOutput");
                    return false;
                }
            }
        }
    }

    fn drain_one_swap_within(&mut self, deadline: Instant) -> Result<Option<AudioCommand>, ()> {
        while let Some(rem) = deadline.checked_duration_since(Instant::now()) {
            match self.cmd_rx.recv_timeout(rem.min(Duration::from_millis(120))) {
                Ok(cmd @ AudioCommand::SwapOutput { .. }) => return Ok(Some(cmd)),
                Ok(AudioCommand::DisableOutput) => {
                    self.disable_output();
                    return Err(());
                }
                Ok(cmd @ (AudioCommand::PlayTrack { .. }
                | AudioCommand::Stop
                | AudioCommand::Shutdown)) => {
                    self.pending_cmd = Some(cmd);
                    return Err(());
                }
                Ok(other) => {
                    if self.handle_commands(other) {
                        return Err(());
                    }
                }
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => return Ok(None),
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return Err(()),
            }
        }
        Ok(None)
    }

    fn finish_pending_open(&mut self, opened_rate: u32, res: Result<OpenedDecoder, AudioError>) -> bool {
        match res {
            Ok(mut opened) => {
                if self.maybe_request_native_rate(opened.src_rate)
                    && !self.wait_for_swap_output(Some(opened.src_rate))
                {
                    return false;
                }
                if let Some(ms) = self.opener.pending_seek_ms.take()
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
                let buffered = self.current_buffered_samples();
                let diag_ctx = self.diag_context(buffered);
                if let Some(ref cur) = self.current {
                    self.diag
                        .on_track_started(&cur.track, diag_ctx, &self.metrics);
                }
                let paused = self.opener.pending_paused;
                self.opener.pending_paused = false;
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
                self.opener.pending_seek_ms = None;
                self.opener.pending_paused = false;
                self.metrics.playing_uses_ffmpeg.store(false, Ordering::Relaxed);
                self.metrics.set_state(PlaybackState::Stopped);
                self.metrics.clear_meters();
                false
            }
        }
    }

    fn activate_next_track(
        &mut self,
        finished_id: Option<rb_core::TrackId>,
        mut opened: OpenedDecoder,
    ) {
        let prev_out_rate = self.out_rate;
        let requested_rate_switch = self.maybe_request_native_rate(opened.src_rate);
        if requested_rate_switch {
            self.wait_for_ring_drain_before_rate_switch();
            if !self.wait_for_swap_output(Some(opened.src_rate)) {
                return;
            }
        }
        if (prev_out_rate != self.out_rate || opened.src_rate != self.out_rate)
            && let Err(e) = opened.reconfigure_output_rate(self.out_rate)
        {
            warn!(
                "Failed to reconfigure next track resampler to {} Hz: {e}",
                self.out_rate
            );
        }

        let dur = opened.track.effective_duration_ms();
        let tid = opened.track.id;
        let pos_ms = opened.current_relative_ms();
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
        let due_frame = self.due_played_frame_now();
        self.current = Some(opened);
        let diag_ctx = self.diag_context(buffered);
        if let Some(ref cur) = self.current {
            self.diag
                .on_track_started(&cur.track, diag_ctx, &self.metrics);
        }
        self.metrics.duration_ms.store(dur, Ordering::Relaxed);
        let played_now = self.metrics.played_frames.load(Ordering::Acquire);
        if played_now >= due_frame || buffered == 0 {
            if let Some(fin) = finished_id {
                emit_event(&self.evt_tx, AudioEvent::TrackFinished(fin));
            }
            emit_event(&self.evt_tx, AudioEvent::TrackStarted(tid));
        } else {
            self.pending_transitions.push_back(PendingTransition {
                finished_id,
                started_id: tid,
                due_played_frames: due_frame,
            });
        }
        debug!("Transitioned playback to track {}", tid.0);
    }

    fn wait_for_ring_drain_before_rate_switch(&mut self) {
        let ch = self.out_channels.max(1);
        let deadline = Instant::now() + Duration::from_millis(900);
        while self.current_buffered_samples() >= ch * 64 && Instant::now() < deadline {
            self.flush_due_transitions();
            thread::sleep(Duration::from_millis(10));
        }
        self.flush_all_pending_transitions();
    }

    fn stop_playback(&mut self) {
        self.diag.on_track_ended("stopped", &self.metrics);
        self.current = None;
        self.next_queued = None;
        self.preloaded_next = None;
        self.pending_transitions.clear();
        self.draining_eof = None;
        self.crossfade.cancel();
        self.opener.bump_open_gen();
        self.opener.bump_preload_gen();
        self.dsp.reset();
        self.metrics.set_state(PlaybackState::Stopped);
        self.metrics.source_sample_rate.store(0, Ordering::Relaxed);
        self.metrics.source_bit_depth.store(0, Ordering::Relaxed);
        self.metrics.resampler_active.store(false, Ordering::Relaxed);
        self.metrics.playing_uses_ffmpeg.store(false, Ordering::Relaxed);
        self.metrics.ring_buffered_ms.store(0, Ordering::Relaxed);
        self.metrics
            .active_rg_linear_bits
            .store(1.0_f32.to_bits(), Ordering::Relaxed);
        self.metrics.clear_meters();
        trigger_flush(&self.metrics);
        self.metrics.reset_clock(0);
    }

    fn update_dsp_racks(&mut self, mut apply: impl FnMut(&mut DspRack)) {
        self.crossfade.update_dsp(&mut apply);
        apply(&mut self.dsp);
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
                    self.update_dsp_racks(|r| r.eq.recompute(cfg.clone()));
                }
                AudioCommand::SetParametricEq(cfg) => {
                    self.update_dsp_racks(|r| r.parametric_eq.recompute(cfg.clone()));
                }
                AudioCommand::SetCrossfeed(cfg) => {
                    self.update_dsp_racks(|r| r.crossfeed.recompute(cfg.clone()));
                }
                AudioCommand::SetSkipSilence(cfg) => {
                    self.update_dsp_racks(|r| r.skip_silence.recompute(cfg.clone()));
                }
                AudioCommand::SetDownmix(mode) => {
                    self.update_dsp_racks(|r| r.downmix.mode = mode);
                }
                AudioCommand::SetDspOrder(order) => {
                    if !order.is_empty() {
                        self.update_dsp_racks(|r| r.order = order.clone());
                    }
                }
                AudioCommand::SetLimiter(enabled) => {
                    self.update_dsp_racks(|r| r.limiter.enabled = enabled);
                }
                AudioCommand::SetDither(mode) => {
                    self.metrics.set_dither_mode(mode);
                }
                AudioCommand::SetTrackCrossfade(cfg) => {
                    self.crossfade.config = cfg;
                }
                AudioCommand::Pause => {
                    if self.current.is_some() {
                        self.metrics.set_state(PlaybackState::Paused);
                    } else if self.opener.open_in_flight {
                        self.opener.pending_paused = true;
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
                    } else if self.opener.open_in_flight {
                        self.opener.pending_paused = false;
                    }
                }
                AudioCommand::Stop => self.stop_playback(),
                AudioCommand::SeekMs(ms) => {
                    if let Some(ref mut cur) = self.current {
                        self.crossfade.cancel();
                        self.pending_transitions.clear();
                        self.draining_eof = None;
                        self.metrics.set_output_muted_gate(true);
                        trigger_flush(&self.metrics);
                        self.dsp.reset();
                        if cur.seek_relative_ms(ms) {
                            self.metrics.reset_clock(ms);
                        } else {
                            warn!("Seek to {ms} ms unsupported or failed for {}", cur.track.path.display());
                        }
                        let now = Instant::now();
                        let rapid_scrub = self
                            .last_seek_at
                            .is_some_and(|prev| now.duration_since(prev) < Duration::from_millis(350));
                        self.last_seek_at = Some(now);
                        self.scrub_active_until =
                            rapid_scrub.then(|| now + Duration::from_millis(240));
                        self.prefill_current(60);
                        self.metrics.set_output_muted_gate(false);
                    } else if self.opener.open_in_flight {
                        self.opener.pending_seek_ms = Some(ms);
                        self.metrics.reset_clock(ms);
                    }
                }
                AudioCommand::QueueNext(next) => {
                    self.next_queued = next;
                    self.preloaded_next = None;
                    self.crossfade.cancel();
                    self.opener.bump_preload_gen();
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
                    self.crossfade.cancel();
                    self.pending_transitions.clear();
                    self.draining_eof = None;
                    self.scrub_active_until = None;
                    self.last_seek_at = None;
                    self.metrics
                        .duration_ms
                        .store(track.effective_duration_ms(), Ordering::Relaxed);
                    self.metrics
                        .playing_uses_ffmpeg
                        .store(track.is_stream(), Ordering::Relaxed);
                    if !self
                        .opener
                        .request_open(track, replay_gain_linear, self.out_rate)
                    {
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

    fn drain_preload_and_stream_meta(&mut self) {
        self.opener
            .drain_preload(self.out_rate, &mut self.preloaded_next, &self.evt_tx);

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
        self.opener.maybe_spawn_preload(
            self.crossfade.is_active(),
            self.crossfade.config.duration_ms,
            self.current.as_ref(),
            &self.preloaded_next,
            &mut self.next_queued,
            self.out_rate,
        );
    }

    fn handle_current_eof(&mut self, finished_id: rb_core::TrackId) {
        if let Some((next, next_dsp)) = self.crossfade.take_finished() {
            self.dsp = next_dsp;
            self.activate_next_track(Some(finished_id), next);
            return;
        }
        let next_opened = self.preloaded_next.take().or_else(|| {
            self.next_queued.as_ref()?;
            let t0 = Instant::now();
            match open_gapless_fallback(&mut self.next_queued, self.out_rate) {
                Ok(opt) => {
                    let ms = t0.elapsed().as_millis();
                    warn!("Gapless preload miss: synchronously opened next track in {ms} ms");
                    opt
                }
                Err(e) => {
                    error!("Failed to open next gapless track: {e}");
                    emit_event(&self.evt_tx, AudioEvent::Error(e.to_string()));
                    None
                }
            }
        });
        if let Some(opened) = next_opened {
            self.activate_next_track(Some(finished_id), opened);
            return;
        }

        let ch = self.out_channels.max(1);
        let buffered = self.current_buffered_samples();
        if buffered >= ch * 32 && self.producer.is_some() {
            self.current = None;
            self.draining_eof = Some((finished_id, self.due_played_frame_now(), Instant::now()));
            return;
        }

        self.finalize_eof(finished_id);
    }

    fn finalize_eof(&mut self, finished_id: rb_core::TrackId) {
        self.draining_eof = None;
        self.flush_all_pending_transitions();
        emit_event(&self.evt_tx, AudioEvent::TrackFinished(finished_id));
        self.diag.on_track_ended("eof", &self.metrics);
        self.current = None;
        self.dsp.reset();
        self.metrics.set_state(PlaybackState::Stopped);
        self.metrics.ring_buffered_ms.store(0, Ordering::Relaxed);
        self.metrics.reset_clock(0);
        self.metrics.playing_uses_ffmpeg.store(false, Ordering::Relaxed);
        self.metrics.clear_meters();
    }

    fn run(&mut self) {
        let mut _timer_guard: Option<TimerPeriodGuard> = None;
        loop {
            let actively_playing = (self.current.is_some() || self.draining_eof.is_some())
                && self.metrics.state() == PlaybackState::Playing;
            if actively_playing && _timer_guard.is_none() {
                _timer_guard = Some(TimerPeriodGuard::acquire(1));
            } else if !actively_playing && _timer_guard.is_some() {
                _timer_guard = None;
            }

            if let Some((opened_rate, res)) = self.opener.try_recv_ready_open() {
                self.finish_pending_open(opened_rate, res);
            }
            self.flush_due_transitions();

            let first_cmd = if let Some(c) = self.pending_cmd.take() {
                Some(c)
            } else if self.current.is_some() && self.metrics.state() == PlaybackState::Playing {
                match self.cmd_rx.try_recv() {
                    Ok(c) => Some(c),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => Some(AudioCommand::Shutdown),
                }
            } else if let Some((fin_id, due_frame, started_at)) = self.draining_eof {
                if self.metrics.state() == PlaybackState::Playing && self.next_queued.is_some() {
                    self.draining_eof = None;
                    match open_gapless_fallback(&mut self.next_queued, self.out_rate) {
                        Ok(Some(opened)) => {
                            self.activate_next_track(Some(fin_id), opened);
                        }
                        Ok(None) => self.finalize_eof(fin_id),
                        Err(e) => {
                            error!("Failed to open late-queued gapless track: {e}");
                            emit_event(&self.evt_tx, AudioEvent::Error(e.to_string()));
                            self.finalize_eof(fin_id);
                        }
                    }
                    continue;
                }
                let played = self.metrics.played_frames.load(Ordering::Acquire);
                let ch = self.out_channels.max(1);
                if self.metrics.state() == PlaybackState::Playing
                    && (played >= due_frame
                        || self.current_buffered_samples() < ch * 32
                        || started_at.elapsed() >= Duration::from_millis(2000))
                {
                    self.finalize_eof(fin_id);
                    continue;
                }
                match self.cmd_rx.recv_timeout(Duration::from_millis(12)) {
                    Ok(c) => Some(c),
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => None,
                    Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                        Some(AudioCommand::Shutdown)
                    }
                }
            } else if self.opener.open_in_flight {
                select! {
                    recv(self.cmd_rx) -> msg => match msg {
                        Ok(c) => Some(c),
                        Err(_) => Some(AudioCommand::Shutdown),
                    },
                    recv(self.opener.open_rx) -> msg => {
                        match msg {
                            Ok((ogen, opened_rate, res)) if ogen == self.opener.open_gen => {
                                self.opener.open_in_flight = false;
                                self.finish_pending_open(opened_rate, res);
                            }
                            Ok(_) => {}
                            Err(e) => {
                                error!("Audio opener worker channel closed unexpectedly: {e}");
                                self.opener.open_in_flight = false;
                                self.metrics.set_state(PlaybackState::Stopped);
                                emit_event(
                                    &self.evt_tx,
                                    AudioEvent::Error(format!("Audio opener worker disconnected: {e}")),
                                );
                            }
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
                    self.diag.on_track_ended("shutdown", &self.metrics);
                    break;
                }
                continue;
            }

            if self.metrics.state() != PlaybackState::Playing {
                continue;
            }

            self.drain_preload_and_stream_meta();

            if self.current.is_none() {
                continue;
            }
            let Some(free_slots) = self.producer.as_ref().map(|p| p.slots()) else {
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
            let free = (free_slots / ch) * ch;
            let target_buffered = ((self.out_rate as usize * ch * target_ms) / 1000)
                .clamp(4096, RING_CAPACITY.saturating_sub(2048));
            let buffered = RING_CAPACITY.saturating_sub(free_slots);
            let diag_ctx = self.diag_context(buffered);
            let rem_ms = self.current.as_ref().map_or(0, |c| c.remaining_ms());
            self.diag
                .poll_rt_anomalies(&self.metrics, &self.evt_tx, diag_ctx);
            self.diag
                .record_buffer_level(&self.metrics, target_ms, rem_ms, diag_ctx);

            let headroom = ((target_buffered.saturating_sub(buffered).min(free)) / ch) * ch;
            if headroom < wake_min {
                let wait_ms = if is_scrubbing { 8 } else { 20 };
                let sleep_t0 = Instant::now();
                match self.cmd_rx.recv_timeout(Duration::from_millis(wait_ms)) {
                    Ok(c) => self.pending_cmd = Some(c),
                    Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                        self.diag.on_track_ended("disconnected", &self.metrics);
                        break;
                    }
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                        self.diag.record_wake_overshoot(
                            sleep_t0.elapsed(),
                            wait_ms,
                            diag_ctx.buffered_ms,
                        );
                    }
                }
                continue;
            }

            if let Some(ref cur) = self.current {
                self.crossfade.maybe_start(
                    cur,
                    &mut self.preloaded_next,
                    &self.dsp,
                    self.out_rate,
                );
            }

            let Some(cur) = self.current.as_mut() else {
                continue;
            };
            if cur.out_pending_pos >= cur.out_pending.len() {
                let dec_t0 = Instant::now();
                match cur.decode_more(self.out_channels, &mut self.dsp) {
                    Ok(true) => {
                        let decoded_samples = cur.out_pending.len();
                        self.diag.record_decode_duration(
                            dec_t0.elapsed(),
                            decoded_samples,
                            &self.evt_tx,
                            diag_ctx,
                        );
                    }
                    Ok(false) => {
                        let finished_id = cur.track.id;
                        self.handle_current_eof(finished_id);
                        continue;
                    }
                    Err(e) => {
                        error!("Playback decode error for {}: {e}", cur.track.path.display());
                        self.crossfade.cancel();
                        emit_event(&self.evt_tx, AudioEvent::Error(e.to_string()));
                        self.diag.on_track_ended("decode_error", &self.metrics);
                        self.current = None;
                        self.metrics.set_state(PlaybackState::Stopped);
                        self.metrics.ring_buffered_ms.store(0, Ordering::Relaxed);
                        self.metrics.clear_meters();
                        continue;
                    }
                }
            }

            let xf_t0 = Instant::now();
            let xf_outcome = if let (Some(cur), Some(producer)) =
                (self.current.as_mut(), self.producer.as_mut())
            {
                self.crossfade
                    .pump_step(cur, producer, self.out_channels, headroom, &self.evt_tx)
            } else {
                None
            };
            if let Some(outcome) = xf_outcome {
                self.diag
                    .record_crossfade_duration(xf_t0.elapsed(), diag_ctx.buffered_ms);
                match outcome {
                    CrossfadeStepOutcome::InProgress {
                        committed_samples,
                        rel_pos_ms,
                    } => {
                        if committed_samples > 0 {
                            sync_hardware_clock(
                                &self.metrics,
                                self.out_channels,
                                self.out_rate,
                                buffered + committed_samples,
                                rel_pos_ms,
                            );
                        }
                    }
                    CrossfadeStepOutcome::Completed {
                        committed_samples,
                        rel_pos_ms,
                        finished,
                    } => {
                        if committed_samples > 0 {
                            sync_hardware_clock(
                                &self.metrics,
                                self.out_channels,
                                self.out_rate,
                                buffered + committed_samples,
                                rel_pos_ms,
                            );
                        }
                        let finished_id = self.current.as_ref().map(|c| c.track.id);
                        self.dsp = finished.next_dsp;
                        self.activate_next_track(finished_id, finished.next);
                    }
                }
                continue;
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

