use eframe::egui;

pub(crate) fn mix_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    [
        (a[0] as f32 * inv + b[0] as f32 * t).round() as u8,
        (a[1] as f32 * inv + b[1] as f32 * t).round() as u8,
        (a[2] as f32 * inv + b[2] as f32 * t).round() as u8,
    ]
}

pub(crate) fn cassette_contrast_ink(accent: [u8; 3]) -> [u8; 3] {
    let luma = 0.2126 * accent[0] as f32 + 0.7152 * accent[1] as f32 + 0.0722 * accent[2] as f32;
    if luma < 45.0 {
        [240, 244, 250]
    } else {
        [20, 23, 30]
    }
}

fn in_rounded_rect(x: f32, y: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> bool {
    if x < x0 || x > x1 || y < y0 || y > y1 {
        return false;
    }
    let cx = if x < x0 + r {
        x0 + r
    } else if x > x1 - r {
        x1 - r
    } else {
        x
    };
    let cy = if y < y0 + r {
        y0 + r
    } else if y > y1 - r {
        y1 - r
    } else {
        y
    };
    let dx = x - cx;
    let dy = y - cy;
    dx * dx + dy * dy <= r * r
}

fn sample_cassette(nx: f32, ny: f32, accent: [u8; 3]) -> [u8; 4] {
    if !in_rounded_rect(nx, ny, 0.05, 0.185, 0.95, 0.815, 0.085) {
        return [0, 0, 0, 0];
    }

    let ink = cassette_contrast_ink(accent);
    let label_hi = mix_rgb(accent, [255, 255, 255], 0.24);
    let reel_col = [242, 245, 250];
    let tape_bg = mix_rgb(ink, accent, 0.35);
    let tape_bar = mix_rgb(ink, accent, 0.72);

    // Bottom trapezoid capstan cutout
    if (0.68..=0.815).contains(&ny) {
        let t = (ny - 0.68) / (0.815 - 0.68);
        let left = 0.255 - 0.05 * t;
        let right = 0.745 + 0.05 * t;
        if (left..=right).contains(&nx) {
            for gx in [0.35_f32, 0.65] {
                let dx = nx - gx;
                let dy = ny - 0.752;
                if dx * dx + dy * dy <= 0.025 * 0.025 {
                    return [accent[0], accent[1], accent[2], 255];
                }
            }
            return [ink[0], ink[1], ink[2], 255];
        }
    }

    // Center tape window
    if in_rounded_rect(nx, ny, 0.145, 0.395, 0.855, 0.625, 0.06) {
        for rx in [0.31_f32, 0.69] {
            let dx = nx - rx;
            let dy = ny - 0.51;
            let d2 = dx * dx + dy * dy;
            if d2 <= 0.074 * 0.074 {
                if d2 <= 0.032 * 0.032 {
                    return [ink[0], ink[1], ink[2], 255];
                }
                return [reel_col[0], reel_col[1], reel_col[2], 255];
            }
        }
        if in_rounded_rect(nx, ny, 0.415, 0.455, 0.585, 0.565, 0.02) {
            if (0.495..=0.525).contains(&ny) {
                return [tape_bar[0], tape_bar[1], tape_bar[2], 255];
            }
            return [tape_bg[0], tape_bg[1], tape_bg[2], 255];
        }
        return [ink[0], ink[1], ink[2], 255];
    }

    // Top minimalist label highlight strip
    if in_rounded_rect(nx, ny, 0.13, 0.25, 0.87, 0.34, 0.032) {
        return [label_hi[0], label_hi[1], label_hi[2], 255];
    }

    [accent[0], accent[1], accent[2], 255]
}

/// Renders an anti-aliased (4x4 supersampled) modern minimalist cassette RGBA icon tinted with `accent_rgb`.
pub fn build_cassette_icon_rgba(accent_rgb: [u8; 3], size: u32) -> Vec<u8> {
    let size = size.max(16);
    let mut rgba = vec![0_u8; (size * size * 4) as usize];
    let inv = 1.0 / size as f32;
    for py in 0..size {
        for px in 0..size {
            let mut r_acc = 0_u32;
            let mut g_acc = 0_u32;
            let mut b_acc = 0_u32;
            let mut a_acc = 0_u32;
            for sy in 0..4 {
                for sx in 0..4 {
                    let nx = (px as f32 + (sx as f32 + 0.5) * 0.25) * inv;
                    let ny = (py as f32 + (sy as f32 + 0.5) * 0.25) * inv;
                    let [r, g, b, a] = sample_cassette(nx, ny, accent_rgb);
                    let a32 = a as u32;
                    r_acc += r as u32 * a32;
                    g_acc += g as u32 * a32;
                    b_acc += b as u32 * a32;
                    a_acc += a32;
                }
            }
            let idx = ((py * size + px) * 4) as usize;
            if let (Some(r), Some(g), Some(b)) = (
                r_acc.checked_div(a_acc),
                g_acc.checked_div(a_acc),
                b_acc.checked_div(a_acc),
            ) {
                rgba[idx] = r as u8;
                rgba[idx + 1] = g as u8;
                rgba[idx + 2] = b as u8;
                rgba[idx + 3] = (a_acc / 16) as u8;
            }
        }
    }
    rgba
}

/// Builds an `egui::IconData` for the window/taskbar icon tinted with `accent_rgb`.
pub fn build_cassette_icon_data(accent_rgb: [u8; 3], size: u32) -> egui::IconData {
    let size = size.max(16);
    egui::IconData {
        rgba: build_cassette_icon_rgba(accent_rgb, size),
        width: size,
        height: size,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cassette_icon_rgba_reflects_accent_and_has_transparent_background() {
        let icon_a = build_cassette_icon_data([82, 214, 145], 32);
        let icon_b = build_cassette_icon_data([235, 148, 72], 32);
        assert_eq!(icon_a.width, 32);
        assert_eq!(icon_a.height, 32);
        assert_eq!(icon_a.rgba.len(), 32 * 32 * 4);
        assert_ne!(icon_a.rgba, icon_b.rgba);
        // Top-left corner outside cassette body is transparent
        assert_eq!(icon_a.rgba[3], 0);
        // Contains opaque pixels tinted with the requested accent color
        assert!(
            icon_a
                .rgba
                .as_chunks::<4>()
                .0
                .contains(&[82, 214, 145, 255])
        );
    }
}

