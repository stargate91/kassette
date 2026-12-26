use crate::AudioError;
use crate::decoder::TrackPcmStream;
use rb_core::Track;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq)]
pub struct SampleDiffStats {
    pub differing_frames: u64,
    pub first_diff_frame: u64,
    pub first_diff_ms: u64,
    pub max_abs_diff_lsb: u64,
    pub max_diff_dbfs: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum BitCompareStatus {
    Identical {
        frames: u64,
    },
    MetadataMismatch {
        reason: String,
    },
    LengthMismatch {
        common_frames: u64,
        frames_a: u64,
        frames_b: u64,
        common_prefix_identical: bool,
        diff_stats: Option<SampleDiffStats>,
    },
    SamplesDiffer(SampleDiffStats),
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct BitCompareResult {
    pub path_a: PathBuf,
    pub path_b: PathBuf,
    pub label_a: String,
    pub label_b: String,
    pub codec_a: String,
    pub codec_b: String,
    pub sample_rate_a: u32,
    pub sample_rate_b: u32,
    pub channels_a: usize,
    pub channels_b: usize,
    pub frames_a: u64,
    pub frames_b: u64,
    pub status: BitCompareStatus,
}

struct ChunkReader {
    stream: TrackPcmStream,
    channels: usize,
    max_frames: Option<u64>,
    frames_emitted: u64,
    buf: Vec<i32>,
    pos_samples: usize,
    eof: bool,
}

impl ChunkReader {
    fn open(track: &Track) -> Result<Self, AudioError> {
        let ext = track
            .path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        let stream = if matches!(ext.as_deref(), Some("opus" | "mkv" | "webm"))
            && rb_core::tools::find_existing_tool_binary("ffmpeg", None).is_some()
        {
            TrackPcmStream::open(&track.path, track.start_ms)?
        } else {
            TrackPcmStream::open_strict_native(&track.path, track.start_ms)?
        };
        let channels = stream.channels.max(1);
        let max_frames = track.end_ms.map(|end| {
            let start = track.start_ms.unwrap_or(0);
            (end.saturating_sub(start) * stream.rate as u64) / 1000
        });
        Ok(Self {
            stream,
            channels,
            max_frames,
            frames_emitted: 0,
            buf: Vec::new(),
            pos_samples: 0,
            eof: false,
        })
    }

    fn available_slice(&mut self) -> Result<&[i32], AudioError> {
        while self.pos_samples >= self.buf.len() && !self.eof {
            if let Some(limit) = self.max_frames
                && self.frames_emitted >= limit
            {
                self.eof = true;
                break;
            }
            self.pos_samples = 0;
            self.buf.clear();
            match self.stream.next_native_i32_block(&mut self.buf)? {
                Some(_) => {
                    let avail_frames = self.buf.len() / self.channels;
                    let take_frames = match self.max_frames {
                        Some(limit) => avail_frames.min((limit - self.frames_emitted) as usize),
                        None => avail_frames,
                    };
                    self.buf.truncate(take_frames * self.channels);
                }
                None => {
                    self.eof = true;
                    break;
                }
            }
        }
        Ok(&self.buf[self.pos_samples..])
    }

    fn advance(&mut self, frames: usize) {
        self.pos_samples += frames * self.channels;
        self.frames_emitted += frames as u64;
    }

    fn drain_remaining_frames(&mut self) -> Result<u64, AudioError> {
        loop {
            let slice_len = self.available_slice()?.len();
            if slice_len == 0 {
                return Ok(self.frames_emitted);
            }
            let frames = slice_len / self.channels;
            self.advance(frames);
        }
    }
}

fn track_label(t: &Track) -> String {
    let title = t
        .tags
        .get_first("TITLE")
        .map(str::to_string)
        .unwrap_or_else(|| {
            t.path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Unknown")
                .to_string()
        });
    match t.tags.get_first("ARTIST") {
        Some(a) if !a.is_empty() => format!("{a} - {title}"),
        _ => title,
    }
}

fn build_diff_stats(
    differing_frames: u64,
    first_diff_frame: u64,
    sample_rate: u32,
    max_abs_diff_lsb: u64,
) -> SampleDiffStats {
    let first_diff_ms = (first_diff_frame * 1000) / sample_rate.max(1) as u64;
    let max_diff_dbfs = if max_abs_diff_lsb == 0 {
        -f32::INFINITY
    } else {
        (20.0 * ((max_abs_diff_lsb as f64) / 2_147_483_648.0).log10()) as f32
    };
    SampleDiffStats {
        differing_frames,
        first_diff_frame,
        first_diff_ms,
        max_abs_diff_lsb,
        max_diff_dbfs,
    }
}

/// Performs streaming sample-by-sample comparison between two tracks at native sample rates,
/// ignoring metadata tags, artwork, and container headers.
pub fn bit_compare_tracks(a: &Track, b: &Track) -> BitCompareResult {
    let mut res = BitCompareResult {
        path_a: a.path.clone(),
        path_b: b.path.clone(),
        label_a: track_label(a),
        label_b: track_label(b),
        codec_a: a.audio.codec.clone(),
        codec_b: b.audio.codec.clone(),
        sample_rate_a: a.audio.sample_rate,
        sample_rate_b: b.audio.sample_rate,
        channels_a: a.audio.channels as usize,
        channels_b: b.audio.channels as usize,
        frames_a: 0,
        frames_b: 0,
        status: BitCompareStatus::Failed(String::new()),
    };

    if a.is_stream() || b.is_stream() {
        res.status = BitCompareStatus::Failed(
            "Bit-compare is only supported on local audio files.".to_string(),
        );
        return res;
    }

    let mut reader_a = match ChunkReader::open(a) {
        Ok(r) => r,
        Err(e) => {
            res.status = BitCompareStatus::Failed(format!("{}: {e}", a.path.display()));
            return res;
        }
    };
    let mut reader_b = match ChunkReader::open(b) {
        Ok(r) => r,
        Err(e) => {
            res.status = BitCompareStatus::Failed(format!("{}: {e}", b.path.display()));
            return res;
        }
    };

    res.sample_rate_a = reader_a.stream.rate;
    res.sample_rate_b = reader_b.stream.rate;
    res.channels_a = reader_a.channels;
    res.channels_b = reader_b.channels;

    if res.sample_rate_a != res.sample_rate_b || res.channels_a != res.channels_b {
        res.status = BitCompareStatus::MetadataMismatch {
            reason: format!(
                "{} Hz / {} ch vs {} Hz / {} ch",
                res.sample_rate_a, res.channels_a, res.sample_rate_b, res.channels_b
            ),
        };
        return res;
    }

    let ch = res.channels_a;
    let sr = res.sample_rate_a;
    let mut common_frames = 0_u64;
    let mut differing_frames = 0_u64;
    let mut first_diff_frame: Option<u64> = None;
    let mut max_abs_diff_lsb = 0_u64;

    loop {
        let len_a = match reader_a.available_slice() {
            Ok(s) => s.len() / ch,
            Err(e) => {
                res.status = BitCompareStatus::Failed(format!("{}: {e}", a.path.display()));
                return res;
            }
        };
        let len_b = match reader_b.available_slice() {
            Ok(s) => s.len() / ch,
            Err(e) => {
                res.status = BitCompareStatus::Failed(format!("{}: {e}", b.path.display()));
                return res;
            }
        };
        let n = len_a.min(len_b);
        if n == 0 {
            break;
        }

        let sa = reader_a.available_slice().expect("already checked");
        let sb = reader_b.available_slice().expect("already checked");
        for f in 0..n {
            let base = f * ch;
            let mut frame_differs = false;
            for c in 0..ch {
                let va = sa[base + c];
                let vb = sb[base + c];
                if va != vb {
                    frame_differs = true;
                    let d = (va as i64 - vb as i64).unsigned_abs();
                    if d > max_abs_diff_lsb {
                        max_abs_diff_lsb = d;
                    }
                }
            }
            if frame_differs {
                differing_frames += 1;
                if first_diff_frame.is_none() {
                    first_diff_frame = Some(common_frames);
                }
            }
            common_frames += 1;
        }

        reader_a.advance(n);
        reader_b.advance(n);
    }

    res.frames_a = match reader_a.drain_remaining_frames() {
        Ok(n) => n,
        Err(e) => {
            res.status = BitCompareStatus::Failed(format!("{}: {e}", a.path.display()));
            return res;
        }
    };
    res.frames_b = match reader_b.drain_remaining_frames() {
        Ok(n) => n,
        Err(e) => {
            res.status = BitCompareStatus::Failed(format!("{}: {e}", b.path.display()));
            return res;
        }
    };

    let diff_stats = first_diff_frame
        .map(|first| build_diff_stats(differing_frames, first, sr, max_abs_diff_lsb));

    res.status = if res.frames_a != res.frames_b {
        BitCompareStatus::LengthMismatch {
            common_frames,
            frames_a: res.frames_a,
            frames_b: res.frames_b,
            common_prefix_identical: differing_frames == 0,
            diff_stats,
        }
    } else if let Some(stats) = diff_stats {
        BitCompareStatus::SamplesDiffer(stats)
    } else {
        BitCompareStatus::Identical {
            frames: common_frames,
        }
    };

    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap, TrackId};

    fn make_track(id: i64, path: PathBuf, sr: u32) -> Track {
        Track {
            id: TrackId(id),
            path,
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 0,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties {
                codec: "WAV".into(),
                sample_rate: sr,
                channels: 2,
                ..Default::default()
            },
            replay_gain: ReplayGainInfo::default(),
            tags: TagMap::new(),
            rating: None,
            play_count: 0,
            in_library: false,
        }
    }

    fn write_wav(path: &std::path::Path, sr: u32, samples: &[(i16, i16)], trailing_junk: &[u8]) {
        let data_bytes = (samples.len() * 4) as u32;
        let junk_chunk = if trailing_junk.is_empty() {
            0_u32
        } else {
            8 + trailing_junk.len() as u32 + (trailing_junk.len() as u32 % 2)
        };
        let mut buf = Vec::with_capacity(44 + data_bytes as usize + junk_chunk as usize);
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&(36 + data_bytes + junk_chunk).to_le_bytes());
        buf.extend_from_slice(b"WAVEfmt ");
        buf.extend_from_slice(&16_u32.to_le_bytes());
        buf.extend_from_slice(&1_u16.to_le_bytes());
        buf.extend_from_slice(&2_u16.to_le_bytes());
        buf.extend_from_slice(&sr.to_le_bytes());
        buf.extend_from_slice(&(sr * 4).to_le_bytes());
        buf.extend_from_slice(&4_u16.to_le_bytes());
        buf.extend_from_slice(&16_u16.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&data_bytes.to_le_bytes());
        for &(l, r) in samples {
            buf.extend_from_slice(&l.to_le_bytes());
            buf.extend_from_slice(&r.to_le_bytes());
        }
        if !trailing_junk.is_empty() {
            buf.extend_from_slice(b"JUNK");
            buf.extend_from_slice(&(trailing_junk.len() as u32).to_le_bytes());
            buf.extend_from_slice(trailing_junk);
            if trailing_junk.len() % 2 == 1 {
                buf.push(0);
            }
        }
        std::fs::write(path, buf).unwrap();
    }

