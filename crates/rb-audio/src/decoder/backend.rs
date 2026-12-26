use super::ape::ApeFileDecoder;
use super::ffmpeg::FfmpegDecoder;
use super::musepack::MpcWorkerDecoder;
use super::symphonia::SymphoniaDecoder;
use super::wavpack::WavPackFileDecoder;
use crate::AudioError;
use std::path::Path;

pub(crate) fn prefers_ffmpeg_container(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    matches!(ext.as_deref(), Some("mkv" | "webm" | "opus"))
        && rb_core::tools::find_existing_tool_binary("ffmpeg", None).is_some()
}

pub(super) enum DecoderBackend {
    Symphonia(SymphoniaDecoder),
    Ape(Box<ApeFileDecoder>),
    WavPack(WavPackFileDecoder),
    Musepack(MpcWorkerDecoder),
    Ffmpeg(FfmpegDecoder),
}

impl DecoderBackend {
    pub(super) fn open_native(
        path: &Path,
        start_offset_ms: u64,
    ) -> Result<(Self, u32, usize, u64), AudioError> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        match ext.as_deref() {
            Some("ape") => {
                let dec = ApeFileDecoder::open(path, start_offset_ms)?;
                let rate = dec.sample_rate();
                let ch = dec.channels();
                let total = dec.total_frames();
                Ok((Self::Ape(Box::new(dec)), rate, ch, total))
            }
            Some("wv") => {
                let dec = WavPackFileDecoder::open(path, start_offset_ms)?;
                let rate = dec.sample_rate();
                let ch = dec.channels();
                let total = dec.total_frames();
                Ok((Self::WavPack(dec), rate, ch, total))
            }
            Some("mpc" | "mp+" | "mpp") => {
                let dec = MpcWorkerDecoder::open(path, start_offset_ms)?;
                let rate = dec.sample_rate();
                let ch = dec.channels();
                let total = dec.total_frames();
                Ok((Self::Musepack(dec), rate, ch, total))
            }
            _ if prefers_ffmpeg_container(path) => Err(AudioError::Decode(
                "prefer FFmpeg decoder for Matroska/WebM/Opus container".into(),
            )),
            _ => {
                let (sym, rate, ch) = SymphoniaDecoder::open_path(path, start_offset_ms)?;
                let total = sym.total_frames();
                Ok((Self::Symphonia(sym), rate, ch, total))
            }
        }
    }

    pub(super) fn read_native_i32_into(&mut self, dst: &mut Vec<i32>) -> Result<Option<u64>, AudioError> {
        match self {
            Self::Symphonia(s) => s.read_native_i32_into(dst),
            _ => {
                let mut fbuf = Vec::new();
                let res = self.read_native_into(&mut fbuf)?;
                dst.clear();
                if res.is_some() {
                    dst.reserve(fbuf.len());
                    for s in fbuf {
                        let scaled = (s as f64 * 2_147_483_648.0).round();
                        dst.push(scaled.clamp(i32::MIN as f64, i32::MAX as f64) as i32);
                    }
                }
                Ok(res)
            }
        }
    }

    pub(super) fn read_native_into(&mut self, dst: &mut Vec<f32>) -> Result<Option<u64>, AudioError> {
        match self {
            Self::Symphonia(s) => s.read_native_into(dst),
            Self::Ape(a) => a.read_native_into(dst),
            Self::WavPack(w) => w.read_native_into(dst),
            Self::Musepack(m) => m.read_native_into(dst),
            Self::Ffmpeg(f) => f.read_stereo_into(dst),
        }
    }

    pub(super) fn read_stereo_into(&mut self, dst: &mut Vec<f32>) -> Result<Option<u64>, AudioError> {
        match self {
            Self::Symphonia(s) => s.read_stereo_into(dst),
            Self::Ape(a) => a.read_stereo_into(dst),
            Self::WavPack(w) => w.read_stereo_into(dst),
            Self::Musepack(m) => m.read_stereo_into(dst),
            Self::Ffmpeg(f) => f.read_stereo_into(dst),
        }
    }

    pub(super) fn seek_ms(&mut self, abs_ms: u64) -> bool {
        match self {
            Self::Symphonia(s) => s.seek_ms(abs_ms),
            Self::Ape(a) => a.seek_ms(abs_ms),
            Self::WavPack(w) => w.seek_ms(abs_ms),
            Self::Musepack(m) => m.seek_ms(abs_ms),
            Self::Ffmpeg(f) => f.seek_ms(abs_ms),
        }
    }
}

