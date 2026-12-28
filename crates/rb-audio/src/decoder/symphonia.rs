use crate::{AudioError, opus_codec};
use std::fs::File;
use std::path::{Path, PathBuf};
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS;
use symphonia::core::codecs::audio::{
    AudioCodecParameters, AudioDecoder, AudioDecoderOptions,
};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::Time;
use tracing::{debug, warn};

fn map_symphonia_err(e: SymphoniaError) -> AudioError {
    match e {
        SymphoniaError::Unsupported(msg) => AudioError::UnsupportedNative(msg.to_string()),
        SymphoniaError::IoError(io) => AudioError::Io(io),
        other => AudioError::Decode(other.to_string()),
    }
}

fn open_reader_and_audio_params(
    mss: MediaSourceStream<'static>,
    path: &Path,
) -> Result<(Box<dyn FormatReader>, u32, AudioCodecParameters, u64, u32, usize), AudioError> {
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let reader = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(map_symphonia_err)?;

    let (track_idx, audio_params, total_frames) = {
        let st = reader
            .default_track(TrackType::Audio)
            .ok_or_else(|| AudioError::Decode("no audio track found".into()))?;
        let params = match &st.codec_params {
            Some(CodecParameters::Audio(p)) => p.clone(),
            _ => return Err(AudioError::Decode("missing audio codec parameters".into())),
        };
        (st.id, params, st.num_frames.unwrap_or(0))
    };

    let src_rate = audio_params
        .sample_rate
        .ok_or_else(|| AudioError::Decode("missing audio sample rate".into()))?;
    let src_channels = audio_params
        .channels
        .as_ref()
        .map(|c| c.count())
        .filter(|&c| c > 0)
        .ok_or_else(|| AudioError::Decode("missing audio channel layout".into()))?;

    Ok((reader, track_idx, audio_params, total_frames, src_rate, src_channels))
}

pub(super) struct SymphoniaDecoder {
    path: PathBuf,
    reader: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_idx: u32,
    src_channels: usize,
    total_frames: u64,
    pcm_scratch: Vec<f32>,
    skipped_corrupt_packets: u64,
    decoded_any: bool,
}

impl SymphoniaDecoder {
    pub(super) fn open_path(
        path: &Path,
        start_offset_ms: u64,
    ) -> Result<(Self, u32, usize), AudioError> {
        let file = File::open(path)?;
        let mss = MediaSourceStream::new(
            Box::new(file) as Box<dyn MediaSource>,
            MediaSourceStreamOptions {
                buffer_len: 256 * 1024,
            },
        );
        Self::open_source(mss, path, start_offset_ms)
    }

    pub(super) fn open_source(
        mss: MediaSourceStream<'static>,
        path: &Path,
        start_offset_ms: u64,
    ) -> Result<(Self, u32, usize), AudioError> {
        Self::open_source_with_options(mss, path, start_offset_ms, true)
    }

    pub(super) fn open_source_with_options(
        mss: MediaSourceStream<'static>,
        path: &Path,
        start_offset_ms: u64,
        prefer_ffmpeg_opus: bool,
    ) -> Result<(Self, u32, usize), AudioError> {
        let (mut reader, track_idx, audio_params, total_frames, src_rate, src_channels) =
            open_reader_and_audio_params(mss, path)?;

        if prefer_ffmpeg_opus
            && audio_params.codec == CODEC_ID_OPUS
            && rb_core::tools::find_existing_tool_binary("ffmpeg", None).is_some()
        {
            return Err(AudioError::UnsupportedNative(
                "prefer FFmpeg libopus decoder for Opus stream".into(),
            ));
        }

        let decoder = opus_codec::get_codecs()
            .make_audio_decoder(&audio_params, &AudioDecoderOptions::default())
            .map_err(map_symphonia_err)?;

        if start_offset_ms > 0 {
            let time = Time::try_from_secs_f64(start_offset_ms as f64 / 1000.0).ok_or_else(|| {
                warn!(
                    "Invalid CUE start timestamp ({start_offset_ms} ms) for {}",
                    path.display()
                );
                AudioError::Decode(format!("Invalid CUE start timestamp {start_offset_ms} ms"))
            })?;
            reader
                .seek(
                    SeekMode::Accurate,
                    SeekTo::Time {
                        time,
                        track_id: Some(track_idx),
                    },
                )
                .map_err(|e| {
                    warn!(
                        "Initial CUE seek to {start_offset_ms} ms failed for {}: {e}",
                        path.display()
                    );
                    AudioError::Decode(format!(
                        "Initial CUE seek to {start_offset_ms} ms failed: {e}"
                    ))
                })?;
        }
        debug!(
            "Opened Symphonia decoder: {} ({} Hz, {} ch)",
            path.display(),
            src_rate,
            src_channels
        );

        Ok((
            Self {
                path: path.to_path_buf(),
                reader,
                decoder,
                track_idx,
                src_channels,
                total_frames,
                pcm_scratch: Vec::new(),
                skipped_corrupt_packets: 0,
                decoded_any: false,
            },
            src_rate,
            src_channels,
        ))
    }

