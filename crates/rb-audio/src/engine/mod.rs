mod commands;
mod crossfade;
mod diag;
mod opener;
mod output_bridge;

pub use crossfade::{TrackCrossfadeConfig, equal_power_gains};

use crate::decoder::OpenedDecoder;
use crate::dsp::DspRack;
use crate::emit_audio_event as emit_event;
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
use output_bridge::OutputBridge;
use rb_core::PlaybackState;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tracing::{debug, error, info, warn};

struct DecoderLoopState {
    cmd_rx: Receiver<AudioCommand>,
    out: OutputBridge,

    current: Option<OpenedDecoder>,
    next_queued: Option<(rb_core::Track, f32)>,
    preloaded_next: Option<OpenedDecoder>,
    crossfade: CrossfadeMixer,
    opener: TrackOpener,
    dsp: DspRack,
    scrub_active_until: Option<Instant>,
    last_seek_at: Option<Instant>,
    pending_cmd: Option<AudioCommand>,
    swap_seq: u64,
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
            out: OutputBridge::new(out_tx, evt_tx, metrics, producer, out_rate, out_channels),
            current: None,
            next_queued: None,
            preloaded_next: None,
            crossfade: CrossfadeMixer::default(),
            opener: TrackOpener::new(),
            dsp: DspRack::new(dsp_rate),
            scrub_active_until: None,
            last_seek_at: None,
            pending_cmd: None,
            swap_seq: 0,
            diag: PlaybackDiagTracker::default(),
        }
    }

    fn diag_context(&self, buffered_samples: usize) -> DiagContext {
        DiagContext {
            is_ffmpeg: self.current.as_ref().is_some_and(|c| c.is_ffmpeg()),
            src_rate: self.current.as_ref().map_or(0, |c| c.src_rate),
            out_rate: self.out.out_rate,
            output_mode: self.out.output_mode,
            dsp_mask: self.dsp.active_mask(),
            crossfade_active: self.crossfade.is_active(),
            scrubbing: self
                .scrub_active_until
                .is_some_and(|until| Instant::now() < until),
            buffered_ms: self.out.samples_to_ms(buffered_samples),
        }
    }

    fn prefill_current(&mut self, target_ms: usize) -> Result<(), AudioError> {
        if let Some(mut cur) = self.current.take() {
            let res = self.out.prefill_decoder(&mut cur, &mut self.dsp, target_ms);
            self.current = Some(cur);
            return res;
        }
        Ok(())
    }

    fn apply_swap_output(
        &mut self,
        new_prod: rtrb::Producer<f32>,
        new_rate: u32,
        new_ch: usize,
        mode: OutputMode,
    ) -> bool {
        if self
            .out
            .apply_swap_output(
                new_prod,
                new_rate,
                new_ch,
                mode,
                self.current.as_mut(),
                self.preloaded_next.as_mut(),
                &mut self.crossfade,
                &mut self.dsp,
            )
            .is_err()
        {
            self.stop_playback();
            return false;
        }
        self.swap_seq = self.swap_seq.wrapping_add(1);
        true
    }

    fn disable_output(&mut self) {
        self.out.producer = None;
        self.out.out_rate = 0;
        self.stop_playback();
    }

    /// Briefly waits for `SwapOutput` after requesting a WASAPI Exclusive rate switch so the
    /// initial 60 ms prefill writes directly to the new sample-rate stream without dropping samples.
    fn wait_for_swap_output(&mut self, expected_rate: Option<u32>) -> bool {
        let started = Instant::now();
        let deadline = started + Duration::from_millis(1500);
        let seq_before = self.swap_seq;
        loop {
            let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                let msg = format!(
                    "Timed out waiting 1500 ms for audio output swap to {} Hz; stopping playback",
                    expected_rate.unwrap_or(self.out.out_rate)
                );
                error!("{msg}");
                emit_event(&self.out.evt_tx, AudioEvent::Error(msg));
                self.disable_output();
                return false;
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
                            self.out.out_rate
                        );
                    }
                    if !self.apply_swap_output(producer, out_rate, out_channels, mode) {
                        return false;
                    }
                    // If UserConfig's initial exclusive stream arrived right before our PreferredRate
                    // swap completed, wait briefly for the second SwapOutput carrying the requested rate.
                    if let Some(exp) = expected_rate
                        && mode == OutputMode::WasapiExclusive
                        && out_rate != exp
                        && Instant::now() < deadline
                    {
                        match self.drain_one_swap_within(deadline) {
                            Ok(Some(AudioCommand::SwapOutput {
                                producer: p2,
                                out_rate: r2,
                                out_channels: c2,
                                mode: m2,
                            })) => {
                                if !self.apply_swap_output(p2, r2, c2, m2) {
                                    return false;
                                }
                            }
                            Ok(_) => {}
                            Err(()) => return false,
                        }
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
                    // `handle_commands` coalesces queued commands via `try_iter()` and may consume
                    // the expected `SwapOutput` directly if another command sat ahead of it.
                    if self.swap_seq != seq_before
                        && expected_rate.is_none_or(|exp| self.out.out_rate == exp)
                    {
                        return true;
                    }
                }
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                    let msg = format!(
                        "Timed out waiting 1500 ms for audio output swap to {} Hz; stopping playback",
                        expected_rate.unwrap_or(self.out.out_rate)
                    );
                    error!("{msg}");
                    emit_event(&self.out.evt_tx, AudioEvent::Error(msg));
                    self.disable_output();
                    return false;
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
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                    warn!("Audio command channel closed while waiting for second SwapOutput");
                    return Err(());
                }
            }
        }
        Ok(None)
    }

    fn finish_pending_open(&mut self, opened_rate: u32, res: Result<OpenedDecoder, AudioError>) -> bool {
        match res {
            Ok(mut opened) => {
                if self.out.maybe_request_native_rate(opened.src_rate)
                    && !self.wait_for_swap_output(Some(opened.src_rate))
                {
                    return false;
                }
                if let Some(ms) = self.opener.pending_seek_ms.take()
                    && ms > 0
                    && !opened.seek_relative_ms(ms)
                {
                    let msg = format!(
                        "Failed initial seek to {ms} ms for {}",
                        opened.track.path.display()
                    );
                    error!("{msg}");
                    emit_event(&self.out.evt_tx, AudioEvent::Error(msg));
                    self.current = None;
                    self.opener.pending_paused = false;
                    self.out.metrics.playing_uses_ffmpeg.store(false, Ordering::Relaxed);
                    self.out.metrics.set_state(PlaybackState::Stopped);
                    self.out.metrics.clear_meters();
                    return false;
                }
                if opened_rate != self.out.out_rate
                    && let Err(e) = opened.reconfigure_output_rate(self.out.out_rate)
                {
                    error!(
                        "Failed to reconfigure newly opened resampler to {} Hz: {e}",
                        self.out.out_rate
                    );
                    emit_event(
                        &self.out.evt_tx,
                        AudioEvent::Error(format!("Audio resampler error: {e}")),
                    );
                    self.current = None;
                    self.opener.pending_paused = false;
                    self.out.metrics.playing_uses_ffmpeg.store(false, Ordering::Relaxed);
                    self.out.metrics.set_state(PlaybackState::Stopped);
                    self.out.metrics.clear_meters();
                    return false;
                }

                let tid = opened.track.id;
                let start_ms = opened.current_relative_ms();
                self.out.publish_track_metrics(&opened);
                self.out.metrics.reset_clock(start_ms);
                self.current = Some(opened);
                if let Err(e) = self.prefill_current(60) {
                    error!("Failed to prefill opened track: {e}");
                    emit_event(&self.out.evt_tx, AudioEvent::Error(e.to_string()));
                    self.stop_playback();
                    return false;
                }
                let buffered = self.out.current_buffered_samples();
                let diag_ctx = self.diag_context(buffered);
                if let Some(ref cur) = self.current {
                    self.diag
                        .on_track_started(&cur.track, diag_ctx, &self.out.metrics);
                }
                let paused = self.opener.pending_paused;
                self.opener.pending_paused = false;
                self.out.metrics.set_state(if paused {
                    PlaybackState::Paused
                } else {
                    PlaybackState::Playing
                });
                emit_event(&self.out.evt_tx, AudioEvent::TrackStarted(tid));
                true
            }
            Err(e) => {
                error!("Failed to open track: {e}");
                emit_event(&self.out.evt_tx, AudioEvent::Error(e.to_string()));
                self.current = None;
                self.opener.pending_seek_ms = None;
                self.opener.pending_paused = false;
                self.out.metrics.playing_uses_ffmpeg.store(false, Ordering::Relaxed);
                self.out.metrics.set_state(PlaybackState::Stopped);
                self.out.metrics.clear_meters();
                false
            }
        }
    }

    fn activate_next_track(
        &mut self,
        finished_id: Option<rb_core::TrackId>,
        mut opened: OpenedDecoder,
    ) {
        let prev_out_rate = self.out.out_rate;
        let requested_rate_switch = self.out.maybe_request_native_rate(opened.src_rate);
        if requested_rate_switch {
            self.out.wait_for_ring_drain_before_rate_switch();
            if !self.wait_for_swap_output(Some(opened.src_rate)) {
                return;
            }
        }
        if (prev_out_rate != self.out.out_rate || opened.src_rate != self.out.out_rate)
            && let Err(e) = opened.reconfigure_output_rate(self.out.out_rate)
        {
            error!(
                "Failed to reconfigure next track resampler to {} Hz: {e}",
                self.out.out_rate
            );
            emit_event(
                &self.out.evt_tx,
                AudioEvent::Error(format!("Audio resampler error: {e}")),
            );
            if let Some(fin) = finished_id {
                emit_event(&self.out.evt_tx, AudioEvent::TrackFinished(fin));
            }
            self.current = None;
            self.dsp.reset();
            self.out.clear_metrics_on_stop(false);
            return;
        }

        let tid = opened.track.id;
        let pos_ms = opened.current_relative_ms();
        let buffered = self.out.current_buffered_samples();
        self.out.publish_track_metrics(&opened);
        self.out
            .record_gapless_transition(finished_id, tid, pos_ms, buffered);
        self.current = Some(opened);
        let diag_ctx = self.diag_context(buffered);
        if let Some(ref cur) = self.current {
            self.diag
                .on_track_started(&cur.track, diag_ctx, &self.out.metrics);
        }
        debug!("Transitioned playback to track {}", tid.0);
    }

    fn stop_playback(&mut self) {
        self.diag.on_track_ended("stopped", &self.out.metrics);
        self.current = None;
        self.next_queued = None;
        self.preloaded_next = None;
        self.crossfade.cancel();
        self.opener.bump_open_gen();
        self.opener.bump_preload_gen();
        self.dsp.reset();
        self.out.clear_metrics_on_stop(true);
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
                    self.out.output_mode = mode;
                    self.out.last_negotiated_rate = None;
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
                    self.out
                        .metrics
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
                    self.out.metrics.set_dither_mode(mode);
                }
                AudioCommand::SetTrackCrossfade(cfg) => {
                    self.crossfade.config = cfg;
                }
                AudioCommand::Pause => {
                    if self.current.is_some() {
                        self.out.metrics.set_state(PlaybackState::Paused);
                    } else if self.opener.open_in_flight {
                        self.opener.pending_paused = true;
                        self.out.metrics.set_state(PlaybackState::Paused);
                    }
                }
                AudioCommand::Resume => {
                    if !self.out.has_active_output() {
                        error!("Cannot resume playback: no active audio output device");
                        emit_event(
                            &self.out.evt_tx,
                            AudioEvent::Error("Playback aborted: no audio output device active".into()),
                        );
                        self.stop_playback();
                    } else if self.current.is_some() {
                        self.out.metrics.set_state(PlaybackState::Playing);
                    } else if self.opener.open_in_flight {
                        self.opener.pending_paused = false;
                    }
                }
                AudioCommand::Stop => self.stop_playback(),
                AudioCommand::SeekMs(ms) => {
                    if let Some(ref mut cur) = self.current {
                        self.crossfade.cancel();
                        self.out.clear_pending_transitions();
                        self.out.metrics.set_output_muted_gate(true);
                        self.out.trigger_flush();
                        self.dsp.reset();
                        if cur.seek_relative_ms(ms) {
                            self.out.metrics.reset_clock(ms);
                        } else {
                            let msg = format!(
                                "Seek to {ms} ms failed for {}",
                                cur.track.path.display()
                            );
                            error!("{msg}");
                            emit_event(&self.out.evt_tx, AudioEvent::Error(msg));
                            self.stop_playback();
                            self.out.metrics.set_output_muted_gate(false);
                            continue;
                        }
                        let now = Instant::now();
                        let rapid_scrub = self
                            .last_seek_at
                            .is_some_and(|prev| now.duration_since(prev) < Duration::from_millis(350));
                        self.last_seek_at = Some(now);
                        self.scrub_active_until =
                            rapid_scrub.then(|| now + Duration::from_millis(240));
                        if let Err(e) = self.prefill_current(60) {
                            error!("Decode error during seek prefill: {e}");
                            emit_event(&self.out.evt_tx, AudioEvent::Error(e.to_string()));
                            self.stop_playback();
                            self.out.metrics.set_output_muted_gate(false);
                            continue;
                        }
                        self.out.metrics.set_output_muted_gate(false);
                    } else if self.opener.open_in_flight {
                        self.opener.pending_seek_ms = Some(ms);
                        self.out.metrics.reset_clock(ms);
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
                    if !self.out.has_active_output() {
                        info!("No active audio output device; attempting reopen before starting playback");
                        if let Err(e) = self.out.out_tx.send(OutputRequest::Reopen) {
                            error!("Failed to send OutputRequest::Reopen: {e}");
                        } else {
                            let _ = self.wait_for_swap_output(None);
                        }
                        if !self.out.has_active_output() {
                            error!("Cannot start playback: no active audio output device");
                            emit_event(
                                &self.out.evt_tx,
                                AudioEvent::Error(
                                    "Playback aborted: no audio output device active".into(),
                                ),
                            );
                            self.stop_playback();
                            continue;
                        }
                    }
                    self.out.metrics.set_output_muted_gate(true);
                    self.out.trigger_flush();
                    self.out.metrics.reset_clock(0);
                    self.current = None;
                    self.dsp.reset();
                    self.preloaded_next = None;
                    self.crossfade.cancel();
                    self.out.clear_pending_transitions();
                    self.scrub_active_until = None;
                    self.last_seek_at = None;
                    self.out
                        .metrics
                        .duration_ms
                        .store(track.effective_duration_ms(), Ordering::Relaxed);
                    self.out
                        .metrics
                        .playing_uses_ffmpeg
                        .store(track.is_stream(), Ordering::Relaxed);
                    if !self
                        .opener
                        .request_open(track, replay_gain_linear, self.out.out_rate)
                    {
                        self.out.metrics.set_state(PlaybackState::Stopped);
                        emit_event(
                            &self.out.evt_tx,
                            AudioEvent::Error("Audio opener worker unavailable".into()),
                        );
                    }
                }
            }
        }
        self.out
            .metrics
            .active_dsp_mask
            .store(self.dsp.active_mask(), Ordering::Relaxed);
        should_exit
    }

    fn drain_preload_and_stream_meta(&mut self) {
        self.opener.drain_preload(
            self.out.out_rate,
            &mut self.preloaded_next,
            &self.out.evt_tx,
        );

        if let Some(ref mut cur) = self.current
            && let Some(title) = cur.poll_stream_title()
        {
            emit_event(
                &self.out.evt_tx,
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
            self.out.out_rate,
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
            match open_gapless_fallback(&mut self.next_queued, self.out.out_rate) {
                Ok(opt) => {
                    let ms = t0.elapsed().as_millis();
                    warn!("Gapless preload miss: synchronously opened next track in {ms} ms");
                    opt
                }
                Err(e) => {
                    error!("Failed to open next gapless track: {e}");
                    emit_event(&self.out.evt_tx, AudioEvent::Error(e.to_string()));
                    None
                }
            }
        });
        if let Some(opened) = next_opened {
            self.activate_next_track(Some(finished_id), opened);
            return;
        }

        if self.out.start_draining_eof(finished_id) {
            self.current = None;
            return;
        }

        self.finalize_eof(finished_id);
    }

    fn finalize_eof(&mut self, finished_id: rb_core::TrackId) {
        self.out.draining_eof = None;
        self.out.flush_all_pending_transitions();
        emit_event(&self.out.evt_tx, AudioEvent::TrackFinished(finished_id));
        self.diag.on_track_ended("eof", &self.out.metrics);
        self.current = None;
        self.dsp.reset();
        self.out.clear_metrics_on_stop(false);
    }

    fn run(&mut self) {
        let mut _timer_guard: Option<TimerPeriodGuard> = None;
        loop {
            let actively_playing = (self.current.is_some() || self.out.draining_eof.is_some())
                && self.out.metrics.state() == PlaybackState::Playing;
            if actively_playing && _timer_guard.is_none() {
                _timer_guard = Some(TimerPeriodGuard::acquire(1));
            } else if !actively_playing && _timer_guard.is_some() {
                _timer_guard = None;
            }

            if let Some((opened_rate, res)) = self.opener.try_recv_ready_open() {
                self.finish_pending_open(opened_rate, res);
            }
            self.out.flush_due_transitions();

            let first_cmd = if let Some(c) = self.pending_cmd.take() {
                Some(c)
            } else if self.current.is_some() && self.out.metrics.state() == PlaybackState::Playing {
                match self.cmd_rx.try_recv() {
                    Ok(c) => Some(c),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => Some(AudioCommand::Shutdown),
                }
            } else if let Some((fin_id, due_frame, started_at)) = self.out.draining_eof {
                self.opener.drain_preload(
                    self.out.out_rate,
                    &mut self.preloaded_next,
                    &self.out.evt_tx,
                );
                if self.out.metrics.state() == PlaybackState::Playing
                    && (self.preloaded_next.is_some() || self.next_queued.is_some())
                {
                    self.out.draining_eof = None;
                    let next_opened = self.preloaded_next.take().or_else(|| {
                        match open_gapless_fallback(&mut self.next_queued, self.out.out_rate) {
                            Ok(opt) => opt,
                            Err(e) => {
                                error!("Failed to open late-queued gapless track: {e}");
                                emit_event(&self.out.evt_tx, AudioEvent::Error(e.to_string()));
                                None
                            }
                        }
                    });
                    if let Some(opened) = next_opened {
                        self.activate_next_track(Some(fin_id), opened);
                    } else {
                        self.finalize_eof(fin_id);
                    }
                    continue;
                }
                if self.out.metrics.state() == PlaybackState::Playing
                    && self.out.should_finalize_drain(due_frame, started_at)
                {
                    let buffered = self.out.current_buffered_samples();
                    let diag_ctx = self.diag_context(buffered);
                    self.diag
                        .poll_rt_anomalies(&self.out.metrics, &self.out.evt_tx, diag_ctx);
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
                                self.out.metrics.set_state(PlaybackState::Stopped);
                                emit_event(
                                    &self.out.evt_tx,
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
                    self.diag.on_track_ended("shutdown", &self.out.metrics);
                    break;
                }
                continue;
            }

            if self.out.metrics.state() != PlaybackState::Playing {
                continue;
            }

            self.drain_preload_and_stream_meta();

            if self.current.is_none() {
                continue;
            }
            let Some(free_slots) = self.out.producer.as_ref().map(|p| p.slots()) else {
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
            let ch = self.out.out_channels.max(1);
            let free = (free_slots / ch) * ch;
            let target_buffered = ((self.out.out_rate as usize * ch * target_ms) / 1000)
                .clamp(4096, RING_CAPACITY.saturating_sub(2048));
            let buffered = RING_CAPACITY.saturating_sub(free_slots);
            let diag_ctx = self.diag_context(buffered);
            let rem_ms = self.current.as_ref().map_or(0, |c| c.remaining_ms());
            self.diag
                .poll_rt_anomalies(&self.out.metrics, &self.out.evt_tx, diag_ctx);
            self.diag
                .record_buffer_level(&self.out.metrics, target_ms, rem_ms, diag_ctx);

            let headroom = ((target_buffered.saturating_sub(buffered).min(free)) / ch) * ch;
            if headroom < wake_min {
                let wait_ms = if is_scrubbing { 8 } else { 20 };
                let sleep_t0 = Instant::now();
                match self.cmd_rx.recv_timeout(Duration::from_millis(wait_ms)) {
                    Ok(c) => self.pending_cmd = Some(c),
                    Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                        self.diag.on_track_ended("disconnected", &self.out.metrics);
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
                    self.out.out_rate,
                );
            }

            let Some(cur) = self.current.as_mut() else {
                continue;
            };
            if cur.out_pending_pos >= cur.out_pending.len() {
                let dec_t0 = Instant::now();
                match cur.decode_more(self.out.out_channels, &mut self.dsp) {
                    Ok(true) => {
                        let decoded_samples = cur.out_pending.len();
                        self.diag.record_decode_duration(
                            dec_t0.elapsed(),
                            decoded_samples,
                            &self.out.evt_tx,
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
                        emit_event(&self.out.evt_tx, AudioEvent::Error(e.to_string()));
                        self.diag.on_track_ended("decode_error", &self.out.metrics);
                        self.current = None;
                        self.out.metrics.set_state(PlaybackState::Stopped);
                        self.out.metrics.ring_buffered_ms.store(0, Ordering::Relaxed);
                        self.out.metrics.clear_meters();
                        continue;
                    }
                }
            }

            let xf_t0 = Instant::now();
            let xf_outcome = if let (Some(cur), Some(producer)) =
                (self.current.as_mut(), self.out.producer.as_mut())
            {
                self.crossfade.pump_step(
                    cur,
                    producer,
                    self.out.out_channels,
                    headroom,
                    &self.out.evt_tx,
                )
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
                            self.out
                                .sync_hardware_clock(buffered + committed_samples, rel_pos_ms);
                        }
                    }
                    CrossfadeStepOutcome::Completed {
                        committed_samples,
                        rel_pos_ms,
                        finished,
                    } => {
                        if committed_samples > 0 {
                            self.out
                                .sync_hardware_clock(buffered + committed_samples, rel_pos_ms);
                        }
                        let finished_id = self.current.as_ref().map(|c| c.track.id);
                        self.dsp = finished.next_dsp;
                        self.activate_next_track(finished_id, finished.next);
                    }
                }
                continue;
            }

            if let Some(cur) = self.current.as_mut() {
                self.out.write_decoder_pending(cur, buffered, headroom);
            }
        }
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
