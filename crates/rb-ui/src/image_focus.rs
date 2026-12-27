use image::DynamicImage;
use image::imageops::FilterType;
use rustface::{Detector, ImageData};
use std::cell::RefCell;

const SEETA_MODEL_BYTES: &[u8] = include_bytes!("../assets/seeta_fd_frontal_v1.0.bin");
pub(crate) const DEFAULT_ARTIST_FOCUS: [f32; 2] = [0.5, 0.18];

thread_local! {
    static FACE_DETECTOR: RefCell<Option<Box<dyn Detector>>> = RefCell::new(init_face_detector());
}

fn init_face_detector() -> Option<Box<dyn Detector>> {
    let mut cursor = std::io::Cursor::new(SEETA_MODEL_BYTES);
    match rustface::read_model(&mut cursor) {
        Ok(model) => {
            let mut det = rustface::create_detector_with_model(model);
            det.set_min_face_size(24);
            det.set_score_thresh(2.2);
            det.set_pyramid_scale_factor(0.8);
            det.set_slide_window_step(4, 4);
            Some(det)
        }
        Err(e) => {
            tracing::warn!("Failed loading bundled SeetaFace model: {e}");
            None
        }
    }
}

/// Computes an optimal normalized focal point `[focus_x, focus_y]` in `[0.0, 1.0]` for an image.
/// Uses SeetaFace frontal face detection (averaging across all band members when present),
/// falling back to edge/chroma/upper-third saliency when no frontal faces are found.
pub(crate) fn detect_focal_point(img: &DynamicImage) -> [f32; 2] {
    if let Some(face_focus) = detect_faces_focus(img) {
        return face_focus;
    }
    detect_saliency_focus(img)
}

fn detect_faces_focus(img: &DynamicImage) -> Option<[f32; 2]> {
    if img.width() < 32 || img.height() < 32 {
        return None;
    }
    let work = if img.width() > 480 || img.height() > 480 {
        img.resize(480, 480, FilterType::Triangle)
    } else {
        img.clone()
    };
    let luma = work.to_luma8();
    let (w, h) = (luma.width(), luma.height());
    if w < 24 || h < 24 {
        return None;
    }

    let faces = FACE_DETECTOR.with(|cell| {
        let mut guard = cell.borrow_mut();
        let det = guard.as_mut()?;
        det.set_max_face_size(w.min(h));
        let input = ImageData::new(luma.as_raw(), w, h);
        Some(det.detect(&input))
    })?;

    if faces.is_empty() {
        return None;
    }

    let max_score = faces
        .iter()
        .map(|f| f.score())
        .fold(f64::NEG_INFINITY, f64::max);
    let min_keep = (max_score * 0.45).max(0.1);

    let mut sum_x = 0.0_f32;
    let mut sum_y = 0.0_f32;
    let mut sum_w = 0.0_f32;
    for face in faces.iter().filter(|f| f.score() >= min_keep) {
        let bb = face.bbox();
        let cx = bb.x() as f32 + bb.width() as f32 * 0.5;
        // Bias slightly above box center (eye line) so top of head/hair is preserved.
        let cy = bb.y() as f32 + bb.height() as f32 * 0.42;
        let area = (bb.width().saturating_mul(bb.height())).max(1) as f32;
        let weight = (face.score().max(0.1) as f32) * area.sqrt();
        sum_x += cx * weight;
        sum_y += cy * weight;
        sum_w += weight;
    }

    if sum_w <= 1e-5 {
        return None;
    }
    Some([
        (sum_x / sum_w / w as f32).clamp(0.05, 0.95),
        (sum_y / sum_w / h as f32).clamp(0.05, 0.90),
    ])
}

