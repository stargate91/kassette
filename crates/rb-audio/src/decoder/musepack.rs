use crate::AudioError;
use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use musepack_rs::MpcDecoder;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;
use std::thread::{self, JoinHandle};

enum MpcCmd {
    ReadFrames(usize),
    SeekFrame(u64),
    Shutdown,
}

pub(crate) struct MpcWorkerDecoder {
    cmd_tx: Sender<MpcCmd>,
    pcm_rx: Receiver<Result<Option<Vec<f32>>, String>>,
    seek_rx: Receiver<bool>,
    sample_rate: u32,
    channels: usize,
    total_frames: u64,
    worker: Option<JoinHandle<()>>,
    native_scratch: Vec<f32>,
}

impl Drop for MpcWorkerDecoder {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(MpcCmd::Shutdown);
        if let Some(j) = self.worker.take()
            && let Err(e) = j.join()
        {
            tracing::error!("Musepack decoder worker panicked during shutdown: {e:?}");
        }
    }
}

impl MpcWorkerDecoder {
    pub(crate) fn open(path: &Path, start_offset_ms: u64) -> Result<Self, AudioError> {
        let mut magic = [0_u8; 4];
        {
            let mut f = File::open(path)?;
            f.read_exact(&mut magic)?;
        }
        if &magic != b"MPCK" {
            return Err(AudioError::Decode(
                "Legacy Musepack stream (non-SV8) uses FFmpeg fallback".into(),
            ));
        }

        let path_owned = path.to_path_buf();
        let (init_tx, init_rx) = bounded::<Result<(u32, usize, u64), String>>(1);
        let (cmd_tx, cmd_rx) = unbounded::<MpcCmd>();
        let (pcm_tx, pcm_rx) = unbounded::<Result<Option<Vec<f32>>, String>>();
        let (seek_tx, seek_rx) = unbounded::<bool>();

        let worker = thread::Builder::new()
            .name("rb-mpc-dec".into())
            .spawn(move || {
                run_mpc_worker(
                    &path_owned,
                    start_offset_ms,
                    init_tx,
                    cmd_rx,
                    pcm_tx,
                    seek_tx,
                );
            })
            .map_err(|e| AudioError::Decode(format!("Failed spawning Musepack worker: {e}")))?;

        match init_rx.recv() {
            Ok(Ok((sample_rate, channels, total_frames))) => Ok(Self {
                cmd_tx,
                pcm_rx,
                seek_rx,
                sample_rate,
                channels,
                total_frames,
                worker: Some(worker),
                native_scratch: Vec::new(),
            }),
            Ok(Err(e)) => {
                if let Err(je) = worker.join() {
                    tracing::error!("Musepack decoder worker panicked after init error: {je:?}");
                }
                Err(AudioError::Decode(e))
            }
            Err(_) => {
                if let Err(je) = worker.join() {
                    tracing::error!("Musepack decoder worker panicked during init: {je:?}");
                }
                Err(AudioError::Decode("Musepack init worker aborted".into()))
            }
        }
    }

    pub(crate) fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub(crate) fn channels(&self) -> usize {
        self.channels
    }

    pub(crate) fn total_frames(&self) -> u64 {
        self.total_frames
    }

    pub(crate) fn seek_ms(&mut self, abs_ms: u64) -> bool {
        let target_frame = ((abs_ms as u128 * self.sample_rate as u128) / 1000) as u64;
        if let Err(e) = self.cmd_tx.send(MpcCmd::SeekFrame(target_frame)) {
            tracing::warn!("Musepack seek command failed (worker stopped): {e}");
            return false;
        }
        match self.seek_rx.recv() {
            Ok(ok) => ok,
            Err(e) => {
                tracing::warn!("Musepack seek response failed: {e}");
                false
            }
        }
    }

    pub(crate) fn read_native_into(&mut self, dst: &mut Vec<f32>) -> Result<Option<u64>, AudioError> {
        dst.clear();
        if self.cmd_tx.send(MpcCmd::ReadFrames(1152)).is_err() {
            return Err(AudioError::Decode("Musepack decoder thread stopped".into()));
        }
        match self.pcm_rx.recv() {
            Ok(Ok(Some(chunk))) => {
                let frames = (chunk.len() / self.channels.max(1)) as u64;
                *dst = chunk;
                Ok(Some(frames))
            }
            Ok(Ok(None)) => Ok(None),
            Ok(Err(e)) => Err(AudioError::Decode(e)),
            Err(_) => Err(AudioError::Decode("Musepack worker disconnected".into())),
        }
    }

