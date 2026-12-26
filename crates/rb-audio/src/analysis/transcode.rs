use super::spectrogram::SPECTROGRAM_DB_FLOOR;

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

pub(super) fn estimate_cutoff_hz(
    bins_db: &[f32],
    width: usize,
    height: usize,
    sample_rate: u32,
) -> Option<u32> {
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

#[cfg(test)]
mod tests {
    use super::*;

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

