use super::spectrogram::{TranscodeAssessment, TranscodeVerdict, compute_spectrogram};
use crate::decoder::{TrackPcmStream, verify_symphonia_file};
use rayon::prelude::*;
use rb_core::{Track, TrackId};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, Default)]
pub struct VerifyOptions {
    pub check_transcodes: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifyStatus {
    OkMd5Verified,
    OkDecodedClean,
    NoMd5Header,
    Md5Mismatch,
    DecodedWithErrors {
        error_count: usize,
        first_error: String,
    },
    SkippedStream,
    Failed(String),
}

impl VerifyStatus {
    pub fn is_ok(&self) -> bool {
        matches!(self, Self::OkMd5Verified | Self::OkDecodedClean)
    }

    pub fn is_warning(&self) -> bool {
        matches!(self, Self::NoMd5Header | Self::SkippedStream)
    }

    pub fn is_error(&self) -> bool {
        matches!(
            self,
            Self::Md5Mismatch | Self::DecodedWithErrors { .. } | Self::Failed(_)
        )
    }
}

#[derive(Debug, Clone)]
pub struct TrackVerifyResult {
    pub track_id: TrackId,
    pub path: PathBuf,
    pub title: String,
    pub codec: String,
    pub sample_rate: u32,
    pub channels: usize,
    pub declared_frames: u64,
    pub decoded_frames: u64,
    pub duration_ms: u64,
    pub status: VerifyStatus,
    pub transcode: Option<TranscodeAssessment>,
}

#[derive(Debug, Clone, Default)]
pub struct VerifySummary {
    pub total: usize,
    pub ok_count: usize,
    pub warn_count: usize,
    pub error_count: usize,
    pub transcode_checked: bool,
    pub suspected_transcodes: usize,
    pub results: Vec<TrackVerifyResult>,
}

struct FileVerifyProbe {
    sample_rate: u32,
    channels: usize,
    declared_frames: u64,
    decoded_frames: u64,
    status: VerifyStatus,
}

fn verify_file_path(path: &std::path::Path) -> FileVerifyProbe {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);

    if matches!(ext.as_deref(), Some("ape" | "wv" | "mpc" | "mp+" | "mpp")) {
        return verify_custom_native_file(path);
    }

    match verify_symphonia_file(path) {
        Ok(out) => {
            let status = if out.decode_errors > 0 {
                VerifyStatus::DecodedWithErrors {
                    error_count: out.decode_errors,
                    first_error: out
                        .first_decode_error
                        .unwrap_or_else(|| "decode error".to_string()),
                }
            } else if out.verify_ok == Some(false) {
                VerifyStatus::Md5Mismatch
            } else if out.verify_ok == Some(true) {
                VerifyStatus::OkMd5Verified
            } else if out.codec_is_flac && !out.has_md5 {
                if out.declared_frames > 0 && out.decoded_frames < out.declared_frames {
                    VerifyStatus::DecodedWithErrors {
                        error_count: 1,
                        first_error: format!(
                            "Truncated stream ({} / {} frames decoded)",
                            out.decoded_frames, out.declared_frames
                        ),
                    }
                } else {
                    VerifyStatus::NoMd5Header
                }
            } else {
                VerifyStatus::OkDecodedClean
            };
            FileVerifyProbe {
                sample_rate: out.sample_rate,
                channels: out.channels,
                declared_frames: out.declared_frames,
                decoded_frames: out.decoded_frames,
                status,
            }
        }
        Err(sym_err) => {
            if matches!(ext.as_deref(), Some("opus" | "mkv" | "webm"))
                && rb_core::tools::find_existing_tool_binary("ffmpeg", None).is_some()
            {
                return verify_via_pcm_stream(path);
            }
            FileVerifyProbe {
                sample_rate: 0,
                channels: 0,
                declared_frames: 0,
                decoded_frames: 0,
                status: VerifyStatus::Failed(sym_err.to_string()),
            }
        }
    }
}

fn verify_custom_native_file(path: &std::path::Path) -> FileVerifyProbe {
    match TrackPcmStream::open_strict_native(path, None) {
        Ok(stream) => drain_stream_verify(stream),
        Err(e) => FileVerifyProbe {
            sample_rate: 0,
            channels: 0,
            declared_frames: 0,
            decoded_frames: 0,
            status: VerifyStatus::Failed(e.to_string()),
        },
    }
}

fn verify_via_pcm_stream(path: &std::path::Path) -> FileVerifyProbe {
    match TrackPcmStream::open(path, None) {
        Ok(stream) => drain_stream_verify(stream),
        Err(e) => FileVerifyProbe {
            sample_rate: 0,
            channels: 0,
            declared_frames: 0,
            decoded_frames: 0,
            status: VerifyStatus::Failed(e.to_string()),
        },
    }
}

