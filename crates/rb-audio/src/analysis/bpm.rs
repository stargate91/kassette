use super::open_analysis_track;
use crate::AudioError;
use rayon::prelude::*;
use rb_core::{Track, TrackId};
use realfft::RealFftPlanner;
use std::f32::consts::TAU;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BpmRange {
    /// Wide range (70..=190 BPM) balanced around modern tempos.
    #[default]
    Auto,
    /// Drum & Bass / Jungle (140..=200 BPM).
    DnbJungle,
    /// Techno / House / Trance (105..=155 BPM).
    TechnoHouse,
}

impl BpmRange {
    pub fn bounds(self) -> (f32, f32) {
        match self {
            Self::Auto => (70.0, 190.0),
            Self::DnbJungle => (140.0, 200.0),
            Self::TechnoHouse => (105.0, 155.0),
        }
    }

    fn prior_center(self) -> f32 {
        match self {
            Self::Auto => 126.0,
            Self::DnbJungle => 172.0,
            Self::TechnoHouse => 130.0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct TrackBpmUpdate {
    pub track_id: TrackId,
    pub bpm: u16,
    pub exact_bpm: f32,
}

const MAX_ANALYZE_SECS: usize = 150;
const ONSET_HZ: usize = 200;
const FFT_SIZE: usize = 1024;

/// Detects tempo (BPM) from interleaved f32 PCM at `sample_rate` with `channels`.
fn compute_bpm_from_interleaved(
    samples: &[f32],
    channels: usize,
    sample_rate: u32,
    range: BpmRange,
) -> Option<f32> {
    let ch = channels.max(1);
    let total_frames = samples.len() / ch;
    if total_frames < FFT_SIZE * 2 || sample_rate < 8000 {
        return None;
    }
    let mut mono = Vec::with_capacity(total_frames);
    if ch == 1 {
        mono.extend_from_slice(&samples[..total_frames]);
    } else {
        let scale = 1.0 / ch as f32;
        for frame in samples.chunks_exact(ch) {
            let sum: f32 = frame.iter().sum();
            mono.push(sum * scale);
        }
    }
    detect_bpm_from_mono(&mono, sample_rate, range)
}

/// Detects tempo (BPM) from a mono `f32` PCM buffer. Returns `None` on silence or clips too short.
pub fn detect_bpm_from_mono(mono: &[f32], sample_rate: u32, range: BpmRange) -> Option<f32> {
    if sample_rate < 8000 || mono.len() < sample_rate as usize * 4 {
        return None;
    }

    let rms_sq = mono.iter().map(|&s| (s as f64) * (s as f64)).sum::<f64>() / mono.len() as f64;
    if rms_sq < 1e-10 {
        return None;
    }

    let hop = (sample_rate as usize / ONSET_HZ).max(1);
    let onset_rate = sample_rate as f32 / hop as f32;
    let num_frames = (mono.len() - FFT_SIZE) / hop + 1;
    if num_frames < ONSET_HZ * 3 {
        return None;
    }

    let mut planner = RealFftPlanner::<f32>::new();
    let r2c = planner.plan_fft_forward(FFT_SIZE);
    let mut time_buf = r2c.make_input_vec();
    let mut spec_buf = r2c.make_output_vec();
    let mut scratch = r2c.make_scratch_vec();

    let hann: Vec<f32> = (0..FFT_SIZE)
        .map(|i| 0.5 * (1.0 - (TAU * i as f32 / FFT_SIZE as f32).cos()))
        .collect();

    let bin_hz = sample_rate as f32 / FFT_SIZE as f32;
    let low_end_bin = ((200.0 / bin_hz).ceil() as usize).clamp(2, spec_buf.len() - 1);
    let hi_end_bin = ((6000.0 / bin_hz).ceil() as usize).clamp(low_end_bin + 1, spec_buf.len());

    let mut prev_mag = vec![0.0_f32; hi_end_bin];
    let mut onset = Vec::with_capacity(num_frames);

    for f_idx in 0..num_frames {
        let start = f_idx * hop;
        for (i, dst) in time_buf.iter_mut().enumerate() {
            *dst = mono[start + i] * hann[i];
        }
        if r2c.process_with_scratch(&mut time_buf, &mut spec_buf, &mut scratch).is_err() {
            return None;
        }

        let mut flux_low = 0.0_f32;
        let mut flux_mid = 0.0_f32;
        for k in 1..hi_end_bin {
            let mag = (spec_buf[k].norm() + 1e-6).ln();
            let diff = (mag - prev_mag[k]).max(0.0);
            prev_mag[k] = mag;
            if k < low_end_bin {
                flux_low += diff;
            } else {
                flux_mid += diff;
            }
        }
        // Weight kick/sub transients heavier for club/DnB/electronic clarity.
        onset.push(flux_low * 2.2 + flux_mid * 0.45);
    }

    // Adaptive moving-average subtraction (~0.4s window) -> centered onset envelope.
    let half_win = (onset_rate * 0.2) as usize;
    let mut prefix = Vec::with_capacity(onset.len() + 1);
    prefix.push(0.0_f64);
    for &v in &onset {
        prefix.push(prefix.last().unwrap() + v as f64);
    }

    let mut env = vec![0.0_f32; onset.len()];
    let mut energy_sum = 0.0_f64;
    for (i, &val) in onset.iter().enumerate() {
        let lo = i.saturating_sub(half_win);
        let hi = (i + half_win + 1).min(onset.len());
        let mean = ((prefix[hi] - prefix[lo]) / (hi - lo) as f64) as f32;
        let rectified = (val - mean).max(0.0);
        env[i] = rectified;
        energy_sum += (rectified as f64) * (rectified as f64);
    }
    if energy_sum <= 1e-9 {
        return None;
    }

    let (min_bpm, max_bpm) = range.bounds();
    let max_lag = ((60.0 * onset_rate / (min_bpm * 0.45)).ceil() as usize).min(env.len() / 2);
    let min_lag = ((60.0 * onset_rate / (max_bpm * 2.1)).floor() as usize).max(2);
    if max_lag <= min_lag {
        return None;
    }

    let mut acf = vec![0.0_f64; max_lag + 1];
    for (lag, slot) in acf.iter_mut().enumerate().take(max_lag + 1).skip(min_lag) {
        let n = env.len() - lag;
        let mut sum = 0.0_f64;
        for t in 0..n {
            sum += (env[t] as f64) * (env[t + lag] as f64);
        }
        *slot = sum / n as f64;
    }

    let sample_acf = |lag_f: f32| -> f64 {
        if lag_f < min_lag as f32 || lag_f >= max_lag as f32 {
            return 0.0;
        }
        let idx = lag_f.floor() as usize;
        let frac = (lag_f - idx as f32) as f64;
        acf[idx] * (1.0 - frac) + acf[idx + 1] * frac
    };

    // Search candidate BPMs in 0.25 BPM steps using multi-harmonic comb scoring + gentle tempo prior.
    let prior_center = range.prior_center();
    let prior_sigma = if matches!(range, BpmRange::Auto) {
        48.0_f32
    } else {
        26.0_f32
    };

    let steps = ((max_bpm - min_bpm) * 4.0).round() as usize + 1;
    let mut best_bpm = prior_center;
    let mut best_score = f64::NEG_INFINITY;
    let mut scores = Vec::with_capacity(steps);

    for i in 0..steps {
        let bpm = min_bpm + i as f32 * 0.25;
        let lag = (60.0 * onset_rate) / bpm;
        let raw_comb = sample_acf(lag)
            + 0.55 * sample_acf(lag * 2.0)
            + 0.25 * sample_acf(lag * 3.0)
            + 0.30 * sample_acf(lag * 0.5);
        let z = (bpm - prior_center) / prior_sigma;
        let prior_weight = (-0.5 * z * z).exp() as f64;
        // Blend mild tempo prior (20%) with raw rhythmic periodicity (80%).
        let score = raw_comb * (0.80 + 0.20 * prior_weight);
        scores.push((bpm, score));
        if score > best_score {
            best_score = score;
            best_bpm = bpm;
        }
    }

    if best_score <= 0.0 {
        return None;
    }

    // Parabolic refinement around winner if interior.
    if let Some(idx) = scores.iter().position(|(b, _)| (*b - best_bpm).abs() < 0.01)
        && idx > 0
        && idx + 1 < scores.len()
    {
        let y0 = scores[idx - 1].1;
        let y1 = scores[idx].1;
        let y2 = scores[idx + 1].1;
        let denom = 2.0 * (y0 - 2.0 * y1 + y2);
        if denom.abs() > 1e-12 {
            let delta = ((y0 - y2) / denom).clamp(-0.5, 0.5) as f32;
            best_bpm = (best_bpm + delta * 0.25).clamp(min_bpm, max_bpm);
        }
    }

    Some(best_bpm)
}

/// Decodes a track (up to `MAX_ANALYZE_SECS`) and detects its BPM.
pub fn detect_bpm_for_track(track: &Track, range: BpmRange) -> Result<TrackBpmUpdate, AudioError> {
    if track.is_stream() {
        return Err(AudioError::Decode(
            "BPM detection is only supported on local audio files.".into(),
        ));
    }
    let mut opened = open_analysis_track(&track.path, track.start_ms)?;
    let rate = opened.rate;
    let ch = opened.channels.max(1);
    let max_frames = rate as usize * MAX_ANALYZE_SECS;

    let eff_end = match track.end_ms {
        Some(end) => {
            let cap_ms = track.start_ms.unwrap_or(0) + (MAX_ANALYZE_SECS as u64 * 1000);
            Some(end.min(cap_ms))
        }
        None => Some(track.start_ms.unwrap_or(0) + (MAX_ANALYZE_SECS as u64 * 1000)),
    };

    let mut mono = Vec::with_capacity((rate as usize * 60).min(max_frames));
    let scale = 1.0 / ch as f32;
    opened.decode_range(track.start_ms, eff_end, "BPM", |pcm| {
        if mono.len() >= max_frames {
            return;
        }
        if ch == 1 {
            let rem = max_frames - mono.len();
            mono.extend_from_slice(&pcm[..pcm.len().min(rem)]);
        } else {
            for frame in pcm.chunks_exact(ch) {
                if mono.len() >= max_frames {
                    break;
                }
                let sum: f32 = frame.iter().sum();
                mono.push(sum * scale);
            }
        }
    })?;

    let exact_bpm = compute_bpm_from_interleaved(&mono, 1, rate, range).ok_or_else(|| {
        AudioError::Decode("Could not determine clear rhythmic tempo (too short or silent)".into())
    })?;
    let bpm = exact_bpm.round().clamp(1.0, 400.0) as u16;
    Ok(TrackBpmUpdate {
        track_id: track.id,
        bpm,
        exact_bpm,
    })
}

/// Scans a batch of tracks for BPM in parallel using `rayon`.
pub fn scan_bpm_tracks(
    tracks: &[Track],
    range: BpmRange,
) -> (Vec<TrackBpmUpdate>, Vec<String>) {
    let outcomes: Vec<Result<TrackBpmUpdate, String>> = tracks
        .par_iter()
        .map(|t| {
            detect_bpm_for_track(t, range)
                .map_err(|e| format!("{}: {e}", t.path.display()))
        })
        .collect();

    let mut updates = Vec::new();
    let mut errors = Vec::new();
    for res in outcomes {
        match res {
            Ok(u) => updates.push(u),
            Err(e) => errors.push(e),
        }
    }
    (updates, errors)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_kick_train(bpm: f32, sample_rate: u32, secs: usize) -> Vec<f32> {
        let len = sample_rate as usize * secs;
        let mut buf = vec![0.0_f32; len];
        let beat_samples = (60.0 / bpm) * sample_rate as f32;
        let pulse_len = (sample_rate as f32 * 0.06) as usize;
        let mut idx = 0_usize;
        loop {
            let pos = (idx as f32 * beat_samples).round() as usize;
            if pos >= len {
                break;
            }
            for i in 0..pulse_len.min(len - pos) {
                let env = (-(i as f32) / (sample_rate as f32 * 0.015)).exp();
                let carrier = (TAU * 75.0 * i as f32 / sample_rate as f32).sin();
                buf[pos + i] += env * carrier * 0.9;
            }
            idx += 1;
        }
        buf
    }

    #[test]
    fn detects_techno_128_and_dnb_174_bpm_accurately() {
        let techno = make_kick_train(128.0, 44100, 16);
        let bpm_128 = detect_bpm_from_mono(&techno, 44100, BpmRange::TechnoHouse).unwrap();
        assert!(
            (bpm_128 - 128.0).abs() <= 1.5,
            "expected ~128 BPM, got {bpm_128}"
        );

        let dnb = make_kick_train(174.0, 44100, 16);
        let bpm_174 = detect_bpm_from_mono(&dnb, 44100, BpmRange::DnbJungle).unwrap();
        assert!(
            (bpm_174 - 174.0).abs() <= 2.0,
            "expected ~174 BPM, got {bpm_174}"
        );

        let silence = vec![0.0_f32; 44100 * 10];
        assert!(detect_bpm_from_mono(&silence, 44100, BpmRange::Auto).is_none());
    }
}

