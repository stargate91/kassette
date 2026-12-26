use super::open_analysis_track;
use crate::AudioError;
use rayon::prelude::*;
use rb_core::{Track, TrackId};

#[derive(Debug, Clone)]
pub struct TrackDrResult {
    pub track_id: TrackId,
    pub title: String,
    pub dr_score: u8,
    pub dr_exact: f32,
    pub rms_top20_dbfs: f32,
    pub peak_dbfs: f32,
}

#[derive(Debug, Clone)]
pub struct AlbumDrSummary {
    pub album_dr: u8,
    pub album_dr_exact: f32,
    pub tracks: Vec<TrackDrResult>,
    pub errors: Vec<String>,
}

fn to_dbfs(amp: f32) -> f32 {
    20.0 * amp.max(1e-7).log10()
}

struct DrAccumulator {
    channels: usize,
    sample_rate: u32,
    block_frames: usize,
    ch_rms_blocks: Vec<Vec<f32>>,
    ch_peak_blocks: Vec<Vec<f32>>,
    cur_sum_sq: Vec<f64>,
    cur_peak: Vec<f32>,
    cur_frames: usize,
}

impl DrAccumulator {
    fn new(channels: usize, sample_rate: u32) -> Self {
        let ch = channels.max(1);
        let sr = sample_rate.max(8000);
        Self {
            channels: ch,
            sample_rate: sr,
            block_frames: (sr as usize * 3).max(1),
            ch_rms_blocks: vec![Vec::new(); ch],
            ch_peak_blocks: vec![Vec::new(); ch],
            cur_sum_sq: vec![0.0; ch],
            cur_peak: vec![0.0; ch],
            cur_frames: 0,
        }
    }

    fn flush_block(&mut self) {
        if self.cur_frames == 0 {
            return;
        }
        let n = self.cur_frames as f64;
        for c in 0..self.channels {
            // AES17 sine-referenced RMS (+3.01 dB so a 0 dBFS sine wave yields DR = 0).
            let rms = ((2.0 * self.cur_sum_sq[c]) / n).sqrt() as f32;
            self.ch_rms_blocks[c].push(rms);
            self.ch_peak_blocks[c].push(self.cur_peak[c]);
            self.cur_sum_sq[c] = 0.0;
            self.cur_peak[c] = 0.0;
        }
        self.cur_frames = 0;
    }

    fn push_interleaved(&mut self, samples: &[f32]) {
        for frame in samples.chunks_exact(self.channels) {
            for (c, &s) in frame.iter().enumerate() {
                let abs = s.abs();
                if abs > self.cur_peak[c] {
                    self.cur_peak[c] = abs;
                }
                self.cur_sum_sq[c] += (s as f64) * (s as f64);
            }
            self.cur_frames += 1;
            if self.cur_frames == self.block_frames {
                self.flush_block();
            }
        }
    }

    fn finish(mut self) -> Option<(u8, f32, f32, f32)> {
        let min_trailing = (self.sample_rate as usize / 2).max(1);
        if self.cur_frames > 0 && (self.ch_rms_blocks[0].is_empty() || self.cur_frames >= min_trailing)
        {
            self.flush_block();
        }
        if self.ch_rms_blocks[0].is_empty() {
            return None;
        }

        let mut dr_sum = 0.0_f32;
        let mut rms_db_sum = 0.0_f32;
        let mut peak_db_max = f32::NEG_INFINITY;

        for c in 0..self.channels {
            let rms_list = &mut self.ch_rms_blocks[c];
            let peak_list = &mut self.ch_peak_blocks[c];
            rms_list.sort_by(|a, b| b.total_cmp(a));
            peak_list.sort_by(|a, b| b.total_cmp(a));

            let top_n = ((rms_list.len() as f32 * 0.2).ceil() as usize).clamp(1, rms_list.len());
            let mean_top_rms = rms_list[..top_n].iter().sum::<f32>() / top_n as f32;
            let ref_peak = if peak_list.len() >= 2 {
                peak_list[1]
            } else {
                peak_list[0]
            };

            let rms_db = to_dbfs(mean_top_rms);
            let peak_db = to_dbfs(ref_peak);
            dr_sum += (peak_db - rms_db).max(0.0);
            rms_db_sum += rms_db;
            peak_db_max = peak_db_max.max(peak_db);
        }

        let dr_exact = dr_sum / self.channels as f32;
        let dr_score = dr_exact.round().clamp(0.0, 40.0) as u8;
        Some((
            dr_score,
            dr_exact,
            rms_db_sum / self.channels as f32,
            peak_db_max,
        ))
    }
}

/// Computes Dynamic Range (TT-DR style: top-20% 3-second block RMS vs 2nd peak) for interleaved f32 PCM.
pub fn compute_dr_from_samples(
    samples: &[f32],
    channels: usize,
    sample_rate: u32,
) -> Option<(u8, f32, f32, f32)> {
    let mut acc = DrAccumulator::new(channels, sample_rate);
    acc.push_interleaved(samples);
    acc.finish()
}

