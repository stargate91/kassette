use crate::decoder::OpenedDecoder;
use crate::dsp::DspRack;
use crate::{AudioError, AudioEvent};
use crossbeam_channel::Sender;
use rb_core::Track;
use serde::{Deserialize, Serialize};
use tracing::{debug, warn};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackCrossfadeConfig {
    pub enabled: bool,
    pub duration_ms: u32,
    pub skip_same_album: bool,
}

impl Default for TrackCrossfadeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            duration_ms: 3000,
            skip_same_album: true,
        }
    }
}

/// Equal-power crossfade gains `(fade_out, fade_in)` for normalized progress `t` in `[0, 1]`.
pub fn equal_power_gains(t: f32) -> (f32, f32) {
    let clamped = t.clamp(0.0, 1.0);
    let angle = clamped * std::f32::consts::FRAC_PI_2;
    (angle.cos(), angle.sin())
}

pub(crate) struct ActiveCrossfade {
    pub(crate) next: OpenedDecoder,
    pub(crate) next_dsp: DspRack,
    pub(crate) total_frames: u64,
    pub(crate) elapsed_frames: u64,
}

/// Manages track crossfade state, album-continuity checks, and equal-power frame mixing.
#[derive(Default)]
pub(crate) struct CrossfadeMixer {
    pub(crate) config: TrackCrossfadeConfig,
    pub(crate) active: Option<ActiveCrossfade>,
    pub(crate) mix_buf: Vec<f32>,
}

impl CrossfadeMixer {
    pub(crate) fn is_active(&self) -> bool {
        self.active.is_some()
    }

    pub(crate) fn cancel(&mut self) {
        self.active = None;
    }

    pub(crate) fn update_dsp(&mut self, mut apply: impl FnMut(&mut DspRack)) {
        if let Some(ref mut xf) = self.active {
            apply(&mut xf.next_dsp);
        }
    }

    pub(crate) fn reconfigure_output_rate(
        &mut self,
        out_rate: u32,
        evt_tx: &Sender<AudioEvent>,
    ) {
        if let Some(ref mut xf) = self.active {
            xf.next_dsp.set_sample_rate(out_rate);
            if let Err(e) = xf.next.reconfigure_output_rate(out_rate) {
                warn!("Cancelling active crossfade; resampler reconfigure to {out_rate} Hz failed: {e}");
                crate::emit_audio_event(
                    evt_tx,
                    AudioEvent::Error(format!("Crossfade resampler error: {e}")),
                );
                self.active = None;
            }
        }
    }

    pub(crate) fn maybe_start(
        &mut self,
        current: &OpenedDecoder,
        preloaded_next: &mut Option<OpenedDecoder>,
        base_dsp: &DspRack,
        out_rate: u32,
    ) {
        if self.active.is_some()
            || !self.config.enabled
            || self.config.duration_ms < 200
            || current.track.is_stream()
            || current.remaining_ms() > self.config.duration_ms as u64
        {
            return;
        }
        let Some(nxt) = preloaded_next.take() else {
            return;
        };
        if self.config.skip_same_album && tracks_share_album(&current.track, &nxt.track) {
            *preloaded_next = Some(nxt);
            return;
        }
        let total_frames = ((self.config.duration_ms as u64 * out_rate as u64) / 1000).max(1);
        debug!(
            "Starting {} ms crossfade from track {} to {}",
            self.config.duration_ms, current.track.id.0, nxt.track.id.0
        );
        self.active = Some(ActiveCrossfade {
            next: nxt,
            next_dsp: base_dsp.clone_reset(out_rate),
            total_frames,
            elapsed_frames: 0,
        });
    }

    pub(crate) fn take_finished(&mut self) -> Option<(OpenedDecoder, DspRack)> {
        self.active.take().map(|xf| (xf.next, xf.next_dsp))
    }

