use egui::Color32;
use serde::{Deserialize, Serialize};

/// Shared palette presets across the rack-ui ecosystem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreset {
    /// Ecosystem default graphite-black studio chassis palette.
    #[default]
    GraphiteBlack,
    /// Clean neutral daylight palette.
    PaperLight,
    /// Deep cool midnight slate palette.
    #[serde(alias = "kassette_midnight", alias = "KassetteMidnight")]
    SondeMidnight,
    /// Soft Nordic slate blue-gray palette.
    NordicSlate,
    /// Warm espresso dark analog palette.
    WarmAnalog,
    /// Catppuccin Mocha dark palette.
    CatppuccinMocha,
    /// Classic high-density light desktop palette.
    ClassicFoobar,
}

impl ThemePreset {
    pub const ALL: &'static [ThemePreset] = &[
        ThemePreset::GraphiteBlack,
        ThemePreset::PaperLight,
        ThemePreset::SondeMidnight,
        ThemePreset::NordicSlate,
        ThemePreset::WarmAnalog,
        ThemePreset::CatppuccinMocha,
        ThemePreset::ClassicFoobar,
    ];

    pub fn is_dark(self) -> bool {
        !matches!(self, Self::PaperLight | Self::ClassicFoobar)
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::GraphiteBlack => "Graphite Black",
            Self::PaperLight => "Paper Light",
            Self::SondeMidnight => "Sonde Midnight",
            Self::NordicSlate => "Nordic Slate",
            Self::WarmAnalog => "Warm Analog",
            Self::CatppuccinMocha => "Catppuccin Mocha",
            Self::ClassicFoobar => "Classic Light",
        }
    }
}

/// Complete theme specification passed to [`crate::apply_theme`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeSpec {
    pub preset: ThemePreset,
    pub accent_rgb: [u8; 3],
    pub ui_scale: f32,
}

impl Default for ThemeSpec {
    fn default() -> Self {
        Self {
            preset: ThemePreset::GraphiteBlack,
            accent_rgb: [58, 102, 152],
            ui_scale: 1.0,
        }
    }
}

impl ThemeSpec {
    pub fn new(preset: ThemePreset, accent_rgb: [u8; 3]) -> Self {
        Self {
            preset,
            accent_rgb,
            ui_scale: 1.0,
        }
    }

    pub fn graphite(accent_rgb: [u8; 3]) -> Self {
        Self::new(ThemePreset::GraphiteBlack, accent_rgb)
    }

    pub fn light(accent_rgb: [u8; 3]) -> Self {
        Self::new(ThemePreset::PaperLight, accent_rgb)
    }

    pub fn with_scale(mut self, ui_scale: f32) -> Self {
        self.ui_scale = ui_scale;
        self
    }
}

/// External semantic color palette (e.g. Noctalia / matugen JSON theme overrides).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomPalette {
    pub is_dark: bool,
    pub bg_canvas: [u8; 3],
    pub bg_surface: [u8; 3],
    pub bg_elevated: [u8; 3],
    pub bg_header: [u8; 3],
    pub bg_input: [u8; 3],
    pub bg_hover: [u8; 3],
    pub bg_active: [u8; 3],
    pub row_alt: [u8; 3],
    pub border_subtle: [u8; 3],
    pub text_primary: [u8; 3],
    pub text_muted: [u8; 3],
    pub accent: [u8; 3],
    pub success: [u8; 3],
    pub warn: [u8; 3],
    pub danger: [u8; 3],
}

/// Resolved semantic color tokens derived from [`ThemeSpec`] or [`CustomPalette`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeTokens {
    pub is_dark: bool,
    pub bg_canvas: Color32,
    pub bg_surface: Color32,
    pub bg_elevated: Color32,
    pub bg_header: Color32,
    pub bg_input: Color32,
    pub bg_hover: Color32,
    pub bg_active: Color32,
    pub row_alt: Color32,
    pub border_subtle: Color32,
    pub text_primary: Color32,
    pub text_muted: Color32,
    pub accent: Color32,
    pub accent_text: Color32,
    pub accent_soft: Color32,
    pub success: Color32,
    pub warn: Color32,
    pub danger: Color32,
}

impl Default for ThemeTokens {
    fn default() -> Self {
        Self::from_spec(&ThemeSpec::default())
    }
}

