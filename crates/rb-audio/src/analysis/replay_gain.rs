use super::open_analysis_track;
use crate::AudioError;
use ebur128::{EbuR128, Mode};
use rayon::prelude::*;
use rb_core::{Track, TrackId};
use std::path::Path;

#[derive(Debug, Clone)]
pub struct TrackReplayGainUpdate {
    pub track_id: TrackId,
    pub track_gain_db: f32,
    pub track_peak: f32,
    pub album_gain_db: Option<f32>,
    pub album_peak: Option<f32>,
}

fn analyze_track_ebu(
    path: &Path,
    start_ms: Option<u64>,
    end_ms: Option<u64>,
) -> Result<(EbuR128, f32, f32), AudioError> {
    let mut opened = open_analysis_track(path, start_ms)?;
    let channels_u32 = opened.channels as u32;
    let mut ebu = EbuR128::new(channels_u32, opened.rate, Mode::I | Mode::TRUE_PEAK)
        .map_err(|e| AudioError::Decode(e.to_string()))?;

    let mut feed_err: Option<AudioError> = None;
    opened.decode_range(start_ms, end_ms, "ReplayGain", |pcm| {
        if feed_err.is_none()
            && let Err(e) = ebu.add_frames_f32(pcm)
        {
            feed_err = Some(AudioError::Decode(format!(
                "EBU R128 frame accumulation error for {}: {e}",
                path.display()
            )));
        }
    })?;
    if let Some(err) = feed_err {
        return Err(err);
    }

    let lufs = ebu
        .loudness_global()
        .map_err(|e| AudioError::Decode(e.to_string()))?;
    let gain_db = (-18.0 - lufs) as f32;
    let mut peak = 0.0_f32;
    for ch in 0..channels_u32 {
        let p = ebu.true_peak(ch).map_err(|e| {
            AudioError::Decode(format!(
                "EBU R128 true_peak failed on channel {ch} for {}: {e}",
                path.display()
            ))
        })?;
        peak = peak.max(p as f32);
    }
    Ok((ebu, gain_db, peak))
}

/// Scans an audio file with EBU R128 and returns `(replaygain_track_gain_db, track_peak)`.
pub fn scan_replay_gain(path: &Path) -> Result<(f32, f32), AudioError> {
    let (_, gain, peak) = analyze_track_ebu(path, None, None)?;
    Ok((gain, peak))
}

/// Scans a collection of tracks as one album in parallel (computing per-track and shared album ReplayGain).
pub fn scan_album_replay_gain(tracks: &[Track]) -> Result<Vec<TrackReplayGainUpdate>, AudioError> {
    if tracks.is_empty() {
        return Ok(Vec::new());
    }
    let per_track: Vec<Result<(TrackId, EbuR128, f32, f32), AudioError>> = tracks
        .par_iter()
        .map(|t| {
            let (ebu, gain, peak) = analyze_track_ebu(&t.path, t.start_ms, t.end_ms)?;
            Ok((t.id, ebu, gain, peak))
        })
        .collect();

    let mut analyzers = Vec::with_capacity(tracks.len());
    let mut track_results = Vec::with_capacity(tracks.len());
    let mut album_peak = 0.0_f32;

    for item in per_track {
        let (tid, ebu, gain, peak) = item?;
        album_peak = album_peak.max(peak);
        analyzers.push(ebu);
        track_results.push((tid, gain, peak));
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

