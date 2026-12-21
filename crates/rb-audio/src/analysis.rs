use crate::{AudioError, opus_codec};
use ebur128::{EbuR128, Mode};
use rayon::prelude::*;
use rb_core::{Track, TrackId};
use std::fs::File;
use std::io::Write;
use std::path::Path;
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::Time;

#[derive(Debug, Clone)]
pub struct TrackReplayGainUpdate {
    pub track_id: TrackId,
    pub track_gain_db: f32,
    pub track_peak: f32,
    pub album_gain_db: Option<f32>,
    pub album_peak: Option<f32>,
}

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
}

fn to_dbfs(amp: f32) -> f32 {
    20.0 * amp.max(1e-7).log10()
}

/// Computes Dynamic Range (TT-DR style: top-20% 3-second block RMS vs 2nd peak) for interleaved f32 PCM.
pub fn compute_dr_from_samples(
    samples: &[f32],
    channels: usize,
    sample_rate: u32,
) -> Option<(u8, f32, f32, f32)> {
    let ch = channels.max(1);
    let block_frames = (sample_rate.max(8000) as usize * 3).max(1);
    let total_frames = samples.len() / ch;
    if total_frames == 0 {
        return None;
    }

    let mut ch_rms_blocks: Vec<Vec<f32>> = vec![Vec::new(); ch];
    let mut ch_peak_blocks: Vec<Vec<f32>> = vec![Vec::new(); ch];

    let mut frame_start = 0;
    while frame_start < total_frames {
        let frame_end = (frame_start + block_frames).min(total_frames);
        let frames_in_block = frame_end - frame_start;
        // Skip very short trailing fragments if at least one full block already exists.
        if !ch_rms_blocks[0].is_empty() && frames_in_block < (sample_rate as usize / 2).max(1) {
            break;
        }
        let mut sum_sq = vec![0.0_f64; ch];
        let mut peak = vec![0.0_f32; ch];
        for f in frame_start..frame_end {
            let base = f * ch;
            for c in 0..ch {
                let s = samples[base + c];
                let abs = s.abs();
                if abs > peak[c] {
                    peak[c] = abs;
                }
                sum_sq[c] += (s as f64) * (s as f64);
            }
        }
        for c in 0..ch {
            // AES17 sine-referenced RMS (+3.01 dB so a 0 dBFS sine wave yields DR = 0).
            let rms = ((2.0 * sum_sq[c]) / frames_in_block as f64).sqrt() as f32;
            ch_rms_blocks[c].push(rms);
            ch_peak_blocks[c].push(peak[c]);
        }
        frame_start = frame_end;
    }

    let mut dr_sum = 0.0_f32;
    let mut rms_db_sum = 0.0_f32;
    let mut peak_db_max = f32::NEG_INFINITY;

    for c in 0..ch {
        let rms_list = &mut ch_rms_blocks[c];
        let peak_list = &mut ch_peak_blocks[c];
        if rms_list.is_empty() {
            return None;
        }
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

    let dr_exact = dr_sum / ch as f32;
    let dr_score = dr_exact.round().clamp(0.0, 40.0) as u8;
    Some((dr_score, dr_exact, rms_db_sum / ch as f32, peak_db_max))
}

/// Computes Dynamic Range metrics for a single track (supporting optional CUE time bounds).
pub fn compute_track_dr_range(
    track: &Track,
) -> Result<TrackDrResult, AudioError> {
    let mut opened = open_symphonia_track(&track.path, track.start_ms)?;
    let mut all_pcm: Vec<f32> = Vec::new();
    let mut pcm: Vec<f32> = Vec::new();
    let start_offset = track.start_ms.unwrap_or(0);
    let mut frames_seen = (start_offset * opened.rate as u64) / 1000;

    while let Ok(Some(pkt)) = opened.reader.next_packet() {
        if pkt.track_id != opened.track_idx {
            continue;
        }
        if let Some(end) = track.end_ms
            && (frames_seen * 1000) / opened.rate.max(1) as u64 >= end
        {
            break;
        }
        if let Ok(decoded) = opened.decoder.decode(&pkt) {
            frames_seen += decoded.frames() as u64;
            pcm.clear();
            decoded.copy_to_vec_interleaved(&mut pcm);
            all_pcm.extend_from_slice(&pcm);
        }
    }

    let (dr_score, dr_exact, rms_top20_dbfs, peak_dbfs) =
        compute_dr_from_samples(&all_pcm, opened.channels, opened.rate)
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
pub fn analyze_album_dr(tracks: &[Track]) -> Result<AlbumDrSummary, AudioError> {
    if tracks.is_empty() {
        return Err(AudioError::Decode("no tracks selected for DR analysis".into()));
    }
    let results: Vec<Result<TrackDrResult, AudioError>> =
        tracks.par_iter().map(compute_track_dr_range).collect();
    let mut ok = Vec::with_capacity(results.len());
    for r in results {
        ok.push(r?);
    }
    let album_dr_exact = ok.iter().map(|r| r.dr_exact).sum::<f32>() / ok.len() as f32;
    let album_dr = album_dr_exact.round().clamp(0.0, 40.0) as u8;
    Ok(AlbumDrSummary {
        album_dr,
        album_dr_exact,
        tracks: ok,
    })
}

struct OpenedAnalysisTrack {
    reader: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_idx: u32,
    rate: u32,
    channels: usize,
    total_frames: u64,
}

fn open_symphonia_track(path: &Path, start_ms: Option<u64>) -> Result<OpenedAnalysisTrack, AudioError> {
    let file = File::open(path)?;
    let mss = MediaSourceStream::new(Box::new(file) as Box<dyn MediaSource>, Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let mut reader = symphonia::default::get_probe()
        .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
        .map_err(|e| AudioError::Decode(e.to_string()))?;

    let (track_idx, params, total_frames) = {
        let st = reader
            .default_track(TrackType::Audio)
            .ok_or_else(|| AudioError::Decode("no audio track".into()))?;
        let p = match &st.codec_params {
            Some(CodecParameters::Audio(p)) => p.clone(),
            _ => return Err(AudioError::Decode("missing audio params".into())),
        };
        (st.id, p, st.num_frames.unwrap_or(0))
    };

    let rate = params.sample_rate.unwrap_or(44100);
    let channels = params.channels.as_ref().map(|c| c.count()).unwrap_or(2).max(1);
    let decoder = opus_codec::get_codecs()
        .make_audio_decoder(&params, &AudioDecoderOptions::default())
        .map_err(|e| AudioError::Decode(e.to_string()))?;

    if let Some(start_offset) = start_ms
        && start_offset > 0
    {
        let time = Time::try_from_secs_f64(start_offset as f64 / 1000.0).unwrap_or_default();
        let _ = reader.seek(
            SeekMode::Accurate,
            SeekTo::Time {
                time,
                track_id: Some(track_idx),
            },
        );
    }

    Ok(OpenedAnalysisTrack {
        reader,
        decoder,
        track_idx,
        rate,
        channels,
        total_frames,
    })
}

fn analyze_track_ebu(
    path: &Path,
    start_ms: Option<u64>,
    end_ms: Option<u64>,
) -> Result<(EbuR128, f32, f32), AudioError> {
    let mut opened = open_symphonia_track(path, start_ms)?;
    let channels_u32 = opened.channels as u32;
    let mut ebu = EbuR128::new(channels_u32, opened.rate, Mode::I | Mode::TRUE_PEAK)
        .map_err(|e| AudioError::Decode(e.to_string()))?;
    let mut pcm = Vec::new();
    let start_offset = start_ms.unwrap_or(0);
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
            let _ = ebu.add_frames_f32(&pcm);
        }
    }

    let lufs = ebu
        .loudness_global()
        .map_err(|e| AudioError::Decode(e.to_string()))?;
    let gain_db = (-18.0 - lufs) as f32;
    let mut peak = 0.0_f32;
    for ch in 0..channels_u32 {
        if let Ok(p) = ebu.true_peak(ch) {
            peak = peak.max(p as f32);
        }
    }
    Ok((ebu, gain_db, peak))
}

/// Scans an audio file with EBU R128 and returns `(replaygain_track_gain_db, track_peak)`.
pub fn scan_replay_gain(path: &Path) -> Result<(f32, f32), AudioError> {
    let (_, gain, peak) = analyze_track_ebu(path, None, None)?;
    Ok((gain, peak))
}

/// Scans a collection of tracks as one album (computing both per-track and shared album ReplayGain).
pub fn scan_album_replay_gain(tracks: &[Track]) -> Result<Vec<TrackReplayGainUpdate>, AudioError> {
    let mut analyzers = Vec::with_capacity(tracks.len());
    let mut track_results = Vec::with_capacity(tracks.len());
    let mut album_peak = 0.0_f32;

    for t in tracks {
        let (ebu, gain, peak) = analyze_track_ebu(&t.path, t.start_ms, t.end_ms)?;
        album_peak = album_peak.max(peak);
        analyzers.push(ebu);
        track_results.push((t.id, gain, peak));
    }

    let album_lufs = EbuR128::loudness_global_multiple(analyzers.iter())
        .map_err(|e| AudioError::Decode(e.to_string()))?;
    let album_gain = (-18.0 - album_lufs) as f32;

    Ok(track_results
        .into_iter()
        .map(|(track_id, track_gain_db, track_peak)| TrackReplayGainUpdate {
            track_id,
            track_gain_db,
            track_peak,
            album_gain_db: Some(album_gain),
            album_peak: Some(album_peak),
        })
        .collect())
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
    let mut frame_peaks = Vec::new();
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
                    frame_peaks.push(frame.iter().map(|s| s.abs()).fold(0.0_f32, f32::max));
                }
            }
        }
        if !frame_peaks.is_empty() {
            let total = frame_peaks.len();
            for (i, &amp) in frame_peaks.iter().enumerate() {
                let b = (i * buckets) / total;
                if b < buckets && amp > out[b] {
                    out[b] = amp;
                }
            }
        }
    }

    Ok(out)
}

