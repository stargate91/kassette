use eframe::egui::{Color32, ColorImage};
use std::time::Instant;

pub(crate) const ACCENT_TRANSITION_SECS: f32 = 0.35;

/// Smoothly interpolates theme accent colors across track/artwork switches over ~350 ms.
pub(crate) struct AccentTransition {
    from: [u8; 3],
    target: [u8; 3],
    current: [u8; 3],
    started_at: Option<Instant>,
}

impl AccentTransition {
    pub(crate) fn new(initial: [u8; 3]) -> Self {
        Self {
            from: initial,
            target: initial,
            current: initial,
            started_at: None,
        }
    }

    pub(crate) fn snap(&mut self, rgb: [u8; 3]) {
        self.from = rgb;
        self.target = rgb;
        self.current = rgb;
        self.started_at = None;
    }

    pub(crate) fn step(&mut self, target: [u8; 3], now: Instant) -> ([u8; 3], bool) {
        if target != self.target {
            self.from = self.current;
            self.target = target;
            self.started_at = Some(now);
        }
        let Some(t0) = self.started_at else {
            return (self.current, false);
        };
        let raw_t = (now.saturating_duration_since(t0).as_secs_f32() / ACCENT_TRANSITION_SECS)
            .clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - raw_t).powi(3);
        self.current = mix_rgb(self.from, self.target, eased);
        if raw_t >= 1.0 {
            self.current = self.target;
            self.started_at = None;
        }
        (self.current, self.started_at.is_some())
    }
}

pub(crate) fn mix_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    [
        (a[0] as f32 * inv + b[0] as f32 * t).round() as u8,
        (a[1] as f32 * inv + b[1] as f32 * t).round() as u8,
        (a[2] as f32 * inv + b[2] as f32 * t).round() as u8,
    ]
}

pub(crate) fn mix_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    Color32::from_rgba_unmultiplied(
        (a.r() as f32 * inv + b.r() as f32 * t).round() as u8,
        (a.g() as f32 * inv + b.g() as f32 * t).round() as u8,
        (a.b() as f32 * inv + b.b() as f32 * t).round() as u8,
        (a.a() as f32 * inv + b.a() as f32 * t).round() as u8,
    )
}

/// Extracts a pleasant, saturated dominant accent color from cover art, avoiding muddy grays.
pub fn extract_dominant_accent(img: &ColorImage) -> Option<[u8; 3]> {
    let pixels = img.pixels();
    if pixels.is_empty() {
        return None;
    }
    let step = (pixels.len() / 600).max(1);
    let mut best_score = 0.0_f32;
    let mut best_rgb = None;

    for px in pixels.iter().step_by(step) {
        if px.a() < 180 {
            continue;
        }
        let r = px.r() as f32 / 255.0;
        let g = px.g() as f32 / 255.0;
        let b = px.b() as f32 / 255.0;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let delta = max - min;
        if max < 0.22 || max > 0.96 || delta < 0.18 {
            continue;
        }
        let sat = delta / max;
        let luma: f32 = 0.299 * r + 0.587 * g + 0.114 * b;
        // Prefer vibrant mid-high brightness accents that stay legible on dark & light UIs.
        let luma_score: f32 = 1.0 - (luma - 0.62).abs() * 1.4;
        let score = sat * luma_score.max(0.1);
        if score > best_score {
            best_score = score;
            // Gently boost brightness into a readable UI range
            let boost: f32 = if luma < 0.48 { 0.52 / luma.max(0.1) } else { 1.0 };
            best_rgb = Some([
                (r * boost * 255.0).clamp(40.0, 245.0) as u8,
                (g * boost * 255.0).clamp(40.0, 245.0) as u8,
                (b * boost * 255.0).clamp(40.0, 245.0) as u8,
            ]);
        }
    }
    best_rgb
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dominant_accent_ignores_grayscale_and_picks_vibrant_color() {
        let pixels = vec![
            Color32::from_rgb(12, 12, 14),
            Color32::from_rgb(245, 245, 245),
            Color32::from_rgb(40, 190, 235),
        ];
        let img = ColorImage::new([3, 1], pixels);
        let accent = extract_dominant_accent(&img).expect("expected vibrant accent");
        assert!(accent[2] > accent[0], "expected cyan-blue dominant channel: {accent:?}");
    }

    #[test]
    fn accent_transition_interpolates_smoothly_and_supports_mid_flight_retarget() {
        let mut tr = AccentTransition::new([0, 0, 200]);
        let t0 = Instant::now();
        let (c0, anim0) = tr.step([200, 100, 0], t0);
        assert!(anim0);
        assert_eq!(c0, [0, 0, 200]);

        let t_mid = t0 + std::time::Duration::from_millis(175);
        let (cmid, anim_mid) = tr.step([200, 100, 0], t_mid);
        assert!(anim_mid);
        assert!(cmid[0] > 100 && cmid[0] < 200, "unexpected mid red: {cmid:?}");
        assert!(cmid[2] < 100 && cmid[2] > 0, "unexpected mid blue: {cmid:?}");

        // Retarget mid-flight starts smoothly from `cmid` instead of snapping
        let (cretarg, anim_retarg) = tr.step([0, 200, 0], t_mid);
        assert!(anim_retarg);
        assert_eq!(cretarg, cmid);

        let t_end = t_mid + std::time::Duration::from_millis(400);
        let (cend, anim_end) = tr.step([0, 200, 0], t_end);
        assert!(!anim_end);
        assert_eq!(cend, [0, 200, 0]);
    }
}