    pub(crate) fn read_stereo_into(&mut self, dst: &mut Vec<f32>) -> Result<Option<u64>, AudioError> {
        if self.channels == 2 {
            return self.read_native_into(dst);
        }
        let mut scratch = std::mem::take(&mut self.native_scratch);
        let res = self.read_native_into(&mut scratch);
        match res {
            Ok(Some(frames)) => {
                dst.clear();
                dst.reserve(frames as usize * 2);
                if self.channels == 1 {
                    for &s in &scratch {
                        dst.push(s);
                        dst.push(s);
                    }
                } else {
                    for frame in scratch.chunks_exact(self.channels) {
                        dst.push(frame[0]);
                        dst.push(frame[1]);
                    }
                }
                self.native_scratch = scratch;
                Ok(Some(frames))
            }
            Ok(None) => {
                self.native_scratch = scratch;
                Ok(None)
            }
            Err(e) => {
                self.native_scratch = scratch;
                Err(e)
            }
        }
    }
}

fn open_mpc_decoder(path: &Path) -> Result<MpcDecoder, String> {
    let file = File::open(path).map_err(|e| format!("MPC open failed: {e}"))?;
    MpcDecoder::from_reader(Box::new(BufReader::new(file)))
        .map_err(|e| format!("Musepack SV8 open failed: {e}"))
}

fn skip_mpc_frames(dec: &mut MpcDecoder, ch: usize, mut remaining: u64) -> Result<(), String> {
    let mut discard = vec![0.0_f32; 1152 * ch];
    while remaining > 0 {
        let want = (remaining as usize).min(1152);
        let n = dec
            .read_f32(&mut discard[..want * ch])
            .map_err(|e| format!("Musepack seek read failed: {e}"))?;
        if n == 0 {
            break;
        }
        remaining -= n as u64;
    }
    Ok(())
}

fn run_mpc_worker(
    path: &Path,
    start_offset_ms: u64,
    init_tx: Sender<Result<(u32, usize, u64), String>>,
    cmd_rx: Receiver<MpcCmd>,
    pcm_tx: Sender<Result<Option<Vec<f32>>, String>>,
    seek_tx: Sender<bool>,
) {
    let mut dec = match open_mpc_decoder(path) {
        Ok(d) => d,
        Err(e) => {
            let _ = init_tx.send(Err(e));
            return;
        }
    };
    let info = dec.info().clone();
    let sample_rate = info.sample_rate;
    let channels = info.channels as usize;
    let total_frames = info
        .samples
        .saturating_sub(info.beg_silence);
    if sample_rate == 0 || channels == 0 {
        let _ = init_tx.send(Err("Musepack stream has invalid sample rate or channels".into()));
        return;
    }
    if start_offset_ms > 0 {
        let target_frame = ((start_offset_ms as u128 * sample_rate as u128) / 1000) as u64;
        if let Err(e) = skip_mpc_frames(&mut dec, channels, target_frame) {
            let _ = init_tx.send(Err(e));
            return;
        }
    }
    if init_tx.send(Ok((sample_rate, channels, total_frames))).is_err() {
        return;
    }

    while let Ok(cmd) = cmd_rx.recv() {
        match cmd {
            MpcCmd::ReadFrames(max_frames) => {
                let mut buf = vec![0.0_f32; max_frames * channels];
                match dec.read_f32(&mut buf) {
                    Ok(0) => {
                        if pcm_tx.send(Ok(None)).is_err() {
                            break;
                        }
                    }
                    Ok(n) => {
                        buf.truncate(n * channels);
                        if pcm_tx.send(Ok(Some(buf))).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        let msg = format!("Musepack decode error: {e}");
                        tracing::warn!("{msg}");
                        let _ = pcm_tx.send(Err(msg));
                        break;
                    }
                }
            }
            MpcCmd::SeekFrame(target_frame) => {
                let ok = match open_mpc_decoder(path) {
                    Ok(mut fresh) => match skip_mpc_frames(&mut fresh, channels, target_frame) {
                        Ok(()) => {
                            dec = fresh;
                            true
                        }
                        Err(e) => {
                            tracing::warn!(
                                "Musepack seek skip to frame {target_frame} failed for {}: {e}",
                                path.display()
                            );
                            false
                        }
                    },
                    Err(e) => {
                        tracing::warn!(
                            "Musepack reopen for seek failed for {}: {e}",
                            path.display()
                        );
                        false
                    }
                };
                if seek_tx.send(ok).is_err() {
                    break;
                }
            }
            MpcCmd::Shutdown => break,
        }
    }
}
