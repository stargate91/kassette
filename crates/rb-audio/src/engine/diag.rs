use crate::{AudioEvent, OutputMode, SharedPlaybackMetrics, emit_audio_event};
use crossbeam_channel::Sender;
use rb_core::Track;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tracing::{debug, info, warn};

#[derive(Clone, Copy)]
pub(crate) struct DiagContext {
    pub(crate) is_ffmpeg: bool,
    pub(crate) src_rate: u32,
    pub(crate) out_rate: u32,
    pub(crate) output_mode: OutputMode,
    pub(crate) dsp_mask: u32,
    pub(crate) crossfade_active: bool,
    pub(crate) scrubbing: bool,
    pub(crate) buffered_ms: u64,
}

pub(crate) struct PlaybackDiagTracker {
    prev_underruns: u64,
    prev_cb_jitters: u64,
    prev_slow_cbs: u64,
    prev_wasapi_timeouts: u64,
    prev_wasapi_slow_writes: u64,

    track_started_at: Option<Instant>,
    track_label: String,
    min_buffered_ms: u64,
    max_decode_ms: u64,
    max_crossfade_ms: u64,
    max_wake_overshoot_ms: u64,
    track_underruns: u64,
    track_cb_jitters: u64,
    track_slow_cbs: u64,
    track_wasapi_timeouts: u64,
    track_wasapi_slow_writes: u64,

    last_low_buf_warn_at: Option<Instant>,
    last_ui_diag_at: Option<Instant>,
}

impl Default for PlaybackDiagTracker {
    fn default() -> Self {
        Self {
            prev_underruns: 0,
            prev_cb_jitters: 0,
            prev_slow_cbs: 0,
            prev_wasapi_timeouts: 0,
            prev_wasapi_slow_writes: 0,
            track_started_at: None,
            track_label: String::new(),
            min_buffered_ms: u64::MAX,
            max_decode_ms: 0,
            max_crossfade_ms: 0,
            max_wake_overshoot_ms: 0,
            track_underruns: 0,
            track_cb_jitters: 0,
            track_slow_cbs: 0,
            track_wasapi_timeouts: 0,
            track_wasapi_slow_writes: 0,
            last_low_buf_warn_at: None,
            last_ui_diag_at: None,
        }
    }
}

impl PlaybackDiagTracker {
    pub(crate) fn on_track_started(
        &mut self,
        track: &Track,
        ctx: DiagContext,
        metrics: &SharedPlaybackMetrics,
    ) {
        if self.track_started_at.is_some() {
            self.on_track_ended("replaced", metrics);
        }
        // Sync baseline counters so stale pre-start events do not attribute to the new track.
        self.prev_underruns = metrics.underrun_count.load(Ordering::Relaxed);
        self.prev_cb_jitters = metrics.callback_jitter_count.load(Ordering::Relaxed);
        self.prev_slow_cbs = metrics.slow_callback_count.load(Ordering::Relaxed);
        self.prev_wasapi_timeouts = metrics.wasapi_wait_timeout_count.load(Ordering::Relaxed);
        self.prev_wasapi_slow_writes = metrics.wasapi_slow_write_count.load(Ordering::Relaxed);

        self.track_started_at = Some(Instant::now());
        self.track_label = format_track_label(track);
        self.min_buffered_ms = u64::MAX;
        self.max_decode_ms = 0;
        self.max_crossfade_ms = 0;
        self.max_wake_overshoot_ms = 0;
        self.track_underruns = 0;
        self.track_cb_jitters = 0;
        self.track_slow_cbs = 0;
        self.track_wasapi_timeouts = 0;
        self.track_wasapi_slow_writes = 0;
        self.last_low_buf_warn_at = None;

        metrics
            .ring_buffered_ms
            .store(ctx.buffered_ms.min(u32::MAX as u64) as u32, Ordering::Relaxed);

        info!(
            "Playback started: {} | backend={} | rate={}->{} Hz | mode={:?} | dsp=0x{:x} | prefill={} ms",
            self.track_label,
            backend_name(ctx.is_ffmpeg),
            ctx.src_rate,
            ctx.out_rate,
            ctx.output_mode,
            ctx.dsp_mask,
            ctx.buffered_ms
        );
    }