fn drain_stream_verify(mut stream: TrackPcmStream) -> FileVerifyProbe {
    let mut buf = Vec::new();
    let mut decoded_frames = 0_u64;
    loop {
        match stream.next_native_i32_block(&mut buf) {
            Ok(Some(frames)) => decoded_frames += frames,
            Ok(None) => {
                let status = if stream.total_frames > 0 && decoded_frames < stream.total_frames {
                    VerifyStatus::DecodedWithErrors {
                        error_count: 1,
                        first_error: format!(
                            "Truncated stream ({} / {} frames decoded)",
                            decoded_frames, stream.total_frames
                        ),
                    }
                } else {
                    VerifyStatus::OkDecodedClean
                };
                return FileVerifyProbe {
                    sample_rate: stream.rate,
                    channels: stream.channels,
                    declared_frames: stream.total_frames,
                    decoded_frames,
                    status,
                };
            }
            Err(e) => {
                return FileVerifyProbe {
                    sample_rate: stream.rate,
                    channels: stream.channels,
                    declared_frames: stream.total_frames,
                    decoded_frames,
                    status: VerifyStatus::Failed(e.to_string()),
                };
            }
        }
    }
}

fn track_display_title(t: &Track) -> String {
    let artist = t.tags.get_first("ARTIST").unwrap_or("");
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
    if artist.is_empty() {
        title
    } else {
        format!("{artist} - {title}")
    }
}

/// Verifies file integrity across all tracks in parallel (deduplicating CUE subsongs by path).
pub fn verify_tracks(tracks: &[Track]) -> VerifySummary {
    verify_tracks_with_options(tracks, VerifyOptions::default())
}

