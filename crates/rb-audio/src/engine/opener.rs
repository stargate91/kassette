use crate::decoder::OpenedDecoder;
use crate::{AudioError, AudioEvent};
use crossbeam_channel::{Receiver, Sender, unbounded};
use rb_core::Track;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Instant;
use tracing::{debug, error, warn};

pub(crate) type OpenResultMsg = (u64, u32, Result<OpenedDecoder, AudioError>);
type OpenReq = (u64, Track, f32, u32);

fn spawn_open_worker(
    name: &'static str,
    latest_gen: Arc<AtomicU64>,
) -> (Sender<OpenReq>, Receiver<OpenResultMsg>) {
    let (res_tx, res_rx) = unbounded::<OpenResultMsg>();
    let (req_tx, req_rx) = unbounded::<OpenReq>();
    if let Err(e) = thread::Builder::new().name(name.into()).spawn(move || {
        while let Ok((gen_id, track, rg, target_rate)) = req_rx.recv() {
            if latest_gen.load(Ordering::Acquire) != gen_id {
                continue;
            }
            let is_stream = track.is_stream();
            let label = track
                .path
                .file_name()
                .and_then(|s| s.to_str())
                .map(str::to_string)
                .unwrap_or_else(|| track.path.display().to_string());
            let t0 = Instant::now();
            let res = OpenedDecoder::open(track, rg, target_rate);
            let elapsed_ms = t0.elapsed().as_millis() as u64;
            let slow_thresh = if is_stream { 2_000 } else { 200 };
            if elapsed_ms >= slow_thresh {
                warn!("{name} slow open ({elapsed_ms} ms) for {label}");
            } else {
                debug!("{name} opened {label} in {elapsed_ms} ms");
            }
            if res_tx.send((gen_id, target_rate, res)).is_err() {
                break;
            }
        }
    }) {
        error!("Failed to spawn audio worker thread {name}: {e}");
    }
    (req_tx, res_rx)
}

/// Manages off-thread track opening and gapless preloading with generation cancellation.
pub(crate) struct TrackOpener {
    pub(crate) open_gen: u64,
    open_latest_gen: Arc<AtomicU64>,
    pub(crate) open_in_flight: bool,
    pub(crate) pending_seek_ms: Option<u64>,
    pub(crate) pending_paused: bool,
    open_req_tx: Sender<OpenReq>,
    pub(crate) open_rx: Receiver<OpenResultMsg>,

    preload_gen: u64,
    preload_latest_gen: Arc<AtomicU64>,
    preload_in_flight: bool,
    preload_req_tx: Sender<OpenReq>,
    preload_rx: Receiver<OpenResultMsg>,
}

impl TrackOpener {
    pub(crate) fn new() -> Self {
        let open_latest_gen = Arc::new(AtomicU64::new(0));
        let (open_req_tx, open_rx) =
            spawn_open_worker("rb-audio-opener", Arc::clone(&open_latest_gen));
        let preload_latest_gen = Arc::new(AtomicU64::new(0));
        let (preload_req_tx, preload_rx) =
            spawn_open_worker("rb-audio-preload", Arc::clone(&preload_latest_gen));
        Self {
            open_gen: 0,
            open_latest_gen,
            open_in_flight: false,
            pending_seek_ms: None,
            pending_paused: false,
            open_req_tx,
            open_rx,
            preload_gen: 0,
            preload_latest_gen,
            preload_in_flight: false,
            preload_req_tx,
            preload_rx,
        }
    }

    pub(crate) fn bump_open_gen(&mut self) {
        self.open_gen = self.open_gen.wrapping_add(1);
        self.open_latest_gen.store(self.open_gen, Ordering::Release);
        self.open_in_flight = false;
        self.pending_seek_ms = None;
        self.pending_paused = false;
    }

    pub(crate) fn bump_preload_gen(&mut self) {
        self.preload_gen = self.preload_gen.wrapping_add(1);
        self.preload_latest_gen
            .store(self.preload_gen, Ordering::Release);
        self.preload_in_flight = false;
    }

    pub(crate) fn request_open(
        &mut self,
        track: Track,
        replay_gain_linear: f32,
        out_rate: u32,
    ) -> bool {
        self.bump_preload_gen();
        self.open_gen = self.open_gen.wrapping_add(1);
        self.open_latest_gen.store(self.open_gen, Ordering::Release);
        self.open_in_flight = true;
        self.pending_seek_ms = None;
        self.pending_paused = false;
        if let Err(e) = self
            .open_req_tx
            .send((self.open_gen, track, replay_gain_linear, out_rate))
        {
            error!("Audio opener worker channel closed: {e}");
            self.open_in_flight = false;
            return false;
        }
        true
    }

    pub(crate) fn try_recv_ready_open(&mut self) -> Option<(u32, Result<OpenedDecoder, AudioError>)> {
        while let Ok((ogen, opened_rate, res)) = self.open_rx.try_recv() {
            if ogen == self.open_gen {
                self.open_in_flight = false;
                return Some((opened_rate, res));
            }
        }
        None
    }

    pub(crate) fn drain_preload(
        &mut self,
        out_rate: u32,
        preloaded_next: &mut Option<OpenedDecoder>,
        evt_tx: &Sender<AudioEvent>,
    ) {
        while let Ok((pgen, pre_rate, res)) = self.preload_rx.try_recv() {
            if pgen != self.preload_gen {
                continue;
            }
            self.preload_in_flight = false;
            match res {
                Ok(mut opened) => {
                    if pre_rate != out_rate
                        && let Err(e) = opened.reconfigure_output_rate(out_rate)
                    {
                        warn!(
                            "Dropping preloaded track; resampler reconfigure to {out_rate} Hz failed: {e}"
                        );
                        crate::emit_audio_event(
                            evt_tx,
                            AudioEvent::Error(format!("Preload resampler error: {e}")),
                        );
                    } else {
                        *preloaded_next = Some(opened);
                    }
                }
                Err(e) => {
                    warn!("Failed to preload queued track: {e}");
                    crate::emit_audio_event(evt_tx, AudioEvent::Error(e.to_string()));
                }
            }
        }
    }

    pub(crate) fn maybe_spawn_preload(
        &mut self,
        crossfade_active: bool,
        crossfade_duration_ms: u32,
        current: Option<&OpenedDecoder>,
        preloaded_next: &Option<OpenedDecoder>,
        next_queued: &mut Option<(Track, f32)>,
        out_rate: u32,
    ) {
        let preload_lead_ms = (crossfade_duration_ms as u64 + 3_000).max(8_000);
        if !crossfade_active
            && preloaded_next.is_none()
            && !self.preload_in_flight
            && let Some(cur) = current
            && !cur.track.is_stream()
            && cur.remaining_ms() <= preload_lead_ms
            && let Some((next_track, next_rg)) = next_queued.take()
        {
            self.preload_in_flight = true;
            if let Err(e) = self
                .preload_req_tx
                .send((self.preload_gen, next_track, next_rg, out_rate))
            {
                warn!("Audio preload worker channel closed: {e}");
                self.preload_in_flight = false;
            }
        }
    }
}