    pub(super) fn total_frames(&self) -> u64 {
        self.total_frames
    }

    pub(super) fn seek_ms(&mut self, abs_ms: u64) -> bool {
        let Some(time) = Time::try_from_secs_f64(abs_ms as f64 / 1000.0) else {
            warn!(
                "Invalid Symphonia seek timestamp ({abs_ms} ms) for {}",
                self.path.display()
            );
            return false;
        };
        match self.reader.seek(
            SeekMode::Accurate,
            SeekTo::Time {
                time,
                track_id: Some(self.track_idx),
            },
        ) {
            Ok(_) => {
                self.decoder.reset();
                true
            }
            Err(e) => {
                warn!(
                    "Symphonia seek to {abs_ms} ms failed for {}: {e}",
                    self.path.display()
                );
                false
            }
        }
    }

    /// Decodes the next non-empty packet as interleaved native-channel f32 frames into `dst`.
    /// Returns `Ok(Some(frames))` when samples were decoded, or `Ok(None)` on EOF.
    pub(super) fn read_native_into(&mut self, dst: &mut Vec<f32>) -> Result<Option<u64>, AudioError> {
        loop {
            let packet = match self.reader.next_packet() {
                Ok(Some(pkt)) => pkt,
                Ok(None) => {
                    if self.skipped_corrupt_packets > 0 {
                        warn!(
                            "Symphonia skipped {} corrupted packet(s) in {}",
                            self.skipped_corrupt_packets,
                            self.path.display()
                        );
                        if !self.decoded_any {
                            return Err(AudioError::Decode(format!(
                                "All {} packet(s) failed to decode in {}",
                                self.skipped_corrupt_packets,
                                self.path.display()
                            )));
                        }
                    }
                    return Ok(None);
                }
                Err(SymphoniaError::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(e) => return Err(AudioError::Decode(e.to_string())),
            };

            if packet.track_id != self.track_idx {
                continue;
            }

            let decoded = match self.decoder.decode(&packet) {
                Ok(buf) => buf,
                Err(SymphoniaError::DecodeError(msg)) => {
                    self.skipped_corrupt_packets += 1;
                    if self.skipped_corrupt_packets == 1 {
                        warn!(
                            "Corrupted packet in {} (further skips logged at EOF): {msg}",
                            self.path.display()
                        );
                    } else {
                        debug!(
                            "Skipping corrupted packet #{} in {}: {msg}",
                            self.skipped_corrupt_packets,
                            self.path.display()
                        );
                    }
                    continue;
                }
                Err(e) => return Err(AudioError::Decode(e.to_string())),
            };

            let frames = decoded.frames();
            if frames == 0 {
                continue;
            }

            self.decoded_any = true;
            dst.clear();
            decoded.copy_to_vec_interleaved(dst);
            return Ok(Some(frames as u64));
        }
    }

    /// Decodes the next non-empty packet as interleaved stereo f32 frames into `dst`.
    /// Returns `Ok(Some(frames))` when samples were decoded, or `Ok(None)` on EOF.
    pub(super) fn read_stereo_into(&mut self, dst: &mut Vec<f32>) -> Result<Option<u64>, AudioError> {
        if self.src_channels == 2 {
            return self.read_native_into(dst);
        }
        let mut scratch = std::mem::take(&mut self.pcm_scratch);
        let res = self.read_native_into(&mut scratch);
        match res {
            Ok(Some(frames)) => {
                adapt_to_stereo(&scratch, self.src_channels, dst);
                self.pcm_scratch = scratch;
                Ok(Some(frames))
            }
            Ok(None) => {
                self.pcm_scratch = scratch;
                Ok(None)
            }
            Err(e) => {
                self.pcm_scratch = scratch;
                Err(e)
            }
        }
    }
}

fn adapt_to_stereo(samples: &[f32], src_channels: usize, dst: &mut Vec<f32>) {
    dst.clear();
    if src_channels == 2 {
        dst.extend_from_slice(samples);
    } else if src_channels == 1 {
        dst.reserve(samples.len() * 2);
        for &s in samples {
            dst.push(s);
            dst.push(s);
        }
    } else {
        super::fold_multichannel_to_stereo(samples, src_channels, dst);
    }
}

