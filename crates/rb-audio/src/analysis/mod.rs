mod dynamic_range;
mod replay_gain;
mod waveform;

pub use dynamic_range::{
    AlbumDrSummary, TrackDrResult, analyze_album_dr, compute_dr_from_samples,
    compute_track_dr_range,
};
pub use replay_gain::{TrackReplayGainUpdate, scan_album_replay_gain, scan_replay_gain};
pub use waveform::{compute_waveform_peaks, compute_waveform_peaks_range};

use crate::{AudioError, opus_codec};
use std::fs::File;
use std::path::Path;
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::Time;
use tracing::{debug, warn};

pub(crate) struct OpenedAnalysisTrack {
    pub(crate) reader: Box<dyn FormatReader>,
    pub(crate) decoder: Box<dyn AudioDecoder>,
    pub(crate) track_idx: u32,
    pub(crate) rate: u32,
    pub(crate) channels: usize,
    pub(crate) total_frames: u64,
}

pub(crate) fn open_symphonia_track(
    path: &Path,
    start_ms: Option<u64>,
) -> Result<OpenedAnalysisTrack, AudioError> {
    let file = File::open(path)?;
    let mss = MediaSourceStream::new(Box::new(file) as Box<dyn MediaSource>, Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let mut reader = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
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

    let rate = params
        .sample_rate
        .ok_or_else(|| AudioError::Decode("missing audio sample rate".into()))?;
    let channels = params
        .channels
        .as_ref()
        .map(|c| c.count())
        .filter(|&c| c > 0)
        .ok_or_else(|| AudioError::Decode("missing audio channel layout".into()))?;
    let decoder = opus_codec::get_codecs()
        .make_audio_decoder(&params, &AudioDecoderOptions::default())
        .map_err(|e| AudioError::Decode(e.to_string()))?;

    if let Some(start_offset) = start_ms
        && start_offset > 0
    {
        match Time::try_from_secs_f64(start_offset as f64 / 1000.0) {
            Some(time) => {
                if let Err(e) = reader.seek(
                    SeekMode::Accurate,
                    SeekTo::Time {
                        time,
                        track_id: Some(track_idx),
                    },
                ) {
                    warn!(
                        "Analysis seek to {start_offset} ms failed for {}: {e}",
                        path.display()
                    );
                }
            }
            None => {
                warn!(
                    "Invalid analysis start timestamp ({start_offset} ms) for {}",
                    path.display()
                );
            }
        }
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

/// Decodes all packets within `[start_ms, end_ms)` of `opened`, invoking `on_pcm` with each interleaved f32 buffer.
pub(crate) fn decode_symphonia_range(
    opened: &mut OpenedAnalysisTrack,
    path: &Path,
    start_ms: Option<u64>,
    end_ms: Option<u64>,
    context: &str,
    mut on_pcm: impl FnMut(&[f32]),
) -> Result<(), AudioError> {
    let mut pcm = Vec::new();
    let start_offset = start_ms.unwrap_or(0);
    let mut frames_seen = (start_offset * opened.rate as u64) / 1000;

    loop {
        let pkt = match opened.reader.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(SymphoniaError::ResetRequired) => {
                opened.decoder.reset();
                continue;
            }
            Err(e) => {
                warn!("{context} demux error for {}: {e}", path.display());
                break;
            }
        };
        if pkt.track_id != opened.track_idx {
            continue;
        }
        if let Some(end) = end_ms
            && (frames_seen * 1000) / opened.rate.max(1) as u64 >= end
        {
            break;
        }
        match opened.decoder.decode(&pkt) {
            Ok(decoded) => {
                frames_seen += decoded.frames() as u64;
                pcm.clear();
                decoded.copy_to_vec_interleaved(&mut pcm);
                on_pcm(&pcm);
            }
            Err(SymphoniaError::DecodeError(msg)) => {
                debug!(
                    "{context} skipping corrupted packet in {}: {msg}",
                    path.display()
                );
            }
            Err(e) => return Err(AudioError::Decode(e.to_string())),
        }
    }

    Ok(())
}