impl ThemeTokens {
    pub fn from_spec(spec: &ThemeSpec) -> Self {
        let [ar, ag, ab] = spec.accent_rgb;
        let accent = Color32::from_rgb(ar, ag, ab);
        let is_dark = spec.preset.is_dark();

        let (
            bg_canvas,
            bg_surface,
            bg_elevated,
            bg_header,
            bg_input,
            bg_hover,
            bg_active,
            row_alt,
            border_subtle,
            text_primary,
            text_muted,
            success,
            warn,
            danger,
        ) = match spec.preset {
            ThemePreset::GraphiteBlack => (
                Color32::from_rgb(13, 14, 17),
                Color32::from_rgb(16, 17, 20),
                Color32::from_rgb(21, 23, 27),
                Color32::from_rgb(13, 14, 17),
                Color32::from_rgb(26, 29, 35),
                Color32::from_rgb(35, 39, 47),
                Color32::from_rgb(43, 48, 58),
                Color32::from_rgb(19, 21, 25),
                Color32::from_rgb(38, 42, 50),
                Color32::from_rgb(224, 228, 234),
                Color32::from_rgb(132, 140, 154),
                Color32::from_rgb(96, 172, 124),
                Color32::from_rgb(212, 161, 74),
                Color32::from_rgb(206, 94, 94),
            ),
            ThemePreset::SondeMidnight => (
                Color32::from_rgb(10, 12, 16),
                Color32::from_rgb(16, 19, 25),
                Color32::from_rgb(24, 28, 37),
                Color32::from_rgb(13, 15, 21),
                Color32::from_rgb(22, 26, 35),
                Color32::from_rgb(31, 36, 48),
                Color32::from_rgb(39, 46, 61),
                Color32::from_rgb(19, 22, 30),
                Color32::from_rgb(38, 44, 58),
                Color32::from_rgb(232, 236, 243),
                Color32::from_rgb(143, 153, 172),
                Color32::from_rgb(82, 214, 145),
                Color32::from_rgb(240, 184, 72),
                Color32::from_rgb(232, 92, 102),
            ),
            ThemePreset::NordicSlate => (
                Color32::from_rgb(22, 26, 33),
                Color32::from_rgb(29, 34, 43),
                Color32::from_rgb(38, 44, 56),
                Color32::from_rgb(25, 29, 37),
                Color32::from_rgb(35, 41, 52),
                Color32::from_rgb(45, 53, 67),
                Color32::from_rgb(54, 63, 79),
                Color32::from_rgb(32, 38, 48),
                Color32::from_rgb(52, 60, 76),
                Color32::from_rgb(230, 235, 242),
                Color32::from_rgb(146, 158, 178),
                Color32::from_rgb(112, 204, 158),
                Color32::from_rgb(234, 190, 92),
                Color32::from_rgb(224, 104, 114),
            ),
            ThemePreset::WarmAnalog => (
                Color32::from_rgb(18, 15, 13),
                Color32::from_rgb(26, 22, 19),
                Color32::from_rgb(36, 30, 26),
                Color32::from_rgb(22, 18, 15),
                Color32::from_rgb(33, 28, 24),
                Color32::from_rgb(45, 38, 33),
                Color32::from_rgb(56, 47, 41),
                Color32::from_rgb(30, 25, 22),
                Color32::from_rgb(56, 46, 39),
                Color32::from_rgb(241, 232, 220),
                Color32::from_rgb(168, 150, 134),
                Color32::from_rgb(120, 204, 138),
                Color32::from_rgb(238, 182, 74),
                Color32::from_rgb(228, 98, 86),
            ),
            ThemePreset::CatppuccinMocha => (
                Color32::from_rgb(17, 17, 27),
                Color32::from_rgb(24, 24, 37),
                Color32::from_rgb(30, 30, 46),
                Color32::from_rgb(20, 20, 32),
                Color32::from_rgb(34, 34, 52),
                Color32::from_rgb(45, 45, 68),
                Color32::from_rgb(56, 56, 84),
                Color32::from_rgb(28, 28, 42),
                Color32::from_rgb(49, 50, 68),
                Color32::from_rgb(205, 214, 244),
                Color32::from_rgb(147, 153, 178),
                Color32::from_rgb(166, 227, 161),
                Color32::from_rgb(249, 226, 175),
                Color32::from_rgb(243, 139, 168),
            ),
            ThemePreset::PaperLight => (
                Color32::from_rgb(239, 242, 247),
                Color32::from_rgb(248, 250, 253),
                Color32::from_rgb(255, 255, 255),
                Color32::from_rgb(233, 237, 244),
                Color32::from_rgb(255, 255, 255),
                Color32::from_rgb(228, 234, 243),
                Color32::from_rgb(214, 223, 236),
                Color32::from_rgb(242, 245, 250),
                Color32::from_rgb(210, 217, 228),
                Color32::from_rgb(26, 32, 44),
                Color32::from_rgb(104, 114, 130),
                Color32::from_rgb(28, 158, 92),
                Color32::from_rgb(206, 132, 18),
                Color32::from_rgb(206, 56, 68),
            ),
            ThemePreset::ClassicFoobar => (
                Color32::from_rgb(232, 232, 232),
                Color32::from_rgb(244, 244, 244),
                Color32::from_rgb(252, 252, 252),
                Color32::from_rgb(226, 226, 226),
                Color32::from_rgb(255, 255, 255),
                Color32::from_rgb(218, 222, 228),
                Color32::from_rgb(202, 208, 216),
                Color32::from_rgb(238, 238, 238),
                Color32::from_rgb(196, 196, 196),
                Color32::from_rgb(20, 20, 20),
                Color32::from_rgb(96, 96, 96),
                Color32::from_rgb(32, 148, 82),
                Color32::from_rgb(194, 126, 18),
                Color32::from_rgb(196, 48, 56),
            ),
        };

        let accent_soft = if is_dark {
            Color32::from_rgba_unmultiplied(ar, ag, ab, 44)
        } else {
            Color32::from_rgba_unmultiplied(ar, ag, ab, 36)
        };
        let accent_text = compute_accent_text(accent, is_dark);

        Self {
            is_dark,
            bg_canvas,
            bg_surface,
            bg_elevated,
            bg_header,
            bg_input,
            bg_hover,
            bg_active,
            row_alt,
            border_subtle,
            text_primary,
            text_muted,
            accent,
            accent_text,
            accent_soft,
            success,
            warn,
            danger,
        }
    }

