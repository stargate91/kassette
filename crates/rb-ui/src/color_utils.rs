use eframe::egui::{Color32, ColorImage};
use std::collections::HashMap;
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

fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = 0.5 * (max + min);
    let delta = max - min;
    if delta < 1e-5 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        delta / (2.0 - max - min).max(1e-5)
    } else {
        delta / (max + min).max(1e-5)
    };
    let h = if (max - r).abs() < 1e-6 {
        ((g - b) / delta) + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() < 1e-6 {
        ((b - r) / delta) + 2.0
    } else {
        ((r - g) / delta) + 4.0
    };
    (h / 6.0, s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [u8; 3] {
    if s <= 1e-5 {
        let v = (l * 255.0).round().clamp(0.0, 255.0) as u8;
        return [v, v, v];
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hue_to_chan = |mut t: f32| -> u8 {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        let v = if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        };
        (v * 255.0).round().clamp(32.0, 246.0) as u8
    };
    [
        hue_to_chan(h + 1.0 / 3.0),
        hue_to_chan(h),
        hue_to_chan(h - 1.0 / 3.0),
    ]
}

fn normalize_accent_for_ui(r: f32, g: f32, b: f32) -> [u8; 3] {
    let (h, mut s, mut l) = rgb_to_hsl(r, g, b);
    // Keep muted earthy/olive/pastel covers true to their hue while lifting very dark shades
    // into a legible UI contrast range and taming harsh extremes.
    l = l.clamp(0.46, 0.68);
    if s < 0.28 {
        s = (s * 1.18).min(0.45);
    } else {
        s = s.min(0.90);
    }
    hsl_to_rgb(h, s, l)
}

/// Extracts a perceptually dominant, hue-accurate accent color from cover art using 4-bit RGB
/// clustering, outlier rejection, area-weighted chroma scoring, and hue-preserving HSL normalization.
pub fn extract_dominant_accent(img: &ColorImage) -> Option<[u8; 3]> {
    let pixels = img.pixels();
    if pixels.is_empty() {
        return None;
    }
    let step = (pixels.len() / 2400).max(1);
    let mut bins: HashMap<u16, (u32, u32, u32, u32)> = HashMap::with_capacity(256);
    let mut valid_pixels = 0_u32;

    for px in pixels.iter().step_by(step) {
        if px.a() < 180 {
            continue;
        }
        valid_pixels += 1;
        let key: u16 =
            ((u16::from(px.r() >> 4)) << 8) | ((u16::from(px.g() >> 4)) << 4) | u16::from(px.b() >> 4);
        let entry = bins.entry(key).or_insert((0, 0, 0, 0));
        entry.0 += 1;
        entry.1 += u32::from(px.r());
        entry.2 += u32::from(px.g());
        entry.3 += u32::from(px.b());
    }

    if valid_pixels == 0 || bins.is_empty() {
        return None;
    }

    let min_cluster_count: u32 = if valid_pixels >= 200 {
        ((valid_pixels as f32) * 0.005).ceil() as u32
    } else {
        1
    };

    let pick_best = |min_delta: f32, min_max: f32, max_min: f32| -> Option<[u8; 3]> {
        let mut best_score = 0.0_f32;
        let mut best_rgb = None;

        for &(count, sr, sg, sb) in bins.values() {
            if count < min_cluster_count {
                continue;
            }
            let c = count as f32;
            let r = (sr as f32 / c) / 255.0;
            let g = (sg as f32 / c) / 255.0;
            let b = (sb as f32 / c) / 255.0;
            let max = r.max(g).max(b);
            let min = r.min(g).min(b);
            let delta = max - min;
            if max < min_max || min > max_min || delta < min_delta {
                continue;
            }

            let area_frac = c / valid_pixels as f32;
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let tone_weight = (1.0 - (luma - 0.50).abs() * 0.55).clamp(0.45, 1.0);
            let score = area_frac.powf(0.70) * delta.powf(1.15) * tone_weight;

            if score > best_score {
                best_score = score;
                best_rgb = Some(normalize_accent_for_ui(r, g, b));
            }
        }
        best_rgb
    };

    // Pass 1: primary chromatic clusters (captures muted olive/earthy/pastel art while ignoring grays).
    pick_best(0.045, 0.12, 0.92)
        // Pass 2: subtle warm sepia / cool slate tint fallback on near-monochrome covers.
        .or_else(|| pick_best(0.025, 0.08, 0.95))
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
    fn dominant_accent_picks_muted_olive_gold_cover_over_stray_cyan_outlier() {
        // Simulate an earthy/muted olive-gold album cover with 2 stray bright cyan artifact pixels.
        let mut pixels = Vec::with_capacity(1000);
        for _ in 0..550 {
            pixels.push(Color32::from_rgb(76, 80, 56));
        }
        for _ in 0..348 {
            pixels.push(Color32::from_rgb(142, 134, 92));
        }
        for _ in 0..100 {
            pixels.push(Color32::from_rgb(205, 196, 174));
        }
        pixels.push(Color32::from_rgb(20, 215, 250));
        pixels.push(Color32::from_rgb(25, 210, 248));

        let img = ColorImage::new([40, 25], pixels);
        let accent = extract_dominant_accent(&img).expect("expected olive-gold accent");
        assert!(
            accent[0] > accent[2] && accent[1] > accent[2],
            "expected warm olive/gold accent rather than cyan outlier: {accent:?}"
        );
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

