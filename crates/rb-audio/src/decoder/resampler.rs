use crate::AudioError;
use rubato::audioadapter_buffers::owned::InterleavedOwned;
use rubato::{Fft, FixedSync, Indexing, Resampler};

/// Stereo FFT resampler with reusable scratch buffers and partial-chunk tail flushing.
pub(super) struct StereoResampler {
    inner: Option<Fft<f32>>,
    in_buf: Vec<f32>,
    in_pos: usize,
    chunk_scratch: Vec<f32>,
    out_scratch: Vec<f32>,
}

impl StereoResampler {
    pub(super) fn new(src_rate: u32, out_rate: u32) -> Result<Self, AudioError> {
        Ok(Self {
            inner: build_resampler(src_rate, out_rate)?,
            in_buf: Vec::new(),
            in_pos: 0,
            chunk_scratch: Vec::new(),
            out_scratch: Vec::new(),
        })
    }

    pub(super) fn reconfigure(&mut self, src_rate: u32, out_rate: u32) -> Result<(), AudioError> {
        self.inner = build_resampler(src_rate, out_rate)?;
        self.in_buf.clear();
        self.in_pos = 0;
        Ok(())
    }

    pub(super) fn reset(&mut self) {
        if let Some(ref mut rs) = self.inner {
            rs.reset();
        }
        self.in_buf.clear();
        self.in_pos = 0;
    }

    pub(super) fn process_stereo(
        &mut self,
        stereo: &mut Vec<f32>,
        mut on_block: impl FnMut(&mut Vec<f32>),
    ) -> Result<(), AudioError> {
        let Some(ref mut rs) = self.inner else {
            on_block(stereo);
            return Ok(());
        };
        self.in_buf.extend_from_slice(stereo);
        let chunk_frames = rs.input_frames_next();
        let chunk_samples = chunk_frames * 2;
        let mut offset = self.in_pos;
        while self.in_buf.len().saturating_sub(offset) >= chunk_samples {
            self.chunk_scratch.clear();
            self.chunk_scratch
                .extend_from_slice(&self.in_buf[offset..offset + chunk_samples]);
            offset += chunk_samples;
            run_resampler_chunk(
                rs,
                &mut self.chunk_scratch,
                &mut self.out_scratch,
                chunk_frames,
                None,
                &mut on_block,
            )?;
        }
        self.in_pos = offset;
        if self.in_pos >= self.in_buf.len() {
            self.in_buf.clear();
            self.in_pos = 0;
        } else if self.in_pos >= 16_384 {
            self.in_buf.drain(..self.in_pos);
            self.in_pos = 0;
        }
        Ok(())
    }

    pub(super) fn flush_tail(
        &mut self,
        mut on_block: impl FnMut(&mut Vec<f32>),
    ) -> Result<(), AudioError> {
        let Some(ref mut rs) = self.inner else {
            return Ok(());
        };
        if self.in_pos >= self.in_buf.len() {
            return Ok(());
        }
        let tail = &self.in_buf[self.in_pos..];
        let rem_frames = tail.len() / 2;
        let chunk_in = rs.input_frames_next();
        self.chunk_scratch.clear();
        self.chunk_scratch.extend_from_slice(tail);
        self.chunk_scratch.resize(chunk_in * 2, 0.0);
        let indexing = Indexing::new().partial_len(rem_frames.min(chunk_in));
        run_resampler_chunk(
            rs,
            &mut self.chunk_scratch,
            &mut self.out_scratch,
            chunk_in,
            Some(&indexing),
            &mut on_block,
        )?;
        self.in_buf.clear();
        self.in_pos = 0;
        Ok(())
    }
}

fn build_resampler(src_rate: u32, out_rate: u32) -> Result<Option<Fft<f32>>, AudioError> {
    if src_rate < 8000 || out_rate < 8000 {
        return Err(AudioError::Decode(format!(
            "Invalid resampler sample rates: {src_rate} Hz -> {out_rate} Hz"
        )));
    }
    if src_rate != out_rate {
        Ok(Some(
            Fft::<f32>::new(src_rate as usize, out_rate as usize, 1024, 2, FixedSync::Both)
                .map_err(|e| AudioError::Decode(e.to_string()))?,
        ))
    } else {
        Ok(None)
    }
}

fn run_resampler_chunk(
    rs: &mut Fft<f32>,
    chunk_scratch: &mut Vec<f32>,
    out_scratch: &mut Vec<f32>,
    chunk_frames: usize,
    indexing: Option<&Indexing>,
    on_block: &mut impl FnMut(&mut Vec<f32>),
) -> Result<(), AudioError> {
    let in_vec = std::mem::take(chunk_scratch);
    let in_buf = InterleavedOwned::new_from(in_vec, 2, chunk_frames)
        .map_err(|e| AudioError::Decode(e.to_string()))?;
    let out_frames = rs.output_frames_next();
    let mut out_vec = std::mem::take(out_scratch);
    out_vec.resize(out_frames * 2, 0.0);
    let mut out_buf = InterleavedOwned::new_from(out_vec, 2, out_frames)
        .map_err(|e| AudioError::Decode(e.to_string()))?;
    let (_, produced) = rs
        .process_into_buffer(&in_buf, &mut out_buf, indexing)
        .map_err(|e| AudioError::Decode(e.to_string()))?;
    *chunk_scratch = in_buf.take_data();
    let mut data = out_buf.take_data();
    data.truncate((produced * 2).min(data.len()));
    on_block(&mut data);
    *out_scratch = data;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passthrough_resampler_forwards_stereo_without_buffering() {
        let mut rs = StereoResampler::new(48_000, 48_000).unwrap();
        let mut input = vec![0.25_f32, -0.25, 0.5, -0.5];
        let mut collected = Vec::new();
        rs.process_stereo(&mut input, |block| collected.extend_from_slice(block))
            .unwrap();
        assert_eq!(collected, vec![0.25, -0.25, 0.5, -0.5]);
        rs.flush_tail(|block| collected.extend_from_slice(block))
            .unwrap();
        assert_eq!(collected.len(), 4);
    }

    #[test]
    fn resampler_upsamples_and_flushes_tail_cleanly() {
        let mut rs = StereoResampler::new(44_100, 48_000).unwrap();
        let mut input = vec![0.2_f32; 4096];
        let mut total = 0_usize;
        rs.process_stereo(&mut input, |block| total += block.len())
            .unwrap();
        rs.flush_tail(|block| total += block.len()).unwrap();
        assert!(total > 0);
        assert_eq!(total % 2, 0);
    }
}