    pub(crate) fn on_track_ended(&mut self, reason: &str, metrics: &SharedPlaybackMetrics) {
        let Some(started_at) = self.track_started_at.take() else {
            return;
        };
        let elapsed_s = started_at.elapsed().as_secs_f32();
        let min_buf = if self.min_buffered_ms == u64::MAX {
            0
        } else {
            self.min_buffered_ms
        };
        let max_cb_gap_ms = metrics.max_callback_gap_us.load(Ordering::Relaxed) as f32 / 1000.0;
        let max_cb_exec_ms = metrics.max_callback_exec_us.load(Ordering::Relaxed) as f32 / 1000.0;
        let has_anomalies = self.track_underruns > 0
            || self.track_cb_jitters > 0
            || self.track_slow_cbs > 0
            || self.track_wasapi_timeouts > 0
            || self.track_wasapi_slow_writes > 0
            || self.max_decode_ms >= 30
            || self.max_wake_overshoot_ms >= 30;

        if has_anomalies {
            info!(
                "Playback health summary ({reason}) for {}: elapsed={:.1}s | min_buf={} ms | max_decode={} ms | max_xfade={} ms | max_wake_delay={} ms | underruns={} | cb_jitters={} | slow_cbs={} | wasapi_timeouts={} | wasapi_slow_writes={} | session_max_cb_gap={:.1} ms | session_max_cb_exec={:.2} ms",
                self.track_label,
                elapsed_s,
                min_buf,
                self.max_decode_ms,
                self.max_crossfade_ms,
                self.max_wake_overshoot_ms,
                self.track_underruns,
                self.track_cb_jitters,
                self.track_slow_cbs,
                self.track_wasapi_timeouts,
                self.track_wasapi_slow_writes,
                max_cb_gap_ms,
                max_cb_exec_ms,
            );
        } else {
            debug!(
                "Playback health summary ({reason}) for {}: elapsed={:.1}s | min_buf={} ms | max_decode={} ms | session_max_cb_gap={:.1} ms | 0 anomalies",
                self.track_label, elapsed_s, min_buf, self.max_decode_ms, max_cb_gap_ms
            );
        }
    }

    pub(crate) fn poll_rt_anomalies(
        &mut self,
        metrics: &SharedPlaybackMetrics,
        evt_tx: &Sender<AudioEvent>,
        ctx: DiagContext,
    ) {
        let underruns = metrics.underrun_count.load(Ordering::Relaxed);
        if underruns > self.prev_underruns {
            let delta = underruns - self.prev_underruns;
            self.prev_underruns = underruns;
            self.track_underruns += delta;
            let missing_f = metrics.last_underrun_missing_frames.load(Ordering::Relaxed);
            let avail_f = metrics.last_underrun_avail_frames.load(Ordering::Relaxed);
            let needed_f = metrics.last_underrun_needed_frames.load(Ordering::Relaxed);
            let msg = format!(
                "Underrun (+{delta}, total={underruns}): missing={missing_f} frames (avail={avail_f}/{needed_f}), ring_buf={} ms, backend={}, rate={}->{} Hz, mode={:?}, xfade={}, scrub={}, track={}",
                ctx.buffered_ms,
                backend_name(ctx.is_ffmpeg),
                ctx.src_rate,
                ctx.out_rate,
                ctx.output_mode,
                ctx.crossfade_active,
                ctx.scrubbing,
                self.track_label
            );
            warn!("PLAYBACK {msg}");
            self.emit_ui_diag(evt_tx, msg);
        }

        let cb_jitters = metrics.callback_jitter_count.load(Ordering::Relaxed);
        if cb_jitters > self.prev_cb_jitters {
            let delta = cb_jitters - self.prev_cb_jitters;
            self.prev_cb_jitters = cb_jitters;
            self.track_cb_jitters += delta;
            let gap_ms = metrics.last_callback_gap_us.load(Ordering::Relaxed) as f32 / 1000.0;
            let exp_ms = metrics.last_callback_expected_us.load(Ordering::Relaxed) as f32 / 1000.0;
            let msg = format!(
                "Audio callback jitter (+{delta}, total={cb_jitters}): gap={gap_ms:.1} ms (expected {exp_ms:.1} ms), ring_buf={} ms, mode={:?}, rate={} Hz, track={}",
                ctx.buffered_ms, ctx.output_mode, ctx.out_rate, self.track_label
            );
            warn!("PLAYBACK {msg}");
            self.emit_ui_diag(evt_tx, msg);
        }

        let slow_cbs = metrics.slow_callback_count.load(Ordering::Relaxed);
        if slow_cbs > self.prev_slow_cbs {
            let delta = slow_cbs - self.prev_slow_cbs;
            self.prev_slow_cbs = slow_cbs;
            self.track_slow_cbs += delta;
            let exec_ms = metrics.last_callback_exec_us.load(Ordering::Relaxed) as f32 / 1000.0;
            warn!(
                "PLAYBACK Slow audio callback (+{delta}, total={slow_cbs}): exec={exec_ms:.2} ms, ring_buf={} ms, mode={:?}, rate={} Hz, track={}",
                ctx.buffered_ms, ctx.output_mode, ctx.out_rate, self.track_label
            );
        }

        let wasapi_timeouts = metrics.wasapi_wait_timeout_count.load(Ordering::Relaxed);
        if wasapi_timeouts > self.prev_wasapi_timeouts {
            let delta = wasapi_timeouts - self.prev_wasapi_timeouts;
            self.prev_wasapi_timeouts = wasapi_timeouts;
            self.track_wasapi_timeouts += delta;
            let msg = format!(
                "WASAPI Exclusive event wait timeout (+{delta}, total={wasapi_timeouts}, >250 ms), ring_buf={} ms, track={}",
                ctx.buffered_ms, self.track_label
            );
            warn!("PLAYBACK {msg}");
            self.emit_ui_diag(evt_tx, msg);
        }

        let wasapi_slow = metrics.wasapi_slow_write_count.load(Ordering::Relaxed);
        if wasapi_slow > self.prev_wasapi_slow_writes {
            let delta = wasapi_slow - self.prev_wasapi_slow_writes;
            self.prev_wasapi_slow_writes = wasapi_slow;
            self.track_wasapi_slow_writes += delta;
            let write_ms = metrics.last_wasapi_write_us.load(Ordering::Relaxed) as f32 / 1000.0;
            warn!(
                "PLAYBACK Slow WASAPI write_to_device (+{delta}, total={wasapi_slow}): {write_ms:.2} ms, ring_buf={} ms, track={}",
                ctx.buffered_ms, self.track_label
            );
        }
    }