pub(crate) fn detect_saliency_focus(img: &DynamicImage) -> [f32; 2] {
    let small = if img.width() > 64 || img.height() > 64 {
        img.resize(64, 64, FilterType::Triangle)
    } else {
        img.clone()
    };
    let rgb = small.to_rgb8();
    let (w, h) = (rgb.width() as usize, rgb.height() as usize);
    if w < 3 || h < 3 {
        return DEFAULT_ARTIST_FOCUS;
    }

    let raw = rgb.as_raw();
    let luma_at = |x: usize, y: usize| -> f32 {
        let idx = (y * w + x) * 3;
        0.299 * raw[idx] as f32 + 0.587 * raw[idx + 1] as f32 + 0.114 * raw[idx + 2] as f32
    };

    let mut sum_x = 0.0_f32;
    let mut sum_y = 0.0_f32;
    let mut sum_w = 0.0_f32;

    for y in 1..(h - 1) {
        let yn = (y as f32 + 0.5) / h as f32;
        let prior_y = 1.0 + 0.35 * (-((yn - 0.30) / 0.35).powi(2)).exp();
        for x in 1..(w - 1) {
            let xn = (x as f32 + 0.5) / w as f32;
            let gx = -luma_at(x - 1, y - 1) + luma_at(x + 1, y - 1)
                - 2.0 * luma_at(x - 1, y)
                + 2.0 * luma_at(x + 1, y)
                - luma_at(x - 1, y + 1)
                + luma_at(x + 1, y + 1);
            let gy = -luma_at(x - 1, y - 1) - 2.0 * luma_at(x, y - 1) - luma_at(x + 1, y - 1)
                + luma_at(x - 1, y + 1)
                + 2.0 * luma_at(x, y + 1)
                + luma_at(x + 1, y + 1);
            let grad = ((gx.abs() + gy.abs()) / (4.0 * 255.0)).min(1.5);

            let idx = (y * w + x) * 3;
            let (r, g, b) = (raw[idx] as f32, raw[idx + 1] as f32, raw[idx + 2] as f32);
            let sat = (r.max(g).max(b) - r.min(g).min(b)) / 255.0;
            let y_luma = 0.299 * r + 0.587 * g + 0.114 * b;
            let cb = 128.0 - 0.1687 * r - 0.3313 * g + 0.5 * b;
            let cr = 128.0 + 0.5 * r - 0.4187 * g - 0.0813 * b;
            let skin = if y_luma > 35.0
                && (77.0..=127.0).contains(&cb)
                && (133.0..=173.0).contains(&cr)
            {
                0.35
            } else {
                0.0
            };

            let weight = ((grad * 1.45 + sat * 0.45 + skin) * prior_y).powf(1.3);
            if weight > 0.005 {
                sum_x += xn * weight;
                sum_y += yn * weight;
                sum_w += weight;
            }
        }
    }

    if sum_w <= 1e-5 {
        return DEFAULT_ARTIST_FOCUS;
    }
    [
        (sum_x / sum_w).clamp(0.08, 0.92),
        (sum_y / sum_w).clamp(0.08, 0.85),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    #[test]
    fn bundled_seeta_face_model_initializes_cleanly() {
        FACE_DETECTOR.with(|cell| {
            assert!(cell.borrow().is_some(), "SeetaFace detector failed to initialize");
        });
    }

    #[test]
    fn saliency_fallback_tracks_off_center_subject_and_handles_flat_images() {
        let flat = DynamicImage::ImageRgb8(RgbImage::from_pixel(64, 64, Rgb([20, 20, 20])));
        assert_eq!(detect_saliency_focus(&flat), DEFAULT_ARTIST_FOCUS);

        // Place a high-contrast colored subject in the upper-left area.
        let mut img = RgbImage::from_pixel(64, 64, Rgb([12, 12, 14]));
        for y in 8..24 {
            for x in 6..22 {
                let stripe = if (x + y) % 2 == 0 { 240 } else { 40 };
                img.put_pixel(x, y, Rgb([stripe, 110, 40]));
            }
        }
        let [fx, fy] = detect_saliency_focus(&DynamicImage::ImageRgb8(img));
        assert!(fx < 0.35, "expected left-biased focus_x < 0.35, got {fx}");
        assert!(fy < 0.42, "expected upper-biased focus_y < 0.42, got {fy}");
    }
}