    #[test]
    fn bit_compare_ignores_container_tags_and_detects_single_sample_or_rate_diff() {
        let dir = std::env::temp_dir().join(format!(
            "rb_bitcmp_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let frames: Vec<(i16, i16)> = (0..1024).map(|i| ((i * 7) as i16, -(i * 5) as i16)).collect();
        let a_path = dir.join("a.wav");
        let b_same_diff_meta = dir.join("b_meta.wav");
        let mut altered = frames.clone();
        altered[500].0 = altered[500].0.wrapping_add(1);
        let c_diff_sample = dir.join("c_diff.wav");
        let d_diff_rate = dir.join("d_48k.wav");

        write_wav(&a_path, 44100, &frames, b"");
        write_wav(&b_same_diff_meta, 44100, &frames, b"TAGDATA12345");
        write_wav(&c_diff_sample, 44100, &altered, b"");
        write_wav(&d_diff_rate, 48000, &frames, b"");

        let ta = make_track(1, a_path, 44100);
        let tb = make_track(2, b_same_diff_meta, 44100);
        let tc = make_track(3, c_diff_sample, 44100);
        let td = make_track(4, d_diff_rate, 48000);

        let r_eq = bit_compare_tracks(&ta, &tb);
        assert_eq!(r_eq.status, BitCompareStatus::Identical { frames: 1024 });

        let r_diff = bit_compare_tracks(&ta, &tc);
        match r_diff.status {
            BitCompareStatus::SamplesDiffer(st) => {
                assert_eq!(st.differing_frames, 1);
                assert_eq!(st.first_diff_frame, 500);
                assert_eq!(st.max_abs_diff_lsb, 65536);
            }
            other => panic!("expected SamplesDiffer, got {other:?}"),
        }

        let r_rate = bit_compare_tracks(&ta, &td);
        assert!(matches!(r_rate.status, BitCompareStatus::MetadataMismatch { .. }));

        let _ = std::fs::remove_dir_all(&dir);
    }
}