    pub(crate) fn record_buffer_level(
        &mut self,
        metrics: &SharedPlaybackMetrics,
        target_ms: usize,
        remaining_ms: u64,
        ctx: DiagContext,
    ) {
        metrics
            .ring_buffered_ms
            .store(ctx.buffered_ms.min(u32::MAX as u64) as u32, Ordering::Relaxed);

        if ctx.scrubbing {
            return;
        }
        // Ignore the initial 60 ms prefill ramp-up window right after starting a track.
        let past_startup_ramp = self
            .track_started_at
            .is_some_and(|t| t.elapsed() >= Duration::from_millis(500));
        if !past_startup_ramp {
            return;
        }
        self.min_buffered_ms = self.min_buffered_ms.min(ctx.buffered_ms);

        if remaining_ms > 1_200 && ctx.buffered_ms < 150 {
            let now = Instant::now();
            let can_warn = self
                .last_low_buf_warn_at
                .is_none_or(|prev| now.duration_since(prev) >= Duration::from_secs(2));
            if can_warn {
                self.last_low_buf_warn_at = Some(now);
                warn!(
                    "LOW RINGBUFFER: {} ms (target {} ms), backend={}, rate={}->{} Hz, dsp=0x{:x}, track={}",
                    ctx.buffered_ms,
                    target_ms,
                    backend_name(ctx.is_ffmpeg),
                    ctx.src_rate,
                    ctx.out_rate,
                    ctx.dsp_mask,
                    self.track_label
                );
            }
        }
    }

    pub(crate) fn record_decode_duration(
        &mut self,
        elapsed: Duration,
        decoded_samples: usize,
        evt_tx: &Sender<AudioEvent>,
        ctx: DiagContext,
    ) {
        let dt_ms = elapsed.as_millis() as u64;
        self.max_decode_ms = self.max_decode_ms.max(dt_ms);
        let thresh = if ctx.is_ffmpeg { 60 } else { 20 };
        if dt_ms >= thresh {
            let msg = format!(
                "Slow decode: {dt_ms} ms ({decoded_samples} samples, backend={}, rate={}->{} Hz, dsp=0x{:x}, ring_buf={} ms) on {}",
                backend_name(ctx.is_ffmpeg),
                ctx.src_rate,
                ctx.out_rate,
                ctx.dsp_mask,
                ctx.buffered_ms,
                self.track_label
            );
            warn!("PLAYBACK {msg}");
            if dt_ms >= 80 {
                self.emit_ui_diag(evt_tx, msg);
            }
        }
    }

    pub(crate) fn record_crossfade_duration(&mut self, elapsed: Duration, buffered_ms: u64) {
        let dt_ms = elapsed.as_millis() as u64;
        self.max_crossfade_ms = self.max_crossfade_ms.max(dt_ms);
        if dt_ms >= 20 {
            warn!(
                "PLAYBACK Slow crossfade step: {dt_ms} ms (ring_buf={buffered_ms} ms) on {}",
                self.track_label
            );
        }
    }

    pub(crate) fn record_wake_overshoot(
        &mut self,
        slept: Duration,
        requested_ms: u64,
        buffered_ms: u64,
    ) {
        let slept_ms = slept.as_millis() as u64;
        let overshoot_ms = slept_ms.saturating_sub(requested_ms);
        self.max_wake_overshoot_ms = self.max_wake_overshoot_ms.max(overshoot_ms);
        if overshoot_ms >= 30 {
            warn!(
                "PLAYBACK Decoder wake delay: slept {slept_ms} ms (requested {requested_ms} ms, +{overshoot_ms} ms overshoot, ring_buf={buffered_ms} ms) on {}",
                self.track_label
            );
        }
    }

    fn emit_ui_diag(&mut self, evt_tx: &Sender<AudioEvent>, msg: String) {
        let now = Instant::now();
        let can_emit = self
            .last_ui_diag_at
            .is_none_or(|prev| now.duration_since(prev) >= Duration::from_secs(2));
        if can_emit {
            self.last_ui_diag_at = Some(now);
            emit_audio_event(evt_tx, AudioEvent::PlaybackDiag(msg));
        }
    }
}

fn backend_name(is_ffmpeg: bool) -> &'static str {
    if is_ffmpeg { "ffmpeg" } else { "native" }
}

fn format_track_label(track: &Track) -> String {
    if track.is_stream() {
        return format!("stream#{}", track.id.0);
    }
    let fname = track
        .path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown");
    format!("{} (#{})", fname, track.id.0)
}

