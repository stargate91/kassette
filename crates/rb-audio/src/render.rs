use crate::SharedPlaybackMetrics;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

pub(crate) struct SmoothGain {
    pub(crate) current: f32,
}

impl SmoothGain {
    pub(crate) fn new(initial: f32) -> Self {
        Self { current: initial }
    }

    #[inline]
    pub(crate) fn apply_interleaved(&mut self, samples: &mut [f32], channels: usize, target: f32) {
        let ch = channels.max(1);
        if (self.current - target).abs() < 1e-5 {
            self.current = target;
            if (target - 1.0).abs() > 1e-5 {
                for s in samples.iter_mut() {
                    *s *= target;
                }
            }
            return;
        }
        for frame in samples.chunks_mut(ch) {
            self.current += (target - self.current) * 0.01;
            if (self.current - target).abs() < 1e-5 {
                self.current = target;
            }
            let g = self.current;
            for s in frame {
                *s *= g;
            }
        }
    }
}

/// Shared real-time ringbuffer consumer handling flushes, pause fade-outs, underruns, and telemetry.
pub(crate) struct RingRenderSink {
    consumer: rtrb::Consumer<f32>,
    metrics: Arc<SharedPlaybackMetrics>,
    smooth_gain: SmoothGain,
    local_gen: u64,
    out_ch: usize,
    last_frame: [f32; 8],
    last_active_at: Option<Instant>,
    last_block_frames: usize,
}

impl RingRenderSink {
    pub(crate) fn new(
        consumer: rtrb::Consumer<f32>,
        metrics: Arc<SharedPlaybackMetrics>,
        out_ch: usize,
    ) -> Self {
        let initial_vol = metrics.volume();
        let local_gen = metrics.flush_req.load(Ordering::Relaxed);
        Self {
            consumer,
            metrics,
            smooth_gain: SmoothGain::new(initial_vol),
            local_gen,
            out_ch: out_ch.max(1),
            last_frame: [0.0; 8],
            last_active_at: None,
            last_block_frames: 0,
        }
    }

    /// Pulls and renders the next hardware block into `buf`.
    /// Returns `true` if `buf` may contain non-zero samples, or `false` when gated and already silent.
    pub(crate) fn render_block(&mut self, buf: &mut [f32]) -> bool {
        let now = Instant::now();
        let len = buf.len();
        let ch = self.out_ch.max(1);
        let req = self.metrics.flush_req.load(Ordering::Acquire);
        if req != self.local_gen {
            let drop_n = self.consumer.slots();
            if drop_n > 0
                && let Ok(chunk) = self.consumer.read_chunk(drop_n)
            {
                chunk.commit_all();
            }
            self.local_gen = req;
            self.smooth_gain.current = 0.0;
            self.last_active_at = None;
            self.last_block_frames = 0;
            self.metrics.played_frames.store(0, Ordering::Release);
            self.metrics.flush_ack.store(req, Ordering::Release);
            buf.fill(0.0);
            ramp_tail_to_zero(buf, ch, &mut self.last_frame);
            self.metrics.clear_meters();
            return true;
        }

        if self.metrics.paused_gate.load(Ordering::Acquire) {
            self.last_active_at = None;
            self.last_block_frames = 0;
            if self.smooth_gain.current > 1e-4 {
                let avail = (self.consumer.slots().min(len) / ch) * ch;
                if avail > 0
                    && let Ok(chunk) = self.consumer.read_chunk(avail)
                {
                    let (s1, s2) = chunk.as_slices();
                    let n1 = s1.len();
                    buf[..n1].copy_from_slice(s1);
                    buf[n1..avail].copy_from_slice(s2);
                    chunk.commit_all();
                    self.smooth_gain.apply_interleaved(&mut buf[..avail], ch, 0.0);
                    self.metrics
                        .played_frames
                        .fetch_add((avail / ch) as u64, Ordering::Relaxed);
                    self.metrics.publish_output_telemetry(&buf[..avail], ch);
                } else {
                    self.smooth_gain.current = 0.0;
                    self.metrics.clear_meters();
                }
                if avail < len {
                    buf[avail..].fill(0.0);
                }
                record_last_frame(buf, ch, &mut self.last_frame);
                return true;
            }
            self.smooth_gain.current = 0.0;
            self.last_frame.fill(0.0);
            buf.fill(0.0);
            self.metrics.clear_meters();
            return false;
        }

        let block_frames = len / ch;
        let out_rate = self.metrics.output_sample_rate.load(Ordering::Relaxed).max(1) as u64;
        let gap_us = self
            .last_active_at
            .map(|prev| now.saturating_duration_since(prev).as_micros() as u64);
        let expected_prev_us = (self.last_block_frames as u64 * 1_000_000) / out_rate;
        self.last_active_at = Some(now);
        self.last_block_frames = block_frames;

        let avail = (self.consumer.slots().min(len) / ch) * ch;
        if avail > 0
            && let Ok(chunk) = self.consumer.read_chunk(avail)
        {
            let (s1, s2) = chunk.as_slices();
            let n1 = s1.len();
            buf[..n1].copy_from_slice(s1);
            buf[n1..avail].copy_from_slice(s2);
            chunk.commit_all();
            // Capture spectrum/meters/scope pre-volume (post-ReplayGain & DSP) so turning down
            // listening volume does not crush visualizers into the floor.
            self.metrics.publish_output_telemetry(&buf[..avail], ch);
            self.smooth_gain
                .apply_interleaved(&mut buf[..avail], ch, self.metrics.volume());
            self.metrics
                .played_frames
                .fetch_add((avail / ch) as u64, Ordering::Relaxed);
        }
        if avail < len {
            self.metrics
                .record_underrun((avail / ch) as u32, block_frames as u32);
            buf[avail..].fill(0.0);
            if avail == 0 {
                self.metrics.clear_meters();
            }
        }
        record_last_frame(buf, ch, &mut self.last_frame);
        let exec_us = now.elapsed().as_micros() as u64;
        let expected_cur_us = (block_frames as u64 * 1_000_000) / out_rate;
        self.metrics
            .record_callback_timing(gap_us, expected_prev_us, exec_us, expected_cur_us);
        true
    }
}

