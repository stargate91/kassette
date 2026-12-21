use super::open_symphonia_track;
use crate::AudioError;
use std::path::Path;

struct BoundedPeakCollector {
    coarse: Vec<f32>,
    group_size: usize,
    cur_max: f32,
    cur_count: usize,
}

impl BoundedPeakCollector {
    const MAX_COARSE_PEAKS: usize = 16_384;

    fn new() -> Self {
        Self {
            coarse: Vec::with_capacity(1024),
            group_size: 1,
            cur_max: 0.0,
            cur_count: 0,
        }
    }

    fn push(&mut self, amp: f32) {
        if amp > self.cur_max {
            self.cur_max = amp;
        }
        self.cur_count += 1;
        if self.cur_count == self.group_size {
            self.coarse.push(self.cur_max);
            self.cur_max = 0.0;
            self.cur_count = 0;
            if self.coarse.len() >= Self::MAX_COARSE_PEAKS {
                let pairs = self.coarse.len() / 2;
                for i in 0..pairs {
                    self.coarse[i] = self.coarse[i * 2].max(self.coarse[i * 2 + 1]);
                }
                self.coarse.truncate(pairs);
                self.group_size *= 2;
            }
        }
    }

    fn finish_into(mut self, out: &mut [f32]) {
        if self.cur_count > 0 {
            self.coarse.push(self.cur_max);
        }
        if self.coarse.is_empty() || out.is_empty() {
            return;
        }
        let buckets = out.len();
        let total = self.coarse.len();
        for (i, &amp) in self.coarse.iter().enumerate() {
            let b = (i * buckets) / total;
            if b < buckets && amp > out[b] {
                out[b] = amp;
            }
        }
    }
}

/// Computes `buckets` normalized amplitude peak values (`0.0..=1.0`) across an audio file.
pub fn compute_waveform_peaks(path: &Path, buckets: usize) -> Result<Vec<f32>, AudioError> {
    compute_waveform_peaks_range(path, None, None, buckets)
}

/// Computes `buckets` normalized amplitude peak values across an optional CUE subtrack time range.
pub fn compute_waveform_peaks_range(
    path: &Path,
    start_ms: Option<u64>,
    end_ms: Option<u64>,
    buckets: usize,
) -> Result<Vec<f32>, AudioError> {
    let buckets = buckets.max(16);
    let mut opened = open_symphonia_track(path, start_ms)?;

    let mut pcm: Vec<f32> = Vec::new();
    let mut out = vec![0.0_f32; buckets];
    let start_offset = start_ms.unwrap_or(0);

    let has_cue_bounds = start_ms.is_some() || end_ms.is_some();
    if !has_cue_bounds && let Some(tf) = std::num::NonZeroU64::new(opened.total_frames) {
        let mut frame_idx = 0_u64;
        while let Ok(Some(pkt)) = opened.reader.next_packet() {
            if pkt.track_id != opened.track_idx {
                continue;
            }
            if let Ok(decoded) = opened.decoder.decode(&pkt) {
                pcm.clear();
                decoded.copy_to_vec_interleaved(&mut pcm);
                for frame in pcm.chunks_exact(opened.channels) {
                    let amp = frame.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
                    let b = ((frame_idx * buckets as u64) / tf.get()) as usize;
                    if b < buckets && amp > out[b] {
                        out[b] = amp;
                    }
                    frame_idx += 1;
                }
            }
        }
    } else {
        let mut collector = BoundedPeakCollector::new();
        let mut frames_seen = (start_offset * opened.rate as u64) / 1000;
        while let Ok(Some(pkt)) = opened.reader.next_packet() {
            if pkt.track_id != opened.track_idx {
                continue;
            }
            if let Some(end) = end_ms
                && (frames_seen * 1000) / opened.rate.max(1) as u64 >= end
            {
                break;
            }
            if let Ok(decoded) = opened.decoder.decode(&pkt) {
                frames_seen += decoded.frames() as u64;
                pcm.clear();
                decoded.copy_to_vec_interleaved(&mut pcm);
                for frame in pcm.chunks_exact(opened.channels) {
                    collector.push(frame.iter().map(|s| s.abs()).fold(0.0_f32, f32::max));
                }
            }
        }
        collector.finish_into(&mut out);
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_peak_collector_preserves_global_peak_under_cap() {
        let mut collector = BoundedPeakCollector::new();
        let total = BoundedPeakCollector::MAX_COARSE_PEAKS * 3 + 77;
        for i in 0..total {
            let amp = if i == total / 2 { 0.99 } else { 0.1 };
            collector.push(amp);
        }
        assert!(collector.coarse.len() < BoundedPeakCollector::MAX_COARSE_PEAKS);
        let mut out = vec![0.0_f32; 64];
        collector.finish_into(&mut out);
        assert!(
            (out[31] - 0.99).abs() < 1e-5 || (out[32] - 0.99).abs() < 1e-5,
            "expected peak near center bucket, got out[31]={}, out[32]={}",
            out[31],
            out[32]
        );
    }
}

