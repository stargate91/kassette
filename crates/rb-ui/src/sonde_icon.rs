use crate::color_utils::mix_rgb;
use eframe::egui;
use std::f32::consts::TAU;

fn rounded_rect_sdf(nx: f32, ny: f32, half_extent: f32, radius: f32) -> f32 {
    let qx = (nx - 0.5).abs() - half_extent + radius;
    let qy = (ny - 0.5).abs() - half_extent + radius;
    let out = qx.max(0.0).hypot(qy.max(0.0));
    let inside = qx.max(qy).min(0.0);
    out + inside - radius
}

/// Normalizes `angle_rad` into `[0, TAU)` clockwise from `+X` (right, 3 o'clock).
#[inline]
fn norm_angle(angle_rad: f32) -> f32 {
    angle_rad.rem_euclid(TAU)
}

/// Checks if clockwise angle (degrees, where 0 = top 12 o'clock, 90 = right, 180 = bottom, 270 = left)
/// lies inside `[start_deg, end_deg]` (both in `[0, 360]`).
#[inline]
fn angle_in_cw_top_span(dx: f32, dy: f32, start_deg: f32, end_deg: f32) -> bool {
    // atan2(dx, -dy) gives 0 at 12 o'clock, +PI/2 at 3 o'clock, +PI at 6 o'clock, 3PI/2 at 9 o'clock.
    let deg = norm_angle(dx.atan2(-dy)).to_degrees();
    deg >= start_deg && deg <= end_deg
}

fn sample_sonde(nx: f32, ny: f32, accent: [u8; 3]) -> [u8; 4] {
    let badge_d = rounded_rect_sdf(nx, ny, 0.44, 0.175);
    if badge_d > 0.0 {
        return [0, 0, 0, 0];
    }

    let bg = mix_rgb([20, 25, 34], accent, 0.07);
    let border = mix_rgb([46, 58, 76], accent, 0.16);
    if badge_d > -0.020 {
        return [border[0], border[1], border[2], 255];
    }

    let dx = nx - 0.5;
    let dy = ny - 0.5;
    let r = dx.hypot(dy);

    // 1. Central focal core dot
    if r <= 0.072 {
        let core = [242, 246, 252];
        return [core[0], core[1], core[2], 255];
    }

    // 2. Inner broken resonance arcs (upper-left + lower-right)
    if (0.156..=0.204).contains(&r)
        && (angle_in_cw_top_span(dx, dy, 252.0, 355.0)
            || angle_in_cw_top_span(dx, dy, 52.0, 178.0))
    {
        let inner = mix_rgb(accent, [225, 240, 255], 0.46);
        return [inner[0], inner[1], inner[2], 255];
    }

    // 3. Thick outer 270-degree orbital sensor arc (top clockwise to 9 o'clock)
    if (0.280..=0.366).contains(&r) && angle_in_cw_top_span(dx, dy, 0.0, 270.0) {
        return [accent[0], accent[1], accent[2], 255];
    }

    [bg[0], bg[1], bg[2], 255]
}

/// Renders an anti-aliased (4x4 supersampled) Sonar/Cepheid Ring Sonde RGBA icon tinted with `accent_rgb`.
pub fn build_sonde_icon_rgba(accent_rgb: [u8; 3], size: u32) -> Vec<u8> {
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
                    let [r, g, b, a] = sample_sonde(nx, ny, accent_rgb);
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
pub fn build_sonde_icon_data(accent_rgb: [u8; 3], size: u32) -> egui::IconData {
    let size = size.max(16);
    egui::IconData {
        rgba: build_sonde_icon_rgba(accent_rgb, size),
        width: size,
        height: size,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sonde_icon_rgba_reflects_accent_and_has_transparent_background() {
        let icon_a = build_sonde_icon_data([58, 102, 152], 32);
        let icon_b = build_sonde_icon_data([235, 148, 72], 32);
        assert_eq!(icon_a.width, 32);
        assert_eq!(icon_a.height, 32);
        assert_eq!(icon_a.rgba.len(), 32 * 32 * 4);
        assert_ne!(icon_a.rgba, icon_b.rgba);
        // Top-left corner outside squircle body is transparent
        assert_eq!(icon_a.rgba[3], 0);
        // Contains opaque pixels tinted with the requested accent color
        assert!(
            icon_a
                .rgba
                .as_chunks::<4>()
                .0
                .contains(&[58, 102, 152, 255])
        );
    }
}

