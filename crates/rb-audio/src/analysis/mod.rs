mod bit_compare;
mod bpm;
mod dynamic_range;
mod replay_gain;
mod verify;
mod waveform;

pub use bit_compare::{BitCompareResult, BitCompareStatus, SampleDiffStats, bit_compare_tracks};
pub use bpm::{BpmRange, TrackBpmUpdate, detect_bpm_for_track, detect_bpm_from_mono, scan_bpm_tracks};
pub use dynamic_range::{
    AlbumDrSummary, TrackDrResult, analyze_album_dr, compute_dr_from_samples,
    compute_track_dr_range,
};
pub use replay_gain::{TrackReplayGainUpdate, scan_album_replay_gain, scan_replay_gain};
pub use verify::{TrackVerifyResult, VerifyStatus, VerifySummary, verify_tracks};
pub use waveform::compute_waveform_peaks_range;

use crate::AudioError;
use crate::decoder::TrackPcmStream;
use std::path::Path;

pub(crate) fn open_analysis_track(
    path: &Path,
    start_ms: Option<u64>,
) -> Result<TrackPcmStream, AudioError> {
    TrackPcmStream::open(path, start_ms)
}