    /// Mixes up to `headroom` samples of the active crossfade into `producer`.
    /// Returns `Some(committed_samples)` if crossfade handled this tick (or `None` if no active
    /// crossfade or next track hit EOF so caller should fall back to normal current-track write).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn pump_step(
        &mut self,
        current: &mut OpenedDecoder,
        producer: &mut rtrb::Producer<f32>,
        out_channels: usize,
        headroom: usize,
        evt_tx: &Sender<AudioEvent>,
    ) -> Option<CrossfadeStepOutcome> {
        let mut xf = self.active.take()?;
        let mut next_eof = false;
        if xf.next.out_pending_pos >= xf.next.out_pending.len() {
            match xf.next.decode_more(out_channels, &mut xf.next_dsp) {
                Ok(true) => {}
                Ok(false) => next_eof = true,
                Err(e) => {
                    warn!("Crossfade next track decode error: {e}");
                    crate::emit_audio_event(evt_tx, AudioEvent::Error(e.to_string()));
                    next_eof = true;
                }
            }
        }
        if next_eof {
            return None;
        }

        let ch = out_channels.max(1);
        let max_frames = (headroom / ch).clamp(1, 1024);
        let cur_avail_frames = (current.out_pending.len() - current.out_pending_pos) / ch;
        let next_avail_frames = (xf.next.out_pending.len() - xf.next.out_pending_pos) / ch;
        let rem_xfade_frames = xf.total_frames.saturating_sub(xf.elapsed_frames) as usize;
        let mix_frames = max_frames
            .min(cur_avail_frames)
            .min(next_avail_frames)
            .min(rem_xfade_frames);
        let rel_pos_ms = current.current_relative_ms();

        let mut committed_samples = 0_usize;
        if mix_frames > 0 {
            let mix_samples = mix_frames * ch;
            self.mix_buf.resize(mix_samples, 0.0);
            let cur_slice =
                &current.out_pending[current.out_pending_pos..current.out_pending_pos + mix_samples];
            let next_slice =
                &xf.next.out_pending[xf.next.out_pending_pos..xf.next.out_pending_pos + mix_samples];
            mix_equal_power_frames(
                &mut self.mix_buf,
                cur_slice,
                next_slice,
                ch,
                xf.elapsed_frames,
                xf.total_frames,
            );

            match producer.write_chunk(mix_samples) {
                Ok(mut chunk) => {
                    let (d1, d2) = chunk.as_mut_slices();
                    let n1 = d1.len();
                    d1.copy_from_slice(&self.mix_buf[..n1]);
                    d2.copy_from_slice(&self.mix_buf[n1..]);
                    chunk.commit_all();
                    current.out_pending_pos += mix_samples;
                    xf.next.out_pending_pos += mix_samples;
                    xf.elapsed_frames += mix_frames as u64;
                    committed_samples = mix_samples;
                }
                Err(e) => {
                    warn!(
                        "Crossfade ringbuffer write_chunk({mix_samples}) failed (out_channels={ch}): {e}"
                    );
                }
            }
        }

        if xf.elapsed_frames >= xf.total_frames {
            Some(CrossfadeStepOutcome::Completed {
                committed_samples,
                rel_pos_ms,
                finished: Box::new(xf),
            })
        } else {
            self.active = Some(xf);
            Some(CrossfadeStepOutcome::InProgress {
                committed_samples,
                rel_pos_ms,
            })
        }
    }
}

pub(crate) enum CrossfadeStepOutcome {
    InProgress {
        committed_samples: usize,
        rel_pos_ms: u64,
    },
    Completed {
        committed_samples: usize,
        rel_pos_ms: u64,
        finished: Box<ActiveCrossfade>,
    },
}

pub(crate) fn mix_equal_power_frames(
    out: &mut [f32],
    cur_slice: &[f32],
    next_slice: &[f32],
    channels: usize,
    elapsed_frames: u64,
    total_frames: u64,
) {
    let ch = channels.max(1);
    let total = total_frames.max(1) as f32;
    for (f, ((out_frame, cur_frame), next_frame)) in out
        .chunks_exact_mut(ch)
        .zip(cur_slice.chunks_exact(ch))
        .zip(next_slice.chunks_exact(ch))
        .enumerate()
    {
        let progress = (elapsed_frames + f as u64) as f32 / total;
        let (g_out, g_in) = equal_power_gains(progress);
        for c in 0..ch {
            out_frame[c] = cur_frame[c] * g_out + next_frame[c] * g_in;
        }
    }
}

