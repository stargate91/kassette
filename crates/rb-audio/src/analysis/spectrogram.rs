use super::open_analysis_track;
use crate::AudioError;
use rb_core::{Track, TrackId};
use realfft::RealFftPlanner;

pub const SPECTROGRAM_DB_FLOOR: f32 = -120.0;
pub const SPECTROGRAM_DB_CEIL: f32 = 0.0;
const FFT_SIZE: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranscodeVerdict {
    LikelyLossless,
    FakeHiRes,
    SuspectedTranscode,
    Inconclusive,
    NativeLossy,
}

#[derive(Debug, Clone)]
pub struct TranscodeAssessment {
    pub verdict: TranscodeVerdict,
    pub cutoff_hz: Option<u32>,
    pub cliff_drop_db: f32,
    pub above_cutoff_floor_db: f32,
    pub hf_hole_ratio: f32,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct SpectrogramData {
    pub track_id: TrackId,
    pub title: String,
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub bit_depth: Option<u8>,
    pub bitrate_kbps: Option<u32>,
    pub duration_ms: u64,
    pub width: usize,
    pub height: usize,
    pub db_floor: f32,
    pub db_ceil: f32,
    /// Row-major dBFS magnitudes `[row * width + col]`, where `row = 0` is 0 Hz and `row = height - 1` is Nyquist.
    pub bins_db: Vec<f32>,
    pub estimated_cutoff_hz: Option<u32>,
    pub assessment: TranscodeAssessment,
}

impl SpectrogramData {
    pub fn nyquist_hz(&self) -> f32 {
        self.sample_rate as f32 * 0.5
    }

    /// Returns `(freq_hz, time_ms, db)` for normalized `(u_x, v_y_from_bottom)` in `[0.0, 1.0]`.
    pub fn sample_at(&self, u_x: f32, v_y_from_bottom: f32) -> Option<(u32, u64, f32)> {
        if self.width == 0 || self.height == 0 || self.bins_db.is_empty() {
            return None;
        }
        let col = ((u_x.clamp(0.0, 1.0) * (self.width - 1) as f32).round()) as usize;
        let row = ((v_y_from_bottom.clamp(0.0, 1.0) * (self.height - 1) as f32).round()) as usize;
        let db = self.bins_db[row * self.width + col];
        let freq_hz = ((row as f32 + 0.5) / self.height as f32 * self.nyquist_hz()).round() as u32;
        let time_ms = ((col as f64 + 0.5) / self.width as f64 * self.duration_ms as f64).round() as u64;
        Some((freq_hz, time_ms, db))
    }
}

struct StreamingSpecColumns {
    height: usize,
    cap_cols: usize,
    /// Stored column-major during collection (`cols.len() / height` columns).
    cols_flat: Vec<f32>,
    group_size: usize,
    cur_col: Vec<f32>,
    cur_count: usize,
}

impl StreamingSpecColumns {
    fn new(target_width: usize, height: usize) -> Self {
        let cap_cols = (target_width * 2).max(16);
        Self {
            height,
            cap_cols,
            cols_flat: Vec::with_capacity(cap_cols * height),
            group_size: 1,
            cur_col: vec![SPECTROGRAM_DB_FLOOR; height],
            cur_count: 0,
        }
    }

    fn col_count(&self) -> usize {
        self.cols_flat.len() / self.height
    }

    fn push_column(&mut self, col: &[f32]) {
        for (dst, &src) in self.cur_col.iter_mut().zip(col.iter()) {
            if src > *dst {
                *dst = src;
            }
        }
        self.cur_count += 1;
        if self.cur_count >= self.group_size {
            self.cols_flat.extend_from_slice(&self.cur_col);
            self.cur_col.fill(SPECTROGRAM_DB_FLOOR);
            self.cur_count = 0;

            if self.col_count() >= self.cap_cols {
                let pairs = self.col_count() / 2;
                for p in 0..pairs {
                    let a_off = p * 2 * self.height;
                    let b_off = a_off + self.height;
                    let dst_off = p * self.height;
                    for r in 0..self.height {
                        let merged = self.cols_flat[a_off + r].max(self.cols_flat[b_off + r]);
                        self.cols_flat[dst_off + r] = merged;
                    }
                }
                self.cols_flat.truncate(pairs * self.height);
                self.group_size *= 2;
            }
        }
    }

