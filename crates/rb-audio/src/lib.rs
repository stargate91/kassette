pub mod analysis;
mod autoeq;
pub mod convert;
mod decoder;
mod dither;
pub mod dsp;
mod engine;
mod metrics;
pub mod opus_codec;
mod output;
mod platform;
mod render;
pub mod spectrum;
#[cfg(target_os = "windows")]
pub mod wasapi_out;

pub use analysis::{
    AlbumDrSummary, BitCompareResult, BitCompareStatus, BpmRange, SPECTROGRAM_DB_CEIL,
    SPECTROGRAM_DB_FLOOR, SampleDiffStats, SpectrogramData, TrackBpmUpdate, TrackDrResult,
    TrackReplayGainUpdate, TrackVerifyResult, TranscodeAssessment, TranscodeVerdict, VerifyOptions,
    VerifyStatus, VerifySummary, analyze_album_dr, bit_compare_tracks, compute_spectrogram,
    compute_track_dr_range, compute_waveform_peaks_range, detect_bpm_for_track,
    scan_album_replay_gain, scan_bpm_tracks, scan_replay_gain, verify_tracks,
    verify_tracks_with_options,
};
pub use convert::{
    ConverterFormat, build_ffmpeg_convert_args, convert_track_range, stream_as_wav,
};
pub use autoeq::parse_autoeq_txt;
pub use dither::DitherMode;
pub use dsp::{
    CrossfeedConfig, DownmixMode, DspKind, EQ_BAND_CENTERS_HZ, EqConfig, ParametricBand,
    ParametricEqConfig, ParametricFilterKind, SkipSilenceConfig,
};
pub use engine::{TrackCrossfadeConfig, equal_power_gains};
pub use metrics::{SharedPlaybackMetrics, SignalPathSnapshot};
pub use output::list_output_devices;
pub use platform::lower_background_thread_priority;
pub use spectrum::{SPECTRUM_BANDS, SpectrumAnalyzer, WATERFALL_BINS};

pub const SCOPE_SAMPLES: usize = 128;