/// Verifies file integrity and optionally runs spectral transcode detection in parallel.
pub fn verify_tracks_with_options(tracks: &[Track], opts: VerifyOptions) -> VerifySummary {
    let mut unique_paths: Vec<PathBuf> = Vec::new();
    let mut seen: HashMap<PathBuf, usize> = HashMap::new();
    for t in tracks {
        if !t.is_stream() && !seen.contains_key(&t.path) {
            let idx = unique_paths.len();
            seen.insert(t.path.clone(), idx);
            unique_paths.push(t.path.clone());
        }
    }

    let probes: Vec<FileVerifyProbe> = unique_paths
        .par_iter()
        .map(|p| verify_file_path(p))
        .collect();

    let transcode_probes: Vec<Option<TranscodeAssessment>> = if opts.check_transcodes {
        tracks
            .par_iter()
            .map(|t| {
                if t.is_stream() {
                    return None;
                }
                let probe = &probes[seen[&t.path]];
                if probe.status.is_error() {
                    return None;
                }
                compute_spectrogram(t, 128, 256)
                    .ok()
                    .map(|spec| spec.assessment)
            })
            .collect()
    } else {
        vec![None; tracks.len()]
    };

    let mut summary = VerifySummary {
        total: tracks.len(),
        transcode_checked: opts.check_transcodes,
        ..Default::default()
    };

    for (t_idx, t) in tracks.iter().enumerate() {
        let result = if t.is_stream() {
            summary.warn_count += 1;
            TrackVerifyResult {
                track_id: t.id,
                path: t.path.clone(),
                title: track_display_title(t),
                codec: t.audio.codec.clone(),
                sample_rate: t.audio.sample_rate,
                channels: t.audio.channels as usize,
                declared_frames: 0,
                decoded_frames: 0,
                duration_ms: t.effective_duration_ms(),
                status: VerifyStatus::SkippedStream,
                transcode: None,
            }
        } else {
            let idx = seen[&t.path];
            let probe = &probes[idx];
            if probe.status.is_ok() {
                summary.ok_count += 1;
            } else if probe.status.is_warning() {
                summary.warn_count += 1;
            } else {
                summary.error_count += 1;
            }
            let rate = if probe.sample_rate > 0 {
                probe.sample_rate
            } else {
                t.audio.sample_rate
            };
            let duration_ms = if rate > 0 && probe.decoded_frames > 0 {
                (probe.decoded_frames * 1000) / rate as u64
            } else {
                t.effective_duration_ms()
            };
            let transcode = transcode_probes[t_idx].clone();
            if let Some(ref tc) = transcode
                && matches!(
                    tc.verdict,
                    TranscodeVerdict::SuspectedTranscode | TranscodeVerdict::FakeHiRes
                )
            {
                summary.suspected_transcodes += 1;
            }
            TrackVerifyResult {
                track_id: t.id,
                path: t.path.clone(),
                title: track_display_title(t),
                codec: t.audio.codec.clone(),
                sample_rate: rate,
                channels: if probe.channels > 0 {
                    probe.channels
                } else {
                    t.audio.channels as usize
                },
                declared_frames: probe.declared_frames,
                decoded_frames: probe.decoded_frames,
                duration_ms,
                status: probe.status.clone(),
                transcode,
            }
        };
        summary.results.push(result);
    }

    summary
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoder::verify_symphonia_source;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap};
    use std::io::Cursor;
    use symphonia::core::io::MediaSourceStream;

    fn make_track(id: i64, path: PathBuf, codec: &str) -> Track {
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
                codec: codec.into(),
                sample_rate: 44100,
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

    fn write_wav_pcm16(path: &std::path::Path, frames: usize, freq_hz: f32) {
        let sr = 44100_u32;
        let ch = 2_u16;
        let data_bytes = (frames * ch as usize * 2) as u32;
        let mut buf = Vec::with_capacity(44 + data_bytes as usize);
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        buf.extend_from_slice(b"WAVEfmt ");
        buf.extend_from_slice(&16_u32.to_le_bytes());
        buf.extend_from_slice(&1_u16.to_le_bytes());
        buf.extend_from_slice(&ch.to_le_bytes());
        buf.extend_from_slice(&sr.to_le_bytes());
        buf.extend_from_slice(&(sr * ch as u32 * 2).to_le_bytes());
        buf.extend_from_slice(&(ch * 2).to_le_bytes());
        buf.extend_from_slice(&16_u16.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&data_bytes.to_le_bytes());
        for i in 0..frames {
            let s = (((i as f32 / sr as f32) * freq_hz * std::f32::consts::TAU).sin()
                * 0.25
                * i16::MAX as f32) as i16;
            buf.extend_from_slice(&s.to_le_bytes());
            buf.extend_from_slice(&s.to_le_bytes());
        }
        std::fs::write(path, buf).unwrap();
    }

    // Minimal valid 1-frame mono 16-bit FLAC builder for MD5 verification unit test.
    fn build_minimal_flac(samples: &[i16], md5_override: Option<[u8; 16]>) -> Vec<u8> {
        fn crc8(data: &[u8]) -> u8 {
            let mut crc = 0_u8;
            for &b in data {
                crc ^= b;
                for _ in 0..8 {
                    crc = if crc & 0x80 != 0 {
                        (crc << 1) ^ 0x07
                    } else {
                        crc << 1
                    };
                }
            }
            crc
        }
        fn crc16(data: &[u8]) -> u16 {
            let mut crc = 0_u16;
            for &b in data {
                crc ^= (b as u16) << 8;
                for _ in 0..8 {
                    crc = if crc & 0x8000 != 0 {
                        (crc << 1) ^ 0x8005
                    } else {
                        crc << 1
                    };
                }
            }
            crc
        }
        fn pcm_md5(samples: &[i16]) -> [u8; 16] {
            // Standard RFC 1321 MD5 over little-endian 16-bit PCM bytes.
            const S: [u32; 64] = [
                7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9,
                14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23,
                4, 11, 16, 23, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
            ];
            const K: [u32; 64] = [
                0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
                0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
                0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
                0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
                0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
                0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
                0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
                0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
                0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
                0xeb86d391,
            ];
            let mut msg = Vec::with_capacity(samples.len() * 2 + 64);
            for &s in samples {
                msg.extend_from_slice(&s.to_le_bytes());
            }
            let bit_len = (msg.len() as u64) * 8;
            msg.push(0x80);
            while (msg.len() % 64) != 56 {
                msg.push(0);
            }
            msg.extend_from_slice(&bit_len.to_le_bytes());
            let (mut a0, mut b0, mut c0, mut d0) =
                (0x67452301_u32, 0xefcdab89_u32, 0x98badcfe_u32, 0x10325476_u32);
            for chunk in msg.chunks_exact(64) {
                let mut m = [0_u32; 16];
                for (i, w) in m.iter_mut().enumerate() {
                    *w = u32::from_le_bytes(chunk[i * 4..i * 4 + 4].try_into().unwrap());
                }
                let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
                for i in 0..64 {
                    let (f, g) = match i {
                        0..=15 => ((b & c) | ((!b) & d), i),
                        16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                        32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                        _ => (c ^ (b | (!d)), (7 * i) % 16),
                    };
                    let tmp = d;
                    d = c;
                    c = b;
                    b = b.wrapping_add(
                        a.wrapping_add(f)
                            .wrapping_add(K[i])
                            .wrapping_add(m[g])
                            .rotate_left(S[i]),
                    );
                    a = tmp;
                }
                a0 = a0.wrapping_add(a);
                b0 = b0.wrapping_add(b);
                c0 = c0.wrapping_add(c);
                d0 = d0.wrapping_add(d);
            }
            let mut out = [0_u8; 16];
            out[0..4].copy_from_slice(&a0.to_le_bytes());
            out[4..8].copy_from_slice(&b0.to_le_bytes());
            out[8..12].copy_from_slice(&c0.to_le_bytes());
            out[12..16].copy_from_slice(&d0.to_le_bytes());
            out
        }

        let n = samples.len() as u32;
        assert!(n >= 16 && n <= 65535);
        let md5 = md5_override.unwrap_or_else(|| pcm_md5(samples));

        let mut flac = Vec::new();
        flac.extend_from_slice(b"fLaC");
        // STREAMINFO (last block = 0x80, type = 0, len = 34)
        flac.push(0x80);
        flac.extend_from_slice(&[0x00, 0x00, 0x22]);
        flac.extend_from_slice(&(n as u16).to_be_bytes()); // min blocksize
        flac.extend_from_slice(&(n as u16).to_be_bytes()); // max blocksize
        flac.extend_from_slice(&[0, 0, 0]); // min framesize
        flac.extend_from_slice(&[0, 0, 0]); // max framesize
        // 20-bit SR (44100=0xAC44), 3-bit ch-1 (0), 5-bit bps-1 (15), 36-bit total samples
        let packed: u64 = ((44100_u64) << 44) | (15_u64 << 36) | (n as u64);
        flac.extend_from_slice(&packed.to_be_bytes());
        flac.extend_from_slice(&md5);

        // Single FLAC frame: sync 0xFFF8 (fixed blocksize), 0x79 (reserved blocksize from header + 44.1kHz),
        // 0x08 (mono + 16-bit + 0), frame_number=0, blocksize-1 (16-bit BE), crc8
        let frame_start = flac.len();
        flac.extend_from_slice(&[0xFF, 0xF8, 0x79, 0x08, 0x00]);
        flac.extend_from_slice(&((n - 1) as u16).to_be_bytes());
        let h_crc = crc8(&flac[frame_start..]);
        flac.push(h_crc);
        // Subframe header: type VERBATIM (1 -> byte 0x02) + big-endian i16 samples
        flac.push(0x02);
        for &s in samples {
            flac.extend_from_slice(&s.to_be_bytes());
        }
        let f_crc = crc16(&flac[frame_start..]);
        flac.extend_from_slice(&f_crc.to_be_bytes());
        flac
    }

    #[test]
    fn verify_symphonia_detects_valid_and_corrupted_flac_md5() {
        let samples: Vec<i16> = (0..128).map(|i| (i * 137) as i16).collect();
        let valid_flac = build_minimal_flac(&samples, None);
        let mss = MediaSourceStream::new(Box::new(Cursor::new(valid_flac)), Default::default());
        let ok = verify_symphonia_source(mss, std::path::Path::new("valid.flac")).unwrap();
        assert!(ok.codec_is_flac);
        assert!(ok.has_md5);
        assert_eq!(ok.verify_ok, Some(true));
        assert_eq!(ok.decode_errors, 0);
        assert_eq!(ok.decoded_frames, 128);

        let bad_md5 = build_minimal_flac(&samples, Some([0xAB; 16]));
        let mss_bad = MediaSourceStream::new(Box::new(Cursor::new(bad_md5)), Default::default());
        let mismatch = verify_symphonia_source(mss_bad, std::path::Path::new("bad_md5.flac")).unwrap();
        assert_eq!(mismatch.verify_ok, Some(false));

        let no_md5 = build_minimal_flac(&samples, Some([0x00; 16]));
        let mss_none = MediaSourceStream::new(Box::new(Cursor::new(no_md5)), Default::default());
        let none_out = verify_symphonia_source(mss_none, std::path::Path::new("nomd5.flac")).unwrap();
        assert!(!none_out.has_md5);
        assert_eq!(none_out.verify_ok, None);
    }

    #[test]
    fn verify_tracks_reports_clean_wav_missing_file_and_corrupt_header() {
        let dir = std::env::temp_dir().join(format!(
            "rb_verify_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let wav_path = dir.join("clean.wav");
        write_wav_pcm16(&wav_path, 4410, 440.0);

        let corrupt_path = dir.join("broken.flac");
        std::fs::write(&corrupt_path, b"not a valid flac file").unwrap();

        let missing_path = dir.join("missing.flac");

        let summary = verify_tracks(&[
            make_track(1, wav_path, "WAV"),
            make_track(2, corrupt_path, "FLAC"),
            make_track(3, missing_path, "FLAC"),
        ]);
        assert_eq!(summary.total, 3);
        assert_eq!(summary.ok_count, 1);
        assert_eq!(summary.error_count, 2);
        assert_eq!(summary.results[0].status, VerifyStatus::OkDecodedClean);
        assert!(summary.results[1].status.is_error());
        assert!(summary.results[2].status.is_error());

        let _ = std::fs::remove_dir_all(&dir);
    }
}