    fn finish_row_major(mut self, target_width: usize) -> Vec<f32> {
        if self.cur_count > 0 {
            self.cols_flat.extend_from_slice(&self.cur_col);
        }
        let total_cols = self.col_count();
        let mut out = vec![SPECTROGRAM_DB_FLOOR; target_width * self.height];
        if total_cols == 0 {
            return out;
        }
        for out_col in 0..target_width {
            let src_start = (out_col * total_cols) / target_width;
            let src_end = (((out_col + 1) * total_cols) / target_width).max(src_start + 1).min(total_cols);
            for r in 0..self.height {
                let mut peak = SPECTROGRAM_DB_FLOOR;
                for sc in src_start..src_end {
                    peak = peak.max(self.cols_flat[sc * self.height + r]);
                }
                out[r * target_width + out_col] = peak;
            }
        }
        out
    }
}

/// Computes a `width x height` STFT spectrogram (dBFS) and estimates frequency cutoff from mono PCM.
pub fn compute_spectrogram_from_mono(
    mono: &[f32],
    sample_rate: u32,
    width: usize,
    height: usize,
) -> Option<(Vec<f32>, Option<u32>)> {
    let width = width.clamp(64, 4096);
    let height = height.clamp(64, 1024);
    if sample_rate < 8000 || mono.len() < FFT_SIZE {
        return None;
    }

    let total_windows = mono.len().saturating_sub(FFT_SIZE);
    let hop = ((total_windows / (width * 3).max(1)).max(FFT_SIZE / 4)).max(256);

    let mut planner = RealFftPlanner::<f32>::new();
    let r2c = planner.plan_fft_forward(FFT_SIZE);
    let mut time_buf = r2c.make_input_vec();
    let mut spec_buf = r2c.make_output_vec();
    let mut scratch = r2c.make_scratch_vec();

    let window: Vec<f32> = blackman_harris_window(FFT_SIZE);
    let inv_norm = 1.0 / (FFT_SIZE as f32 * 0.5 * 0.35875);
    let max_bin = spec_buf.len() - 1;

    let mut collector = StreamingSpecColumns::new(width, height);
    let mut col_scratch = vec![SPECTROGRAM_DB_FLOOR; height];

    let mut pos = 0_usize;
    while pos + FFT_SIZE <= mono.len() {
        for (i, dst) in time_buf.iter_mut().enumerate() {
            *dst = mono[pos + i] * window[i];
        }
        if r2c
            .process_with_scratch(&mut time_buf, &mut spec_buf, &mut scratch)
            .is_err()
        {
            return None;
        }
        map_spectrum_to_rows(&spec_buf, max_bin, inv_norm, height, &mut col_scratch);
        collector.push_column(&col_scratch);
        pos += hop;
    }

    let bins_db = collector.finish_row_major(width);
    let cutoff = estimate_cutoff_hz(&bins_db, width, height, sample_rate);
    Some((bins_db, cutoff))
}

pub fn assess_transcode_from_grid(
    bins_db: &[f32],
    width: usize,
    height: usize,
    sample_rate: u32,
    codec: &str,
) -> TranscodeAssessment {
    let cutoff_hz = estimate_cutoff_hz(bins_db, width, height, sample_rate);
    if width == 0 || height < 16 || sample_rate < 8000 || bins_db.len() < width * height {
        return TranscodeAssessment {
            verdict: TranscodeVerdict::Inconclusive,
            cutoff_hz,
            cliff_drop_db: 0.0,
            above_cutoff_floor_db: SPECTROGRAM_DB_FLOOR,
            hf_hole_ratio: 0.0,
            reason: "Insufficient spectral resolution to classify.".to_string(),
        };
    }

    let nyquist = sample_rate as f32 * 0.5;
    let mid_r0 = ((200.0 / nyquist) * height as f32).floor() as usize;
    let mid_r1 = (((4000.0 / nyquist) * height as f32).ceil() as usize).clamp(mid_r0 + 1, height);

    let mut active_cols = Vec::with_capacity(width);
    for col in 0..width {
        let mut mid_peak = SPECTROGRAM_DB_FLOOR;
        for r in mid_r0..mid_r1 {
            mid_peak = mid_peak.max(bins_db[r * width + col]);
        }
        if mid_peak > -68.0 {
            active_cols.push(col);
        }
    }

    if active_cols.len() < 4 {
        return TranscodeAssessment {
            verdict: TranscodeVerdict::Inconclusive,
            cutoff_hz,
            cliff_drop_db: 0.0,
            above_cutoff_floor_db: SPECTROGRAM_DB_FLOOR,
            hf_hole_ratio: 0.0,
            reason: "Track is too quiet or too short for spectral classification.".to_string(),
        };
    }

    let mut col_vals = Vec::with_capacity(active_cols.len());
    let mut row_p85 = Vec::with_capacity(height);
    for r in 0..height {
        col_vals.clear();
        for &c in &active_cols {
            col_vals.push(bins_db[r * width + c]);
        }
        col_vals.sort_by(|a, b| a.total_cmp(b));
        let p85_idx = ((col_vals.len() - 1) * 85) / 100;
        row_p85.push(col_vals[p85_idx]);
    }

    // Estimate sharpness of roll-off and floor noise strictly above cutoff.
    let hz_per_row = nyquist / height as f32;
    let gap_rows = ((400.0 / hz_per_row).round() as usize).max(1);
    let band_rows = ((1400.0 / hz_per_row).round() as usize).max(3);

    let (cliff_drop_db, above_cutoff_floor_db) = if let Some(cut) = cutoff_hz {
        let cut_row = (((cut as f32 / nyquist) * height as f32).round() as usize)
            .clamp(1, height - 1);
        let below_start = cut_row.saturating_sub(band_rows);
        let below_peak = row_p85[below_start..=cut_row]
            .iter()
            .copied()
            .fold(SPECTROGRAM_DB_FLOOR, f32::max);

        let above_start = (cut_row + gap_rows).min(height - 1);
        let above_end = (height - 1).max(above_start);
        if above_start < height - 1 {
            let mut above_slice: Vec<f32> = row_p85[above_start..above_end].to_vec();
            above_slice.sort_by(|a, b| a.total_cmp(b));
            let near_end = (above_start + band_rows).min(above_end);
            let mut near_above: Vec<f32> = row_p85[above_start..near_end].to_vec();
            near_above.sort_by(|a, b| a.total_cmp(b));
            let near_med = near_above[near_above.len() / 2];
            let far_med = above_slice[above_slice.len() / 2];
            ((below_peak - near_med).max(0.0), far_med)
        } else {
            (0.0, row_p85[height - 1])
        }
    } else {
        (0.0, SPECTROGRAM_DB_FLOOR)
    };

    // High-frequency MDCT quantization hole ratio in 13.5 kHz .. min(cutoff, 19.5 kHz).
    let hole_r0 = (((13_500.0 / nyquist) * height as f32).floor() as usize).min(height);
    let hole_cap_hz = cutoff_hz.unwrap_or(19_500).min(19_500) as f32;
    let hole_r1 = (((hole_cap_hz / nyquist) * height as f32).ceil() as usize).min(height);
    let hf_hole_ratio = if hole_r1 > hole_r0 + 2 {
        let mut loud_cols = Vec::new();
        for &c in &active_cols {
            let mut mid_peak = SPECTROGRAM_DB_FLOOR;
            for r in mid_r0..mid_r1 {
                mid_peak = mid_peak.max(bins_db[r * width + c]);
            }
            if mid_peak > -40.0 {
                loud_cols.push(c);
            }
        }
        if loud_cols.is_empty() {
            0.0
        } else {
            let mut holes = 0_usize;
            let mut total_cells = 0_usize;
            for &c in &loud_cols {
                for r in hole_r0..hole_r1 {
                    total_cells += 1;
                    if bins_db[r * width + c] < -98.0 {
                        holes += 1;
                    }
                }
            }
            if total_cells > 0 {
                holes as f32 / total_cells as f32
            } else {
                0.0
            }
        }
    } else {
        0.0
    };

    if is_lossy_codec_name(codec) {
        let msg = match cutoff_hz {
            Some(hz) => format!(
                "Native lossy codec ({codec}); spectral cutoff around {:.1} kHz.",
                hz as f32 / 1000.0
            ),
            None => format!("Native lossy codec ({codec})."),
        };
        return TranscodeAssessment {
            verdict: TranscodeVerdict::NativeLossy,
            cutoff_hz,
            cliff_drop_db,
            above_cutoff_floor_db,
            hf_hole_ratio,
            reason: msg,
        };
    }

    let Some(cut) = cutoff_hz else {
        return TranscodeAssessment {
            verdict: TranscodeVerdict::Inconclusive,
            cutoff_hz: None,
            cliff_drop_db,
            above_cutoff_floor_db,
            hf_hole_ratio,
            reason: "No clear high-frequency energy detected.".to_string(),
        };
    };

    let cut_khz = cut as f32 / 1000.0;
    if sample_rate >= 88_200
        && cut <= 23_500
        && (cliff_drop_db >= 18.0 || above_cutoff_floor_db <= -100.0)
    {
        return TranscodeAssessment {
            verdict: TranscodeVerdict::FakeHiRes,
            cutoff_hz,
            cliff_drop_db,
            above_cutoff_floor_db,
            hf_hole_ratio,
            reason: format!(
                "{} kHz stream hard-capped near {cut_khz:.1} kHz (-{cliff_drop_db:.0} dB cliff, {:.0} dBFS floor) - likely CD upsample or lossy transcode.",
                sample_rate / 1000,
                above_cutoff_floor_db
            ),
        };
    }

    if (cut < 18_500 && cliff_drop_db >= 20.0 && above_cutoff_floor_db <= -100.0)
        || (cut < 20_600 && cliff_drop_db >= 26.0 && above_cutoff_floor_db <= -104.0)
        || (cut < 20_200 && cliff_drop_db >= 20.0 && hf_hole_ratio >= 0.42 && above_cutoff_floor_db <= -96.0)
    {
        let approx_src = if cut < 16_800 {
            "~128 kbps MP3"
        } else if cut < 19_200 {
            "~192 kbps MP3 / AAC"
        } else {
            "~256-320 kbps MP3 / V0"
        };
        return TranscodeAssessment {
            verdict: TranscodeVerdict::SuspectedTranscode,
            cutoff_hz,
            cliff_drop_db,
            above_cutoff_floor_db,
            hf_hole_ratio,
            reason: format!(
                "Sharp -{cliff_drop_db:.0} dB brickwall at {cut_khz:.1} kHz ({:.0} dBFS floor above) matches {approx_src} profile.",
                above_cutoff_floor_db
            ),
        };
    }

    if cut < 19_000 {
        return TranscodeAssessment {
            verdict: TranscodeVerdict::Inconclusive,
            cutoff_hz,
            cliff_drop_db,
            above_cutoff_floor_db,
            hf_hole_ratio,
            reason: format!(
                "Limited highs (~{cut_khz:.1} kHz) with gradual slope (-{cliff_drop_db:.0} dB) or analog floor ({above_cutoff_floor_db:.0} dBFS); could be warm master, vinyl, or gentle transcode."
            ),
        };
    }

    TranscodeAssessment {
        verdict: TranscodeVerdict::LikelyLossless,
        cutoff_hz,
        cliff_drop_db,
        above_cutoff_floor_db,
        hf_hole_ratio,
        reason: format!(
            "Full spectrum extending to {cut_khz:.1} kHz without lossy brickwall signature."
        ),
    }
}

fn is_lossy_codec_name(codec: &str) -> bool {
    let up = codec.trim().to_ascii_uppercase();
    up.contains("MP3")
        || up.contains("MPEG")
        || up.contains("AAC")
        || up.contains("VORBIS")
        || up.contains("OGG")
        || up.contains("OPUS")
        || up.contains("MUSEPACK")
        || up.contains("MPC")
        || up.contains("WMA")
}

fn map_spectrum_to_rows(
    spec_buf: &[realfft::num_complex::Complex<f32>],
    max_bin: usize,
    inv_norm: f32,
    height: usize,
    dst: &mut [f32],
) {
    for (row, out_db) in dst.iter_mut().enumerate() {
        let b0 = ((row * max_bin) / height).clamp(1, max_bin);
        let b1 = (((row + 1) * max_bin) / height).max(b0 + 1).min(max_bin + 1);
        let mut max_mag = 0.0_f32;
        for bin in &spec_buf[b0..b1] {
            let m = bin.norm();
            if m > max_mag {
                max_mag = m;
            }
        }
        let db = if max_mag <= 1e-9 {
            SPECTROGRAM_DB_FLOOR
        } else {
            (20.0 * (max_mag * inv_norm).log10()).clamp(SPECTROGRAM_DB_FLOOR, SPECTROGRAM_DB_CEIL)
        };
        *out_db = db;
    }
}

fn estimate_cutoff_hz(bins_db: &[f32], width: usize, height: usize, sample_rate: u32) -> Option<u32> {
    if width == 0 || height == 0 || sample_rate < 8000 {
        return None;
    }
    let min_active_cols = (width / 10).max(2);
    let mut highest_active_row: Option<usize> = None;

    for row in 0..height {
        let row_slice = &bins_db[row * width..(row + 1) * width];
        let active = row_slice.iter().filter(|&&db| db > -80.0).count();
        if active >= min_active_cols {
            highest_active_row = Some(row);
        }
    }

    highest_active_row.map(|r| {
        let nyquist = sample_rate as f32 * 0.5;
        (((r as f32 + 0.5) / height as f32) * nyquist).round() as u32
    })
}

fn track_title(t: &Track) -> String {
    let title = t
        .tags
        .get_first("TITLE")
        .map(str::to_string)
        .unwrap_or_else(|| {
            t.path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Unknown")
                .to_string()
        });
    match t.tags.get_first("ARTIST") {
        Some(a) if !a.is_empty() => format!("{a} - {title}"),
        _ => title,
    }
}

/// Computes a streaming `width x height` STFT spectrogram (dBFS) for any local `Track`.
pub fn compute_spectrogram(
    track: &Track,
    width: usize,
    height: usize,
) -> Result<SpectrogramData, AudioError> {
    if track.is_stream() {
        return Err(AudioError::Decode(
            "Spectrogram is only supported on local audio files.".into(),
        ));
    }
    let width = width.clamp(64, 4096);
    let height = height.clamp(64, 1024);

    let mut opened = open_analysis_track(&track.path, track.start_ms)?;
    let rate = opened.rate;
    let channels = opened.channels.max(1);
    let declared_frames = if track.start_ms.is_some() || track.end_ms.is_some() {
        (track.effective_duration_ms() * rate as u64) / 1000
    } else if opened.total_frames > 0 {
        opened.total_frames
    } else {
        (track.audio.duration_ms * rate as u64) / 1000
    };

    // Aim for ~2.5 windows per display column, stepping fast on long mixes without allocating full PCM.
    let hop = if declared_frames > FFT_SIZE as u64 {
        ((declared_frames as usize).saturating_sub(FFT_SIZE) / (width * 3).max(1))
            .max(FFT_SIZE / 4)
            .max(256)
    } else {
        FFT_SIZE / 2
    };

    let mut planner = RealFftPlanner::<f32>::new();
    let r2c = planner.plan_fft_forward(FFT_SIZE);
    let mut time_buf = r2c.make_input_vec();
    let mut spec_buf = r2c.make_output_vec();
    let mut scratch = r2c.make_scratch_vec();

    let window: Vec<f32> = blackman_harris_window(FFT_SIZE);
    let inv_norm = 1.0 / (FFT_SIZE as f32 * 0.5 * 0.35875);
    let max_bin = spec_buf.len() - 1;

    let mut collector = StreamingSpecColumns::new(width, height);
    let mut col_scratch = vec![SPECTROGRAM_DB_FLOOR; height];
    let mut ring: Vec<f32> = Vec::with_capacity(FFT_SIZE * 2);
    let mut decoded_frames = 0_u64;
    let scale = 1.0 / channels as f32;

    opened.decode_range(track.start_ms, track.end_ms, "Spectrogram", |pcm| {
        if channels == 1 {
            ring.extend_from_slice(pcm);
            decoded_frames += pcm.len() as u64;
        } else {
            for frame in pcm.chunks_exact(channels) {
                let sum: f32 = frame.iter().sum();
                ring.push(sum * scale);
                decoded_frames += 1;
            }
        }
        let mut consumed = 0_usize;
        while consumed + FFT_SIZE <= ring.len() {
            for (i, dst) in time_buf.iter_mut().enumerate() {
                *dst = ring[consumed + i] * window[i];
            }
            if r2c
                .process_with_scratch(&mut time_buf, &mut spec_buf, &mut scratch)
                .is_ok()
            {
                map_spectrum_to_rows(&spec_buf, max_bin, inv_norm, height, &mut col_scratch);
                collector.push_column(&col_scratch);
            }
            consumed += hop.min(ring.len());
        }
        if consumed > 0 {
            ring.drain(..consumed);
        }
    })?;

    if decoded_frames < FFT_SIZE as u64 && ring.len() >= 256 {
        // Short audio clip (< 4096 samples): zero-pad to FFT_SIZE so short effects still render.
        ring.resize(FFT_SIZE, 0.0);
        for (i, dst) in time_buf.iter_mut().enumerate() {
            *dst = ring[i] * window[i];
        }
        if r2c
            .process_with_scratch(&mut time_buf, &mut spec_buf, &mut scratch)
            .is_ok()
        {
            map_spectrum_to_rows(&spec_buf, max_bin, inv_norm, height, &mut col_scratch);
            collector.push_column(&col_scratch);
        }
    }

    let duration_ms = if rate > 0 && decoded_frames > 0 {
        (decoded_frames * 1000) / rate as u64
    } else {
        track.effective_duration_ms()
    };
    let bins_db = collector.finish_row_major(width);
    let estimated_cutoff_hz = estimate_cutoff_hz(&bins_db, width, height, rate);
    let assessment = assess_transcode_from_grid(&bins_db, width, height, rate, &track.audio.codec);

    Ok(SpectrogramData {
        track_id: track.id,
        title: track_title(track),
        codec: track.audio.codec.clone(),
        sample_rate: rate,
        channels: channels as u16,
        bit_depth: track.audio.bit_depth,
        bitrate_kbps: track.audio.bitrate_kbps,
        duration_ms,
        width,
        height,
        db_floor: SPECTROGRAM_DB_FLOOR,
        db_ceil: SPECTROGRAM_DB_CEIL,
        bins_db,
        estimated_cutoff_hz,
        assessment,
    })
}

fn blackman_harris_window(len: usize) -> Vec<f32> {
    let n = len as f64;
    (0..len)
        .map(|i| {
            let p = (std::f64::consts::TAU * i as f64) / n;
            (0.35875 - 0.48829 * p.cos() + 0.14128 * (2.0 * p).cos() - 0.01168 * (3.0 * p).cos())
                as f32
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spectrogram_places_8khz_sine_peak_and_reports_silence_without_cutoff() {
        let sr = 44_100_u32;
        let secs = 2_usize;
        let mono: Vec<f32> = (0..sr as usize * secs)
            .map(|i| {
                ((std::f64::consts::TAU * 8_000.0 * i as f64 / sr as f64).sin() * 0.5) as f32
            })
            .collect();

        let (bins, cutoff) = compute_spectrogram_from_mono(&mono, sr, 256, 256).unwrap();
        assert_eq!(bins.len(), 256 * 256);

        let cutoff_hz = cutoff.expect("tone cutoff should be detected");
        assert!(
            (7_500..=8_500).contains(&cutoff_hz),
            "expected ~8 kHz cutoff, got {cutoff_hz}"
        );

        let mid_col = 128_usize;
        let mut best_row = 0_usize;
        let mut best_db = f32::NEG_INFINITY;
        for r in 0..256 {
            let db = bins[r * 256 + mid_col];
            if db > best_db {
                best_db = db;
                best_row = r;
            }
        }
        let peak_hz = (best_row as f32 + 0.5) / 256.0 * (sr as f32 * 0.5);
        assert!(
            (peak_hz - 8_000.0).abs() < 300.0,
            "expected peak near 8000 Hz, got {peak_hz}"
        );

        let silence = vec![0.0_f32; sr as usize * secs];
        let (_sbins, s_cutoff) = compute_spectrogram_from_mono(&silence, sr, 128, 128).unwrap();
        assert_eq!(s_cutoff, None);
    }

    #[test]
    fn transcode_assessment_distinguishes_full_band_brickwall_fake_hires_and_warm_master() {
        let w = 64_usize;
        let h = 256_usize;

        // 1. Full-band lossless 44.1 kHz
        let mut full = vec![-38.0_f32; w * h];
        for r in 0..h {
            if r > 246 {
                for c in 0..w {
                    full[r * w + c] = -60.0;
                }
            }
        }
        let res_full = assess_transcode_from_grid(&full, w, h, 44_100, "FLAC");
        assert_eq!(res_full.verdict, TranscodeVerdict::LikelyLossless);

        // 2. Hard 16 kHz brickwall in 44.1 kHz FLAC (128k MP3 transcode signature)
        let cut_16k = ((16_000.0 / 22_050.0) * h as f32).round() as usize;
        let mut mp3_128 = vec![-118.0_f32; w * h];
        for r in 0..=cut_16k {
            for c in 0..w {
                mp3_128[r * w + c] = -42.0;
            }
        }
        let res_transcode = assess_transcode_from_grid(&mp3_128, w, h, 44_100, "FLAC");
        assert_eq!(res_transcode.verdict, TranscodeVerdict::SuspectedTranscode);

        // 3. 96 kHz Hi-Res capped at 21 kHz
        let cut_21k_96 = ((21_000.0 / 48_000.0) * h as f32).round() as usize;
        let mut fake_hr = vec![-116.0_f32; w * h];
        for r in 0..=cut_21k_96 {
            for c in 0..w {
                fake_hr[r * w + c] = -40.0;
            }
        }
        let res_hr = assess_transcode_from_grid(&fake_hr, w, h, 96_000, "FLAC");
        assert_eq!(res_hr.verdict, TranscodeVerdict::FakeHiRes);

        // 4. Gentle warm master with gradual roll-off & analog noise floor above cutoff -> Inconclusive
        let mut warm = vec![-90.0_f32; w * h];
        for r in 0..h {
            let hz = (r as f32 / h as f32) * 22_050.0;
            let db = if hz < 14_000.0 {
                -45.0
            } else if hz < 17_500.0 {
                -45.0 - ((hz - 14_000.0) / 3_500.0) * 38.0
            } else {
                -88.0
            };
            for c in 0..w {
                warm[r * w + c] = db;
            }
        }
        let res_warm = assess_transcode_from_grid(&warm, w, h, 44_100, "FLAC");
        assert_eq!(res_warm.verdict, TranscodeVerdict::Inconclusive);
    }
}