    pub fn from_custom_palette(palette: &CustomPalette, accent_override: Option<[u8; 3]>) -> Self {
        let rgb = |c: [u8; 3]| Color32::from_rgb(c[0], c[1], c[2]);
        let [ar, ag, ab] = accent_override.unwrap_or(palette.accent);
        let accent = Color32::from_rgb(ar, ag, ab);
        let is_dark = palette.is_dark;
        let accent_soft = Color32::from_rgba_unmultiplied(ar, ag, ab, if is_dark { 44 } else { 36 });
        let accent_text = compute_accent_text(accent, is_dark);
        Self {
            is_dark,
            bg_canvas: rgb(palette.bg_canvas),
            bg_surface: rgb(palette.bg_surface),
            bg_elevated: rgb(palette.bg_elevated),
            bg_header: rgb(palette.bg_header),
            bg_input: rgb(palette.bg_input),
            bg_hover: rgb(palette.bg_hover),
            bg_active: rgb(palette.bg_active),
            row_alt: rgb(palette.row_alt),
            border_subtle: rgb(palette.border_subtle),
            text_primary: rgb(palette.text_primary),
            text_muted: rgb(palette.text_muted),
            accent,
            accent_text,
            accent_soft,
            success: rgb(palette.success),
            warn: rgb(palette.warn),
            danger: rgb(palette.danger),
        }
    }
}

/// Computes a readable foreground accent color against dark or light surfaces.
///
/// Darker fill accents (e.g. steel blue `[54, 102, 150]`) are lifted toward white on dark
/// backgrounds so links and highlights remain crisp and accessible.
fn compute_accent_text(accent: Color32, is_dark: bool) -> Color32 {
    let luma = relative_luma(accent);
    if is_dark {
        if luma < 0.45 {
            let t = ((0.52 - luma) / 0.40).clamp(0.24, 0.55);
            mix_color(accent, Color32::from_rgb(232, 238, 246), t)
        } else {
            accent
        }
    } else if luma > 0.35 {
        let t = ((luma - 0.30) / 0.45).clamp(0.22, 0.55);
        mix_color(accent, Color32::from_rgb(16, 22, 32), t)
    } else {
        accent
    }
}

fn relative_luma(c: Color32) -> f32 {
    (0.2126 * c.r() as f32 + 0.7152 * c.g() as f32 + 0.0722 * c.b() as f32) / 255.0
}

/// Chooses dark or light ink with strong contrast against an arbitrary RGB fill color.
pub fn contrast_ink(rgb: [u8; 3]) -> Color32 {
    let luma = (0.2126 * rgb[0] as f32 + 0.7152 * rgb[1] as f32 + 0.0722 * rgb[2] as f32) / 255.0;
    if luma > 0.52 {
        Color32::from_rgb(16, 17, 20)
    } else {
        Color32::from_rgb(244, 246, 250)
    }
}

pub fn mix_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    [
        (a[0] as f32 * inv + b[0] as f32 * t).round() as u8,
        (a[1] as f32 * inv + b[1] as f32 * t).round() as u8,
        (a[2] as f32 * inv + b[2] as f32 * t).round() as u8,
    ]
}

pub fn mix_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    Color32::from_rgba_unmultiplied(
        (a.r() as f32 * inv + b.r() as f32 * t).round() as u8,
        (a.g() as f32 * inv + b.g() as f32 * t).round() as u8,
        (a.b() as f32 * inv + b.b() as f32 * t).round() as u8,
        (a.a() as f32 * inv + b.a() as f32 * t).round() as u8,
    )
}

