use super::crossfade::CrossfadeMixer;
use crate::decoder::OpenedDecoder;
use crate::dsp::DspRack;
use crate::emit_audio_event as emit_event;
use crate::{AudioEvent, OutputMode, OutputRequest, RING_CAPACITY, SharedPlaybackMetrics};
use crossbeam_channel::Sender;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};
use tracing::{debug, error, warn};

pub(super) struct PendingTransition {
    pub(super) finished_id: Option<rb_core::TrackId>,
    pub(super) started_id: rb_core::TrackId,
    pub(super) due_played_frames: u64,
}

/// Owns the lock-free output ring producer, hardware clock synchronization, sample-rate
/// negotiation state, and sample-accurate track transition event scheduling.
pub(super) struct OutputBridge {
    pub(super) out_tx: Sender<OutputRequest>,
    pub(super) evt_tx: Sender<AudioEvent>,
    pub(super) metrics: Arc<SharedPlaybackMetrics>,
    pub(super) producer: Option<rtrb::Producer<f32>>,
    pub(super) out_rate: u32,
    pub(super) out_channels: usize,
    pub(super) output_mode: OutputMode,
    pub(super) last_negotiated_rate: Option<u32>,
    pub(super) pending_transitions: VecDeque<PendingTransition>,
    pub(super) draining_eof: Option<(rb_core::TrackId, u64, Instant)>,
}

impl OutputBridge {
    pub(super) fn new(
        out_tx: Sender<OutputRequest>,
        evt_tx: Sender<AudioEvent>,
        metrics: Arc<SharedPlaybackMetrics>,
        producer: Option<rtrb::Producer<f32>>,
        out_rate: u32,
        out_channels: usize,
    ) -> Self {
        Self {
            out_tx,
            evt_tx,
            metrics,
            producer,
            out_rate,
            out_channels,
            output_mode: OutputMode::Shared,
            last_negotiated_rate: None,
            pending_transitions: VecDeque::new(),
            draining_eof: None,
        }
    }

    pub(super) fn has_active_output(&self) -> bool {
        self.producer.is_some() && self.out_rate != 0
    }

    pub(super) fn current_buffered_samples(&self) -> usize {
        self.producer
            .as_ref()
            .map(|p| RING_CAPACITY.saturating_sub(p.slots()))
            .unwrap_or(0)
    }

    pub(super) fn samples_to_ms(&self, samples: usize) -> u64 {
        let ch = self.out_channels.max(1) as u64;
        (samples as u64 * 1000) / (self.out_rate as u64 * ch).max(1)
    }

    pub(super) fn due_played_frame_now(&self) -> u64 {
        let ch = self.out_channels.max(1);
        let buffered_frames = (self.current_buffered_samples() / ch) as u64;
        self.metrics
            .played_frames
            .load(Ordering::Acquire)
            .saturating_add(buffered_frames)
    }