/// Computes Dynamic Range metrics for a single track (supporting optional CUE time bounds).
pub fn compute_track_dr_range(track: &Track) -> Result<TrackDrResult, AudioError> {
    let mut opened = open_analysis_track(&track.path, track.start_ms)?;
    let mut acc = DrAccumulator::new(opened.channels, opened.rate);
    opened.decode_range(track.start_ms, track.end_ms, "DR", |pcm| {
        acc.push_interleaved(pcm);
    })?;

    let (dr_score, dr_exact, rms_top20_dbfs, peak_dbfs) = acc
        .finish()
        .ok_or_else(|| AudioError::Decode("no decoded audio frames for DR analysis".into()))?;

    let title = track
        .tags
        .get_first("TITLE")
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            track
                .path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("Track")
                .to_string()
        });

    Ok(TrackDrResult {
        track_id: track.id,
        title,
        dr_score,
        dr_exact,
        rms_top20_dbfs,
        peak_dbfs,
    })
}

/// Analyzes Dynamic Range across a batch/album of tracks in parallel.
/// Tracks that fail to decode are recorded in `errors` without aborting valid tracks.
pub fn analyze_album_dr(tracks: &[Track]) -> Result<AlbumDrSummary, AudioError> {
    if tracks.is_empty() {
        return Err(AudioError::Decode(
            "no tracks selected for DR analysis".into(),
        ));
    }
    let results: Vec<(usize, Result<TrackDrResult, AudioError>)> = tracks
        .par_iter()
        .enumerate()
        .map(|(idx, t)| (idx, compute_track_dr_range(t)))
        .collect();
    let mut ok = Vec::with_capacity(results.len());
    let mut errors = Vec::new();
    let mut first_err: Option<AudioError> = None;
    for (idx, r) in results {
        match r {
            Ok(res) => ok.push(res),
            Err(e) => {
                let name = tracks[idx]
                    .path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("Track");
                tracing::warn!("Skipping failed track in DR analysis ({name}): {e}");
                errors.push(format!("{name}: {e}"));
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
        }
    }
    if ok.is_empty() {
        return Err(first_err.unwrap_or_else(|| {
            AudioError::Decode("no valid tracks decoded for DR analysis".into())
        }));
    }
    let album_dr_exact = ok.iter().map(|r| r.dr_exact).sum::<f32>() / ok.len() as f32;
    let album_dr = album_dr_exact.round().clamp(0.0, 40.0) as u8;
    Ok(AlbumDrSummary {
        album_dr,
        album_dr_exact,
        tracks: ok,
        errors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dr_computation_distinguishes_pure_sine_from_dynamic_signal() {
        // 4 seconds of 440 Hz full-scale sine -> DR ~ 0
        let sr = 48_000_u32;
        let frames = sr as usize * 4;
        let mut sine = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let s = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / sr as f32).sin();
            sine.push(s);
            sine.push(s);
        }
        let (dr_sine, exact_sine, _, _) = compute_dr_from_samples(&sine, 2, sr).unwrap();
        assert_eq!(dr_sine, 0);
        assert!(exact_sine < 0.2);

        // High-crest pulsed signal -> large DR (> 10)
        let mut dynamic = vec![0.0_f32; frames * 2];
        for i in 0..frames {
            let amp = if i % 4800 < 48 { 0.9 } else { 0.04 };
            let s = amp * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / sr as f32).sin();
            dynamic[i * 2] = s;
            dynamic[i * 2 + 1] = s;
        }
        let (dr_dyn, _, _, _) = compute_dr_from_samples(&dynamic, 2, sr).unwrap();
        assert!(dr_dyn >= 10, "expected high DR, got {dr_dyn}");
    }

    #[test]
    fn dr_accumulator_streaming_matches_one_shot_across_chunk_boundaries() {
        let sr = 48_000_u32;
        let frames = sr as usize * 7 + 1234;
        let samples: Vec<f32> = (0..frames)
            .flat_map(|i| {
                let amp = if (i / 12_000) % 2 == 0 { 0.85 } else { 0.08 };
                let s = amp * (2.0 * std::f32::consts::PI * 330.0 * i as f32 / sr as f32).sin();
                [s, s * 0.7]
            })
            .collect();

        let one_shot = compute_dr_from_samples(&samples, 2, sr).unwrap();
        let mut acc = DrAccumulator::new(2, sr);
        for chunk in samples.chunks(1022) {
            acc.push_interleaved(chunk);
        }
        let streamed = acc.finish().unwrap();
        assert_eq!(one_shot.0, streamed.0);
        assert!((one_shot.1 - streamed.1).abs() < 1e-5);
    }
}