use crossbeam_channel::{Receiver, Sender, unbounded};
use engine::decoder_loop;
use output::{InitOutputInfo, output_manager_loop};
use rb_core::{Track, TrackId};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread::{self, JoinHandle};
use tracing::{debug, error, warn};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AudioError {
    #[error("no audio output device available")]
    NoOutputDevice,
    #[error("cpal error: {0}")]
    Cpal(String),
    #[error("decode error: {0}")]
    Decode(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum OutputMode {
    #[default]
    Shared,
    WasapiExclusive,
}

#[derive(Debug)]
pub enum AudioCommand {
    PlayTrack {
        track: Track,
        replay_gain_linear: f32,
    },
    QueueNext(Option<(Track, f32)>),
    Pause,
    Resume,
    Stop,
    SeekMs(u64),
    SetVolume(f32),
    SetEq(EqConfig),
    SetParametricEq(ParametricEqConfig),
    SetCrossfeed(CrossfeedConfig),
    SetSkipSilence(SkipSilenceConfig),
    SetDownmix(DownmixMode),
    SetDspOrder(Vec<DspKind>),
    SetLimiter(bool),
    SetDither(DitherMode),
    SetTrackCrossfade(TrackCrossfadeConfig),
    SetOutputConfig {
        device: Option<String>,
        mode: OutputMode,
    },
    SwapOutput {
        producer: rtrb::Producer<f32>,
        out_rate: u32,
        out_channels: usize,
        mode: OutputMode,
    },
    DisableOutput,
    Shutdown,
}

#[derive(Debug, Clone)]
pub(crate) enum OutputRequest {
    UserConfig {
        device: Option<String>,
        mode: OutputMode,
    },
    PreferredRate(u32),
}

#[derive(Debug, Clone)]
pub enum AudioEvent {
    TrackStarted(TrackId),
    TrackFinished(TrackId),
    StreamMetadata { track_id: TrackId, title: String },
    OutputDeviceChanged(String),
    PlaybackDiag(String),
    Error(String),
}

pub(crate) fn emit_audio_event(evt_tx: &Sender<AudioEvent>, evt: AudioEvent) {
    if let Err(e) = evt_tx.send(evt) {
        debug!("AudioEvent dropped (receiver closed): {e}");
    }
}

pub(crate) const RING_CAPACITY: usize = 192_000 * 2 * 2;

pub struct AudioEngine {
    cmd_tx: Option<Sender<AudioCommand>>,
    out_tx: Option<Sender<OutputRequest>>,
    pub events: Receiver<AudioEvent>,
    pub metrics: Arc<SharedPlaybackMetrics>,
    worker: Option<JoinHandle<()>>,
    output_mgr: Option<JoinHandle<()>>,
}

impl AudioEngine {
    /// Initializes the audio output manager and decoder thread.
    pub fn start() -> Result<Self, AudioError> {
        let (cmd_tx, cmd_rx) = unbounded::<AudioCommand>();
        let (evt_tx, evt_rx) = unbounded::<AudioEvent>();
        let (out_tx, out_rx) = unbounded::<OutputRequest>();
        let metrics = Arc::new(SharedPlaybackMetrics::default());

        // Spawn output manager thread that owns the active cpal::Stream and handles hot device switches.
        let (init_done_tx, init_done_rx) = crossbeam_channel::bounded::<InitOutputInfo>(1);
        let out_metrics = Arc::clone(&metrics);
        let out_cmd_tx = cmd_tx.clone();
        let out_evt_tx = evt_tx.clone();
        let output_mgr = thread::Builder::new()
            .name("rb-audio-out".into())
            .spawn(move || {
                output_manager_loop(
                    out_rx,
                    out_cmd_tx,
                    out_evt_tx,
                    out_metrics,
                    Some(init_done_tx),
                );
            })?;

        let init_output = init_done_rx.recv().map_err(|_| {
            AudioError::Cpal("audio output manager thread terminated during startup".into())
        })?;
        let (producer, out_rate, out_channels) = match init_output {
            Some((prod, rate, ch)) => (Some(prod), rate, ch),
            None => (None, 0, 2),
        };

        metrics.output_sample_rate.store(out_rate, Ordering::Relaxed);

        let worker_metrics = Arc::clone(&metrics);
        let worker_out_tx = out_tx.clone();
        let worker = thread::Builder::new()
            .name("rb-audio-decoder".into())
            .spawn(move || {
                decoder_loop(
                    cmd_rx,
                    worker_out_tx,
                    evt_tx,
                    worker_metrics,
                    producer,
                    out_rate,
                    out_channels,
                );
            })?;

        Ok(Self {
            cmd_tx: Some(cmd_tx),
            out_tx: Some(out_tx),
            events: evt_rx,
            metrics,
            worker: Some(worker),
            output_mgr: Some(output_mgr),
        })
    }

    pub fn send(&self, cmd: AudioCommand) {
        match cmd {
            AudioCommand::SetVolume(v) => {
                self.metrics
                    .volume_bits
                    .store(v.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
            }
            AudioCommand::SetOutputConfig { device, mode } => {
                if let Some(ref out_tx) = self.out_tx
                    && let Err(e) = out_tx.send(OutputRequest::UserConfig { device, mode })
                {
                    error!("AudioEngine failed to send OutputRequest: {e}");
                }
                if let Some(ref cmd_tx) = self.cmd_tx
                    && let Err(e) = cmd_tx.send(AudioCommand::SetOutputConfig { device: None, mode })
                {
                    warn!("AudioEngine failed to send SetOutputConfig: {e}");
                }
            }
            other => {
                if let Some(ref cmd_tx) = self.cmd_tx
                    && let Err(e) = cmd_tx.send(other)
                {
                    warn!("AudioEngine failed to send AudioCommand: {e}");
                }
            }
        }
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        if let Some(cmd_tx) = self.cmd_tx.take() {
            if let Err(e) = cmd_tx.send(AudioCommand::Shutdown) {
                warn!("AudioEngine failed to send Shutdown command: {e}");
            }
            drop(cmd_tx);
        }
        if let Some(handle) = self.worker.take()
            && handle.join().is_err()
        {
            error!("Audio decoder thread panicked during shutdown");
        }
        self.out_tx.take();
        if let Some(handle) = self.output_mgr.take()
            && handle.join().is_err()
        {
            error!("Audio output manager thread panicked during shutdown");
        }
    }
}