    pub(super) fn flush_due_transitions(&mut self) {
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

    pub(super) fn flush_all_pending_transitions(&mut self) {
        while let Some(tr) = self.pending_transitions.pop_front() {
            if let Some(fin) = tr.finished_id {
                emit_event(&self.evt_tx, AudioEvent::TrackFinished(fin));
            }
            emit_event(&self.evt_tx, AudioEvent::TrackStarted(tr.started_id));
        }
    }

    pub(super) fn clear_pending_transitions(&mut self) {
        self.pending_transitions.clear();
        self.draining_eof = None;
    }

    pub(super) fn trigger_flush(&self) {
        let t0 = Instant::now();
        let next = self.metrics.flush_req.fetch_add(1, Ordering::AcqRel) + 1;
        let deadline = t0 + Duration::from_millis(45);
        while self.metrics.flush_ack.load(Ordering::Acquire) < next {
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

    pub(super) fn sync_hardware_clock(&self, new_buffered: usize, rel_pos_ms: u64) {
        let buffered_ms = self.samples_to_ms(new_buffered);
        let dac_pos_ms = rel_pos_ms.saturating_sub(buffered_ms);
        let clock_pos_ms = self.metrics.position_ms();
        if dac_pos_ms > 0 && dac_pos_ms.abs_diff(clock_pos_ms) > 45 {
            let played_ms = self.metrics.played_ms(self.out_rate);
            let new_offset = (dac_pos_ms as i64) - (played_ms as i64);
            self.metrics
                .clock_offset_ms
                .store(new_offset, Ordering::Release);
        }
    }

    pub(super) fn publish_track_metrics(&self, opened: &OpenedDecoder) {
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
        self.metrics
            .duration_ms
            .store(opened.track.effective_duration_ms(), Ordering::Relaxed);
    }

    pub(super) fn maybe_request_native_rate(&mut self, src_rate: u32) -> bool {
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

    pub(super) fn wait_for_ring_drain_before_rate_switch(&mut self) {
        let ch = self.out_channels.max(1);
        let deadline = Instant::now() + Duration::from_millis(900);
        while self.current_buffered_samples() >= ch * 64 && Instant::now() < deadline {
            self.flush_due_transitions();
            thread::sleep(Duration::from_millis(10));
        }
        self.flush_all_pending_transitions();
    }

    pub(super) fn prefill_decoder(
        &mut self,
        cur: &mut OpenedDecoder,
        dsp: &mut DspRack,
        target_ms: usize,
    ) {
        let Some(ref mut producer) = self.producer else {
            return;
        };
        let ch = self.out_channels.max(1);
        let target_frames = (self.out_rate as usize * target_ms) / 1000;
        let avail_frames = producer.slots() / ch;
        let cap = target_frames.min(avail_frames) * ch;
        let mut prefilled = 0_usize;
        while prefilled < cap {
            if cur.out_pending_pos >= cur.out_pending.len() {
                match cur.decode_more(ch, dsp) {
                    Ok(true) => {}
                    Ok(false) => break,
                    Err(e) => {
                        warn!(
                            "Decode error during prefill for {}: {e}",
                            cur.track.path.display()
                        );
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
    }

    pub(super) fn write_decoder_pending(
        &mut self,
        cur: &mut OpenedDecoder,
        buffered: usize,
        headroom: usize,
    ) {
        let ch = self.out_channels.max(1);
        let max_step = 4096 * ch;
        let remaining = &cur.out_pending[cur.out_pending_pos..];
        let to_write = ((remaining.len().min(headroom).min(max_step)) / ch) * ch;
        let mut wrote = false;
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
            wrote = true;
        }
        if wrote {
            self.sync_hardware_clock(buffered + to_write, cur.current_relative_ms());
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply_swap_output(
        &mut self,
        new_prod: rtrb::Producer<f32>,
        new_rate: u32,
        new_ch: usize,
        mode: OutputMode,
        current: Option<&mut OpenedDecoder>,
        preloaded_next: Option<&mut OpenedDecoder>,
        crossfade: &mut CrossfadeMixer,
        dsp: &mut DspRack,
    ) {
        let cur_pos = self.metrics.position_ms();
        self.output_mode = mode;
        self.producer = Some(new_prod);
        self.out_rate = new_rate;
        self.out_channels = new_ch;
        dsp.set_sample_rate(self.out_rate);
        if let Some(cur) = current {
            self.metrics.reset_clock(cur_pos);
            match cur.reconfigure_output_rate(self.out_rate) {
                Ok(()) => {
                    self.metrics
                        .resampler_active
                        .store(cur.src_rate != self.out_rate, Ordering::Relaxed);
                }
                Err(e) => {
                    error!("Failed to reconfigure current resampler to {new_rate} Hz: {e}");
                    emit_event(
                        &self.evt_tx,
                        AudioEvent::Error(format!("Audio resampler failed after output swap: {e}")),
                    );
                }
            }
        }
        if let Some(nxt) = preloaded_next
            && let Err(e) = nxt.reconfigure_output_rate(self.out_rate)
        {
            warn!("Failed to reconfigure preloaded resampler to {new_rate} Hz: {e}");
            emit_event(
                &self.evt_tx,
                AudioEvent::Error(format!("Preloaded track resampler failed: {e}")),
            );
        }
        crossfade.reconfigure_output_rate(self.out_rate, &self.evt_tx);
        let now_due = self.due_played_frame_now();
        for tr in &mut self.pending_transitions {
            tr.due_played_frames = tr.due_played_frames.min(now_due);
        }
        self.flush_due_transitions();
    }

    pub(super) fn record_gapless_transition(
        &mut self,
        finished_id: Option<rb_core::TrackId>,
        tid: rb_core::TrackId,
        pos_ms: u64,
        buffered: usize,
    ) {
        let buffered_ms = self.samples_to_ms(buffered);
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
        let due_frame = self.due_played_frame_now();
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
    }

    pub(super) fn start_draining_eof(&mut self, finished_id: rb_core::TrackId) -> bool {
        let ch = self.out_channels.max(1);
        let buffered = self.current_buffered_samples();
        if buffered >= ch * 32 && self.producer.is_some() {
            self.draining_eof = Some((finished_id, self.due_played_frame_now(), Instant::now()));
            true
        } else {
            false
        }
    }

    pub(super) fn should_finalize_drain(&self, due_frame: u64, started_at: Instant) -> bool {
        let played = self.metrics.played_frames.load(Ordering::Acquire);
        let ch = self.out_channels.max(1);
        played >= due_frame
            || self.current_buffered_samples() < ch * 32
            || started_at.elapsed() >= Duration::from_millis(2000)
    }

    pub(super) fn clear_metrics_on_stop(&mut self, flush_ring: bool) {
        self.pending_transitions.clear();
        self.draining_eof = None;
        self.metrics.set_state(rb_core::PlaybackState::Stopped);
        self.metrics.source_sample_rate.store(0, Ordering::Relaxed);
        self.metrics.source_bit_depth.store(0, Ordering::Relaxed);
        self.metrics.resampler_active.store(false, Ordering::Relaxed);
        self.metrics.playing_uses_ffmpeg.store(false, Ordering::Relaxed);
        self.metrics.ring_buffered_ms.store(0, Ordering::Relaxed);
        self.metrics
            .active_rg_linear_bits
            .store(1.0_f32.to_bits(), Ordering::Relaxed);
        self.metrics.clear_meters();
        if flush_ring {
            self.trigger_flush();
        }
        self.metrics.reset_clock(0);
    }
}
