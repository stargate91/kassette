use super::open_analysis_track;
use super::transcode::{TranscodeAssessment, assess_transcode_from_grid, estimate_cutoff_hz};
use crate::AudioError;
use rb_core::{Track, TrackId};
use realfft::{RealFftPlanner, RealToComplex};
use std::sync::Arc;

pub const SPECTROGRAM_DB_FLOOR: f32 = -120.0;
pub const SPECTROGRAM_DB_CEIL: f32 = 0.0;
const FFT_SIZE: usize = 4096;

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
            let src_end = (((out_col + 1) * total_cols) / target_width)
                .max(src_start + 1)
                .min(total_cols);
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

/// Shared streaming Blackman-Harris STFT processor used by both slice and track pipelines.
struct StreamingSpectrogram {
    width: usize,
    height: usize,
    hop: usize,
    r2c: Arc<dyn RealToComplex<f32>>,
    time_buf: Vec<f32>,
    spec_buf: Vec<realfft::num_complex::Complex<f32>>,
    scratch: Vec<realfft::num_complex::Complex<f32>>,
    window: Vec<f32>,
    inv_norm: f32,
    max_bin: usize,
    collector: StreamingSpecColumns,
    col_scratch: Vec<f32>,
    ring: Vec<f32>,
    decoded_frames: u64,
}

impl StreamingSpectrogram {
    fn new(width: usize, height: usize, hop: usize) -> Self {
        let mut planner = RealFftPlanner::<f32>::new();
        let r2c = planner.plan_fft_forward(FFT_SIZE);
        let time_buf = r2c.make_input_vec();
        let spec_buf = r2c.make_output_vec();
        let scratch = r2c.make_scratch_vec();
        let max_bin = spec_buf.len() - 1;
        Self {
            width,
            height,
            hop,
            r2c,
            time_buf,
            spec_buf,
            scratch,
            window: blackman_harris_window(FFT_SIZE),
            inv_norm: 1.0 / (FFT_SIZE as f32 * 0.5 * 0.35875),
            max_bin,
            collector: StreamingSpecColumns::new(width, height),
            col_scratch: vec![SPECTROGRAM_DB_FLOOR; height],
            ring: Vec::with_capacity(FFT_SIZE * 2),
            decoded_frames: 0,
        }
    }

    fn process_window(&mut self, samples: &[f32]) -> Result<(), String> {
        for (i, dst) in self.time_buf.iter_mut().enumerate() {
            *dst = samples[i] * self.window[i];
        }
        self.r2c
            .process_with_scratch(&mut self.time_buf, &mut self.spec_buf, &mut self.scratch)
            .map_err(|e| format!("Spectrogram FFT process_window failed: {e}"))?;
        map_spectrum_to_rows(
            &self.spec_buf,
            self.max_bin,
            self.inv_norm,
            self.height,
            &mut self.col_scratch,
        );
        self.collector.push_column(&self.col_scratch);
        Ok(())
    }

    fn push_interleaved(&mut self, pcm: &[f32], channels: usize) -> Result<(), String> {
        let ch = channels.max(1);
        if ch == 1 {
            self.ring.extend_from_slice(pcm);
            self.decoded_frames += pcm.len() as u64;
        } else {
            let scale = 1.0 / ch as f32;
            for frame in pcm.chunks_exact(ch) {
                let sum: f32 = frame.iter().sum();
                self.ring.push(sum * scale);
                self.decoded_frames += 1;
            }
        }
        let mut consumed = 0_usize;
        while consumed + FFT_SIZE <= self.ring.len() {
            for (i, dst) in self.time_buf.iter_mut().enumerate() {
                *dst = self.ring[consumed + i] * self.window[i];
            }
            self.r2c
                .process_with_scratch(&mut self.time_buf, &mut self.spec_buf, &mut self.scratch)
                .map_err(|e| format!("Spectrogram FFT push_interleaved failed: {e}"))?;
            map_spectrum_to_rows(
                &self.spec_buf,
                self.max_bin,
                self.inv_norm,
                self.height,
                &mut self.col_scratch,
            );
            self.collector.push_column(&self.col_scratch);
            consumed += self.hop.min(self.ring.len());
        }
        if consumed > 0 {
            self.ring.drain(..consumed);
        }
        Ok(())
    }

    fn pad_short_tail_if_needed(&mut self) -> Result<(), String> {
        if self.decoded_frames < FFT_SIZE as u64 && self.ring.len() >= 256 {
            self.ring.resize(FFT_SIZE, 0.0);
            let tail = std::mem::take(&mut self.ring);
            self.process_window(&tail)?;
        }
        Ok(())
    }

    fn finish(self, sample_rate: u32) -> (Vec<f32>, Option<u32>) {
        let width = self.width;
        let height = self.height;
        let bins_db = self.collector.finish_row_major(width);
        let cutoff = estimate_cutoff_hz(&bins_db, width, height, sample_rate);
        (bins_db, cutoff)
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

    let mut stft = StreamingSpectrogram::new(width, height, hop);
    let mut pos = 0_usize;
    while pos + FFT_SIZE <= mono.len() {
        if stft.process_window(&mono[pos..pos + FFT_SIZE]).is_err() {
            return None;
        }
        pos += hop;
    }

    Some(stft.finish(sample_rate))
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

    let mut stft = StreamingSpectrogram::new(width, height, hop);
    let mut fft_err: Option<String> = None;
    opened.decode_range(track.start_ms, track.end_ms, "Spectrogram", |pcm| {
        if fft_err.is_none()
            && let Err(e) = stft.push_interleaved(pcm, channels)
        {
            fft_err = Some(e);
        }
    })?;
    if let Some(e) = fft_err {
        return Err(AudioError::Decode(e));
    }
    stft.pad_short_tail_if_needed().map_err(AudioError::Decode)?;
    if stft.decoded_frames == 0 {
        return Err(AudioError::Decode(format!(
            "No audio frames decoded for spectrogram of {}",
            track.path.display()
        )));
    }

    let duration_ms = (stft.decoded_frames * 1000) / rate.max(1) as u64;
    let (bins_db, estimated_cutoff_hz) = stft.finish(rate);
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
}
