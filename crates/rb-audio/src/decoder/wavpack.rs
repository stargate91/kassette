use crate::AudioError;
use oxideav_wavpack::{
    Flags, HEADER_LEN, MAGIC, SAMPLE_RATE_INDEX_CUSTOM, STANDARD_SAMPLE_RATES,
    leading_non_block_bytes, parse_block, parse_block_header, stream_sample_rate,
};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Clone, Copy)]
struct WvBlockEntry {
    offset: u64,
    len: usize,
    block_index: u64,
    block_samples: u32,
    flags: Flags,
}

pub(crate) struct WavPackFileDecoder {
    file: File,
    entries: Vec<WvBlockEntry>,
    corr_file: Option<File>,
    corr_entries: Vec<WvBlockEntry>,
    sample_rate: u32,
    channels: usize,
    total_frames: u64,
    next_entry: usize,
    skip_frames: usize,
    block_buf: Vec<u8>,
    corr_buf: Vec<u8>,
    native_scratch: Vec<f32>,
    logged_missing_corr: bool,
}

impl WavPackFileDecoder {
    pub(crate) fn open(path: &Path, start_offset_ms: u64) -> Result<Self, AudioError> {
        let mut file = File::open(path)?;
        let entries = scan_wv_entries(&mut file)?;
        if entries.is_empty() {
            return Err(AudioError::Decode("WavPack file contains no audio blocks".into()));
        }

        let first = &entries[0];
        let mut first_buf = vec![0_u8; first.len];
        file.seek(SeekFrom::Start(first.offset))?;
        file.read_exact(&mut first_buf)?;
        let sample_rate = if first.flags.sample_rate_index == SAMPLE_RATE_INDEX_CUSTOM {
            stream_sample_rate(&first_buf)
                .map_err(|e| AudioError::Decode(format!("WavPack sample rate error: {e}")))?
                .ok_or_else(|| AudioError::Decode("WavPack custom sample rate missing".into()))?
        } else {
            STANDARD_SAMPLE_RATES
                .get(first.flags.sample_rate_index as usize)
                .copied()
                .ok_or_else(|| AudioError::Decode("Invalid WavPack sample rate index".into()))?
        };
        let channels = if first.flags.mono { 1 } else { 2 };
        let last = entries.last().expect("non-empty entries");
        let total_frames = last.block_index + last.block_samples as u64;

        let wvc_path = path.with_extension("wvc");
        let (corr_file, corr_entries) = if wvc_path.is_file() {
            let mut cf = File::open(&wvc_path).map_err(|e| {
                AudioError::Decode(format!(
                    "Failed to open WavPack correction file '{}': {e}",
                    wvc_path.display()
                ))
            })?;
            let ce = scan_wv_entries(&mut cf).map_err(|e| {
                AudioError::Decode(format!(
                    "Failed to scan WavPack correction file '{}': {e}",
                    wvc_path.display()
                ))
            })?;
            if ce.is_empty() {
                return Err(AudioError::Decode(format!(
                    "WavPack correction file '{}' contains no audio blocks",
                    wvc_path.display()
                )));
            }
            (Some(cf), ce)
        } else {
            (None, Vec::new())
        };

        let mut dec = Self {
            file,
            entries,
            corr_file,
            corr_entries,
            sample_rate,
            channels,
            total_frames,
            next_entry: 0,
            skip_frames: 0,
            block_buf: first_buf,
            corr_buf: Vec::new(),
            native_scratch: Vec::new(),
            logged_missing_corr: false,
        };
        if start_offset_ms > 0 && !dec.seek_ms(start_offset_ms) {
            return Err(AudioError::Decode(format!(
                "WavPack initial seek to {start_offset_ms} ms failed"
            )));
        }
        Ok(dec)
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
        if self.entries.is_empty() {
            return false;
        }
        let target_frame = ((abs_ms as u128 * self.sample_rate as u128) / 1000) as u64;
        let clamped = target_frame.min(self.total_frames.saturating_sub(1));
        let idx = self
            .entries
            .partition_point(|e| e.block_index + e.block_samples as u64 <= clamped);
        if let Some(entry) = self.entries.get(idx) {
            self.next_entry = idx;
            self.skip_frames = clamped.saturating_sub(entry.block_index) as usize;
            true
        } else {
            self.next_entry = self.entries.len();
            self.skip_frames = 0;
            false
        }
    }