pub(crate) fn tracks_share_album(a: &Track, b: &Track) -> bool {
    let Some(alb_a) = a.tags.get_first("ALBUM").map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let Some(alb_b) = b.tags.get_first("ALBUM").map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    if !alb_a.eq_ignore_ascii_case(alb_b) {
        return false;
    }
    let art_a = a
        .tags
        .get_first("ALBUMARTIST")
        .or_else(|| a.tags.get_first("ARTIST"))
        .unwrap_or("")
        .trim();
    let art_b = b
        .tags
        .get_first("ALBUMARTIST")
        .or_else(|| b.tags.get_first("ARTIST"))
        .unwrap_or("")
        .trim();
    art_a.eq_ignore_ascii_case(art_b)
}

pub(crate) fn open_gapless_fallback(
    next_queued: &mut Option<(Track, f32)>,
    out_rate: u32,
) -> Result<Option<OpenedDecoder>, AudioError> {
    let Some((t, rg)) = next_queued.take() else {
        return Ok(None);
    };
    OpenedDecoder::open(t, rg, out_rate).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap, TrackId};
    use std::path::PathBuf;

    fn make_track(id: i64, artist: &str, album: &str) -> Track {
        let mut tags = TagMap::new();
        if !artist.is_empty() {
            tags.set_single("ARTIST", artist);
        }
        if !album.is_empty() {
            tags.set_single("ALBUM", album);
        }
        Track {
            id: TrackId(id),
            path: PathBuf::from(format!("/music/{id}.flac")),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 0,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties::default(),
            replay_gain: ReplayGainInfo::default(),
            tags,
            rating: None,
            play_count: 0,
            in_library: true,
        }
    }

    #[test]
    fn tracks_share_album_matches_case_insensitively_and_rejects_empty_albums() {
        let a = make_track(1, "Burial", "Untrue");
        let b = make_track(2, "burial", "untrue");
        let c = make_track(3, "Burial", "Kindred");
        let d = make_track(4, "Burial", "");
        assert!(tracks_share_album(&a, &b));
        assert!(!tracks_share_album(&a, &c));
        assert!(!tracks_share_album(&d, &make_track(5, "Burial", "")));
    }

    #[test]
    fn mix_equal_power_frames_transitions_from_current_to_next() {
        let cur = vec![1.0_f32; 6]; // 3 stereo frames
        let nxt = vec![0.5_f32; 6];
        let mut out = vec![0.0_f32; 6];
        mix_equal_power_frames(&mut out, &cur, &nxt, 2, 0, 2);
        // Frame 0 (t=0.0): pure current (1.0)
        assert!((out[0] - 1.0).abs() < 1e-5);
        // Frame 1 (t=0.5): equal-power midpoint (~0.7071 * 1.0 + 0.7071 * 0.5)
        let expected_mid = std::f32::consts::FRAC_1_SQRT_2 * 1.5;
        assert!((out[2] - expected_mid).abs() < 1e-4);
        // Frame 2 (t=1.0): pure next (0.5)
        assert!((out[4] - 0.5).abs() < 1e-5);
    }

    #[test]
    fn equal_power_crossfade_preserves_energy_and_bounds() {
        let cfg = TrackCrossfadeConfig::default();
        assert!(!cfg.enabled);
        assert_eq!(cfg.duration_ms, 3000);
        assert!(cfg.skip_same_album);

        let (g_out0, g_in0) = equal_power_gains(0.0);
        assert!((g_out0 - 1.0).abs() < 1e-6);
        assert!(g_in0.abs() < 1e-6);

        let (g_out_mid, g_in_mid) = equal_power_gains(0.5);
        let energy = g_out_mid * g_out_mid + g_in_mid * g_in_mid;
        assert!((energy - 1.0).abs() < 1e-5);

        let (g_out1, g_in1) = equal_power_gains(1.0);
        assert!(g_out1.abs() < 1e-6);
        assert!((g_in1 - 1.0).abs() < 1e-6);
    }
}