/// Decodes an audio file and writes a standard 16-bit PCM WAV stream to `writer`.
pub fn stream_as_wav(path: &Path, writer: &mut impl Write) -> Result<(u32, u16), AudioError> {
    let mut opened = open_symphonia_track(path, None)?;
    let channels = opened.channels as u16;
    let rate = opened.rate;

    let data_bytes = (opened.total_frames * channels as u64 * 2).min(u32::MAX as u64 - 36) as u32;
    let riff_size = if opened.total_frames > 0 { 36 + data_bytes } else { u32::MAX };
    let data_chunk_size = if opened.total_frames > 0 { data_bytes } else { u32::MAX };

    writer.write_all(b"RIFF")?;
    writer.write_all(&riff_size.to_le_bytes())?;
    writer.write_all(b"WAVEfmt ")?;
    writer.write_all(&16_u32.to_le_bytes())?;
    writer.write_all(&1_u16.to_le_bytes())?;
    writer.write_all(&channels.to_le_bytes())?;
    writer.write_all(&rate.to_le_bytes())?;
    writer.write_all(&(rate * channels as u32 * 2).to_le_bytes())?;
    writer.write_all(&(channels * 2).to_le_bytes())?;
    writer.write_all(&16_u16.to_le_bytes())?;
    writer.write_all(b"data")?;
    writer.write_all(&data_chunk_size.to_le_bytes())?;

    let mut pcm: Vec<f32> = Vec::new();
    let mut bytes_buf = Vec::new();
    while let Ok(Some(pkt)) = opened.reader.next_packet() {
        if pkt.track_id != opened.track_idx {
            continue;
        }
        if let Ok(decoded) = opened.decoder.decode(&pkt) {
            pcm.clear();
            decoded.copy_to_vec_interleaved(&mut pcm);
            bytes_buf.clear();
            bytes_buf.reserve(pcm.len() * 2);
            for &s in &pcm {
                let sample = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                bytes_buf.extend_from_slice(&sample.to_le_bytes());
            }
            writer.write_all(&bytes_buf)?;
        }
    }
    writer.flush()?;
    Ok((rate, channels))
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
}