pub(crate) fn record_last_frame(buf: &[f32], ch: usize, last_frame: &mut [f32; 8]) {
    let c = ch.clamp(1, 8);
    if buf.len() >= ch {
        let base = buf.len() - ch;
        last_frame[..c].copy_from_slice(&buf[base..base + c]);
    } else {
        last_frame[..c].fill(0.0);
    }
}

pub(crate) fn ramp_tail_to_zero(buf: &mut [f32], ch: usize, last_frame: &mut [f32; 8]) {
    let c = ch.clamp(1, 8);
    let has_tail = last_frame[..c].iter().any(|&v| v.abs() > 1e-4);
    if has_tail {
        let total_frames = buf.len() / ch.max(1);
        let ramp_frames = total_frames.min(64);
        if ramp_frames > 0 {
            for (f_idx, frame) in buf[..ramp_frames * ch.max(1)]
                .chunks_exact_mut(ch.max(1))
                .enumerate()
            {
                let g = 1.0 - (f_idx + 1) as f32 / ramp_frames as f32;
                for i in 0..c {
                    frame[i] = last_frame[i] * g;
                }
            }
        }
    }
    last_frame.fill(0.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use rb_core::PlaybackState;

    #[test]
    fn smooth_gain_converges_and_interpolates_without_overshoot() {
        let mut g = SmoothGain::new(0.0);
        let mut buf = vec![1.0_f32; 2048];
        g.apply_interleaved(&mut buf, 2, 1.0);
        assert!(buf[0] > 0.0 && buf[0] < 0.05);
        assert!(buf[buf.len() - 1] > 0.98 && buf[buf.len() - 1] <= 1.0);
    }

    #[test]
    fn ring_render_sink_flushes_and_ramping_tracks_underruns() {
        let (mut prod, cons) = rtrb::RingBuffer::<f32>::new(64);
        let metrics = Arc::new(SharedPlaybackMetrics::default());
        metrics.set_state(PlaybackState::Playing);
        let mut sink = RingRenderSink::new(cons, Arc::clone(&metrics), 2);

        let mut chunk = prod.write_chunk(8).unwrap();
        chunk.as_mut_slices().0.fill(0.5);
        chunk.commit_all();

        let mut out = [0.0_f32; 8];
        assert!(sink.render_block(&mut out));
        assert!(out.iter().all(|&s| (s - 0.5).abs() < 1e-5));
        assert_eq!(metrics.underruns(), 0);

        // Next block with empty ring triggers underrun and zero-fill
        assert!(sink.render_block(&mut out));
        assert_eq!(metrics.underruns(), 1);
        assert!(out.iter().all(|&s| s == 0.0));

        // Flush request acks and resets played_frames
        let req = metrics.flush_req.fetch_add(1, Ordering::AcqRel) + 1;
        assert!(sink.render_block(&mut out));
        assert_eq!(metrics.flush_ack.load(Ordering::Acquire), req);
        assert_eq!(metrics.played_frames.load(Ordering::Acquire), 0);
    }
}

