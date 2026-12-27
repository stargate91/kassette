mod replay_gain;
mod spectrogram;
mod transcode;
mod waveform;

pub use replay_gain::{TrackReplayGainUpdate, scan_album_replay_gain, scan_replay_gain};
pub use spectrogram::{
    SPECTROGRAM_DB_CEIL, SPECTROGRAM_DB_FLOOR, SpectrogramData, compute_spectrogram,
    compute_spectrogram_from_mono,
};
pub use transcode::{TranscodeAssessment, TranscodeVerdict, assess_transcode_from_grid};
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

