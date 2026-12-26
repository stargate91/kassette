use eframe::egui::Color32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpectrogramPalette {
    #[default]
    SpekClassic,
    Inferno,
    Viridis,
    Kassette,
}

impl SpectrogramPalette {
    pub(crate) const ALL: [Self; 4] = [
        Self::SpekClassic,
        Self::Inferno,
        Self::Viridis,
        Self::Kassette,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::SpekClassic => "Spek",
            Self::Inferno => "Inferno",
            Self::Viridis => "Viridis",
            Self::Kassette => "Kassette",
        }
    }

    pub(crate) fn map_norm(self, t: f32, accent: Color32) -> Color32 {
        let stops: &[(f32, [u8; 3])] = match self {
            Self::SpekClassic => &[
                (0.00, [4, 4, 12]),
                (0.20, [26, 20, 96]),
                (0.42, [120, 22, 130]),
                (0.64, [215, 68, 32]),
                (0.84, [248, 198, 42]),
                (1.00, [255, 255, 255]),
            ],
            Self::Inferno => &[
                (0.00, [0, 0, 4]),
                (0.25, [87, 16, 110]),
                (0.50, [187, 55, 84]),
                (0.75, [249, 142, 9]),
                (1.00, [252, 255, 164]),
            ],
            Self::Viridis => &[
                (0.00, [68, 1, 84]),
                (0.25, [59, 82, 139]),
                (0.50, [33, 145, 140]),
                (0.75, [94, 201, 98]),
                (1.00, [253, 231, 37]),
            ],
            Self::Kassette => {
                let mid = [
                    accent.r().saturating_add(25),
                    accent.g().saturating_add(25),
                    accent.b().saturating_add(25),
                ];
                let dim = [
                    (accent.r() / 3).max(8),
                    (accent.g() / 3).max(8),
                    (accent.b() / 3).max(16),
                ];
                let hi = [
                    accent.r().saturating_add(160),
                    accent.g().saturating_add(160),
                    accent.b().saturating_add(160),
                ];
                return interpolate_stops(
                    t,
                    &[
                        (0.00, [6, 8, 12]),
                        (0.25, dim),
                        (0.55, [accent.r(), accent.g(), accent.b()]),
                        (0.82, mid),
                        (1.00, hi),
                    ],
                );
            }
        };
        interpolate_stops(t, stops)
    }
}

fn interpolate_stops(t: f32, stops: &[(f32, [u8; 3])]) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    for w in stops.windows(2) {
        let (t0, c0) = w[0];
        let (t1, c1) = w[1];
        if t <= t1 {
            let f = ((t - t0) / (t1 - t0).max(1e-6)).clamp(0.0, 1.0);
            let r = (c0[0] as f32 + (c1[0] as f32 - c0[0] as f32) * f).round() as u8;
            let g = (c0[1] as f32 + (c1[1] as f32 - c0[1] as f32) * f).round() as u8;
            let b = (c0[2] as f32 + (c1[2] as f32 - c0[2] as f32) * f).round() as u8;
            return Color32::from_rgb(r, g, b);
        }
    }
    let last = stops.last().map(|s| s.1).unwrap_or([255, 255, 255]);
    Color32::from_rgb(last[0], last[1], last[2])
}

/// Rasterizes row-major dB magnitudes (row 0 = 0 Hz) into top-down RGBA bytes.
pub(crate) fn rasterize_spectrogram_rgba(
    bins_db: &[f32],
    width: usize,
    height: usize,
    db_floor: f32,
    db_ceil: f32,
    palette: SpectrogramPalette,
    accent: Color32,
    dst_rgba: &mut Vec<u8>,
) {
    let inv_span = 1.0 / (db_ceil - db_floor).max(1.0);
    dst_rgba.resize(width * height * 4, 255);

    // Invert Y so Nyquist (row = height - 1) is painted at the top of the image.
    for img_y in 0..height {
        let src_row = height - 1 - img_y;
        let src_off = src_row * width;
        let dst_off = img_y * width * 4;
        for col in 0..width {
            let db = bins_db[src_off + col];
            let norm = ((db - db_floor) * inv_span).clamp(0.0, 1.0);
            let c = palette.map_norm(norm, accent);
            let p = dst_off + col * 4;
            dst_rgba[p] = c.r();
            dst_rgba[p + 1] = c.g();
            dst_rgba[p + 2] = c.b();
            dst_rgba[p + 3] = 255;
        }
    }
}

/// Rasterizes a vertical `1 x scale_h` colorbar legend for `palette`.
pub(crate) fn rasterize_palette_scale_rgba(
    palette: SpectrogramPalette,
    accent: Color32,
    scale_h: usize,
) -> Vec<u8> {
    let mut scale_rgba = Vec::with_capacity(scale_h * 4);
    let denom = scale_h.saturating_sub(1).max(1) as f32;
    for y in 0..scale_h {
        let norm = 1.0 - (y as f32 / denom);
        let c = palette.map_norm(norm, accent);
        scale_rgba.extend_from_slice(&[c.r(), c.g(), c.b(), 255]);
    }
    scale_rgba
}