    pub(crate) fn read_native_into(&mut self, dst: &mut Vec<f32>) -> Result<Option<u64>, AudioError> {
        dst.clear();
        while self.next_entry < self.entries.len() {
            let entry = self.entries[self.next_entry];
            self.next_entry += 1;

            self.block_buf.resize(entry.len, 0);
            self.file.seek(SeekFrom::Start(entry.offset))?;
            self.file.read_exact(&mut self.block_buf)?;
            let (block, _) = parse_block(&self.block_buf)
                .map_err(|e| AudioError::Decode(format!("WavPack parse error: {e}")))?;

            let corr_entry = self
                .corr_entries
                .iter()
                .find(|c| c.block_index == entry.block_index && c.block_samples == entry.block_samples)
                .copied();

            let mut used_float = false;
            if self.corr_file.is_some()
                && corr_entry.is_none()
                && !self.logged_missing_corr
            {
                tracing::warn!(
                    "WavPack .wvc correction block missing at block_index={}; decoding lossy layer",
                    entry.block_index
                );
                self.logged_missing_corr = true;
            }
            let decoded_ints = if let (Some(cf), Some(ce)) = (self.corr_file.as_mut(), corr_entry) {
                self.corr_buf.resize(ce.len, 0);
                cf.seek(SeekFrom::Start(ce.offset))?;
                cf.read_exact(&mut self.corr_buf)?;
                let (corr_block, _) = parse_block(&self.corr_buf)
                    .map_err(|e| AudioError::Decode(format!("WavPack .wvc parse error: {e}")))?;
                block
                    .decode_samples_with_correction(&corr_block)
                    .map_err(|e| AudioError::Decode(format!("WavPack hybrid decode error: {e}")))?
            } else if entry.flags.float_data {
                used_float = true;
                Vec::new()
            } else {
                block
                    .decode_samples()
                    .map_err(|e| AudioError::Decode(format!("WavPack decode error: {e}")))?
            };

            let ch = self.channels;
            let skip = self.skip_frames.min(entry.block_samples as usize);
            self.skip_frames = self.skip_frames.saturating_sub(skip);
            let skip_samples = skip * ch;

            if used_float {
                let decoded_f32 = block
                    .decode_samples_f32()
                    .map_err(|e| AudioError::Decode(format!("WavPack float decode error: {e}")))?;
                if skip_samples >= decoded_f32.len() {
                    continue;
                }
                dst.extend_from_slice(&decoded_f32[skip_samples..]);
            } else {
                if skip_samples >= decoded_ints.len() {
                    continue;
                }
                if entry.flags.float_data {
                    for &bits in &decoded_ints[skip_samples..] {
                        dst.push(f32::from_bits(bits as u32));
                    }
                } else {
                    let bits = entry.flags.bytes_per_sample() * 8;
                    let denom = (1_u64 << (bits.saturating_sub(1))) as f32;
                    dst.reserve(decoded_ints.len() - skip_samples);
                    for &s in &decoded_ints[skip_samples..] {
                        dst.push(s as f32 / denom);
                    }
                }
            }
            return Ok(Some((dst.len() / ch) as u64));
        }
        Ok(None)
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
                for &s in &scratch {
                    dst.push(s);
                    dst.push(s);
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

fn scan_wv_entries(file: &mut File) -> Result<Vec<WvBlockEntry>, AudioError> {
    let file_len = file.metadata()?.len();
    file.seek(SeekFrom::Start(0))?;
    let probe_len = (file_len as usize).min(64 * 1024);
    let mut prefix = vec![0_u8; probe_len];
    file.read_exact(&mut prefix)?;
    let mut offset = leading_non_block_bytes(&prefix) as u64;
    if prefix.get(offset as usize..offset as usize + 4) != Some(MAGIC.as_slice()) {
        return Err(AudioError::Decode("Missing WavPack 'wvpk' magic header".into()));
    }

    let mut entries = Vec::new();
    let mut hdr_buf = [0_u8; HEADER_LEN];
    let mut prev_block_index: Option<u64> = None;

    while offset + HEADER_LEN as u64 <= file_len {
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(&mut hdr_buf).map_err(|e| {
            AudioError::Decode(format!(
                "WavPack truncated block header at offset {offset}/{file_len}: {e}"
            ))
        })?;
        if &hdr_buf[..4] != MAGIC {
            // Trailing APEv2/ID3 tags after valid WavPack blocks start cleanly here;
            // fail fast if no valid WavPack blocks preceded it.
            if entries.is_empty() {
                return Err(AudioError::Decode(format!(
                    "Missing WavPack 'wvpk' magic header at offset {offset}"
                )));
            }
            tracing::debug!("WavPack scan stopped at trailing tag/block offset {offset}/{file_len}");
            break;
        }
        let (hdr, _) = parse_block_header(&hdr_buf)
            .map_err(|e| AudioError::Decode(format!("WavPack header parse error: {e}")))?;
        let total_block_len = 8_u64 + hdr.ck_size as u64;
        if total_block_len < HEADER_LEN as u64 || offset + total_block_len > file_len {
            return Err(AudioError::Decode(format!(
                "WavPack invalid block length {total_block_len} at offset {offset} (file len {file_len})"
            )));
        }
        if hdr.is_audio_block() {
            // Multichannel (>2ch) streams split one frame range across multiple linked blocks;
            // route cleanly to FFmpeg for multichannel .wv while handling 1ch/2ch natively.
            let single_set_bits = (1_u32 << 11) | (1_u32 << 12);
            if (hdr.flags.raw & single_set_bits) != single_set_bits
                || prev_block_index == Some(hdr.block_index as u64)
            {
                return Err(AudioError::UnsupportedNative(
                    "Multichannel WavPack stream uses FFmpeg backend".into(),
                ));
            }
            prev_block_index = Some(hdr.block_index as u64);
            entries.push(WvBlockEntry {
                offset,
                len: total_block_len as usize,
                block_index: hdr.block_index as u64,
                block_samples: hdr.block_samples,
                flags: hdr.flags,
            });
        }
        offset += total_block_len;
    }

    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxideav_wavpack::{encode_stream_stereo, set_stream_sample_rate};

    #[test]
    fn wavpack_file_decoder_decodes_and_seeks_lossless_stream() {
        let frames = 22_050_usize;
        let mut pcm = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let s = ((i as f32 * 440.0 * std::f32::consts::TAU / 44_100.0).sin() * 12_000.0)
                .round() as i32;
            pcm.push(s);
            pcm.push(-s);
        }
        let raw = encode_stream_stereo(&pcm, 4_096, 2).expect("encode wavpack");
        let encoded = set_stream_sample_rate(&raw, 44_100).expect("set rate");
        let tmp = std::env::temp_dir().join("kassette_test_wavpack_decode.wv");
        std::fs::write(&tmp, &encoded).expect("write wv");

        let mut dec = WavPackFileDecoder::open(&tmp, 0).expect("open wv");
        assert_eq!(dec.sample_rate(), 44_100);
        assert_eq!(dec.channels(), 2);
        assert_eq!(dec.total_frames(), frames as u64);

        let mut out = Vec::new();
        let mut decoded_frames = 0_u64;
        while let Some(n) = dec.read_stereo_into(&mut out).expect("read wv") {
            decoded_frames += n;
        }
        assert_eq!(decoded_frames, frames as u64);

        assert!(dec.seek_ms(250));
        let mut tail_frames = 0_u64;
        while let Some(n) = dec.read_stereo_into(&mut out).expect("read wv tail") {
            tail_frames += n;
        }
        assert_eq!(tail_frames, (frames / 2) as u64);

        let _ = std::fs::remove_file(&tmp);
    }
}
