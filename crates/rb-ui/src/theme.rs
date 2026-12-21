use eframe::egui;
use egui::{Color32, ColorImage, CornerRadius, FontData, FontDefinitions, FontFamily, Stroke};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ThemePreset {
    #[default]
    KassetteMidnight,
    NordicSlate,
    WarmAnalog,
    CatppuccinMocha,
    PaperLight,
    ClassicFoobar,
}

impl ThemePreset {
    pub const ALL: [Self; 6] = [
        Self::KassetteMidnight,
        Self::NordicSlate,
        Self::WarmAnalog,
        Self::CatppuccinMocha,
        Self::PaperLight,
        Self::ClassicFoobar,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::KassetteMidnight => "Kassette Midnight",
            Self::NordicSlate => "Nordic Slate",
            Self::WarmAnalog => "Warm Analog",
            Self::CatppuccinMocha => "Catppuccin Mocha",
            Self::PaperLight => "Paper Light",
            Self::ClassicFoobar => "Classic Foobar",
        }
    }

    pub fn default_accent(self) -> [u8; 3] {
        match self {
            Self::KassetteMidnight => [82, 214, 145],
            Self::NordicSlate => [115, 175, 240],
            Self::WarmAnalog => [235, 148, 72],
            Self::CatppuccinMocha => [166, 227, 161],
            Self::PaperLight => [42, 130, 195],
            Self::ClassicFoobar => [65, 135, 200],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PlayerDockPosition {
    Top,
    #[default]
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum WorkspaceBackdropMode {
    #[default]
    None,
    CustomImage,
    AmbientAlbumArt,
}

impl WorkspaceBackdropMode {
    pub const ALL: [Self; 3] = [Self::None, Self::CustomImage, Self::AmbientAlbumArt];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "Off",
            Self::CustomImage => "Custom Image",
            Self::AmbientAlbumArt => "Ambient Album Art",
        }
    }
}

fn default_background_dim() -> f32 {
    0.55
}

fn default_background_blur() -> f32 {
    4.0
}

fn default_panel_opacity() -> f32 {
    0.84
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThemeConfig {
    pub preset: ThemePreset,
    pub row_height: f32,
    pub font_scale: f32,
    pub accent_rgb: [u8; 3],
    #[serde(default)]
    pub adaptive_accent: bool,
    #[serde(default)]
    pub dock_position: PlayerDockPosition,
    #[serde(default)]
    pub background_mode: WorkspaceBackdropMode,
    #[serde(default)]
    pub background_image_path: Option<PathBuf>,
    #[serde(default = "default_background_dim")]
    pub background_dim: f32,
    #[serde(default = "default_background_blur")]
    pub background_blur: f32,
    #[serde(default = "default_panel_opacity")]
    pub panel_opacity: f32,
    #[serde(default = "default_true")]
    pub accent_from_background: bool,
    #[serde(default)]
    pub audio_reactive_glow: bool,
    #[serde(default)]
    pub audio_reactive_backdrop: bool,
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            preset: ThemePreset::KassetteMidnight,
            row_height: 22.0,
            font_scale: 1.0,
            accent_rgb: ThemePreset::KassetteMidnight.default_accent(),
            adaptive_accent: true,
            dock_position: PlayerDockPosition::Bottom,
            background_mode: WorkspaceBackdropMode::None,
            background_image_path: None,
            background_dim: default_background_dim(),
            background_blur: default_background_blur(),
            panel_opacity: default_panel_opacity(),
            accent_from_background: true,
            audio_reactive_glow: false,
            audio_reactive_backdrop: false,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ThemeTokens {
    pub is_dark: bool,
    pub bg_canvas: Color32,
    pub bg_surface: Color32,
    pub bg_elevated: Color32,
    pub bg_header: Color32,
    pub bg_glass_surface: Color32,
    pub bg_glass_header: Color32,
    pub backdrop_dim_overlay: Color32,
    pub has_backdrop: bool,
    pub row_alt: Color32,
    pub border_subtle: Color32,
    pub text_primary: Color32,
    pub text_muted: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub success: Color32,
    pub warn: Color32,
    pub danger: Color32,
    pub rating_star: Color32,
}

fn with_alpha(col: Color32, alpha_norm: f32) -> Color32 {
    let a = (alpha_norm.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), a)
}

impl ThemeTokens {
    pub fn surface_fill(&self, backdrop_rendered: bool) -> Color32 {
        if backdrop_rendered {
            self.bg_glass_surface
        } else {
            self.bg_surface
        }
    }

    pub fn header_fill(&self, backdrop_rendered: bool) -> Color32 {
        if backdrop_rendered {
            self.bg_glass_header
        } else {
            self.bg_header
        }
    }

    pub fn from_config(cfg: &ThemeConfig, effective_accent: Option<[u8; 3]>) -> Self {
        let rgb = effective_accent.unwrap_or(cfg.accent_rgb);
        let accent = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
        let accent_soft = Color32::from_rgba_unmultiplied(rgb[0], rgb[1], rgb[2], 34);

        let mut tokens = match cfg.preset {
            ThemePreset::KassetteMidnight => Self {
                is_dark: true,
                bg_canvas: Color32::from_rgb(10, 12, 16),
                bg_surface: Color32::from_rgb(16, 19, 25),
                bg_elevated: Color32::from_rgb(24, 28, 37),
                bg_header: Color32::from_rgb(13, 15, 21),
                bg_glass_surface: Color32::TRANSPARENT,
                bg_glass_header: Color32::TRANSPARENT,
                backdrop_dim_overlay: Color32::TRANSPARENT,
                has_backdrop: false,
                row_alt: Color32::from_rgba_unmultiplied(255, 255, 255, 6),
                border_subtle: Color32::from_rgb(36, 41, 52),
                text_primary: Color32::from_rgb(232, 236, 244),
                text_muted: Color32::from_rgb(140, 148, 166),
                accent,
                accent_soft,
                success: Color32::from_rgb(76, 195, 118),
                warn: Color32::from_rgb(240, 180, 68),
                danger: Color32::from_rgb(232, 85, 85),
                rating_star: Color32::from_rgb(240, 190, 55),
            },
            ThemePreset::NordicSlate => Self {
                is_dark: true,
                bg_canvas: Color32::from_rgb(20, 24, 32),
                bg_surface: Color32::from_rgb(27, 32, 42),
                bg_elevated: Color32::from_rgb(36, 43, 56),
                bg_header: Color32::from_rgb(23, 28, 37),
                bg_glass_surface: Color32::TRANSPARENT,
                bg_glass_header: Color32::TRANSPARENT,
                backdrop_dim_overlay: Color32::TRANSPARENT,
                has_backdrop: false,
                row_alt: Color32::from_rgba_unmultiplied(255, 255, 255, 7),
                border_subtle: Color32::from_rgb(48, 56, 72),
                text_primary: Color32::from_rgb(228, 234, 243),
                text_muted: Color32::from_rgb(144, 156, 178),
                accent,
                accent_soft,
                success: Color32::from_rgb(95, 200, 130),
                warn: Color32::from_rgb(235, 195, 95),
                danger: Color32::from_rgb(225, 95, 100),
                rating_star: Color32::from_rgb(240, 190, 55),
            },
            ThemePreset::WarmAnalog => Self {
                is_dark: true,
                bg_canvas: Color32::from_rgb(18, 16, 15),
                bg_surface: Color32::from_rgb(26, 23, 21),
                bg_elevated: Color32::from_rgb(38, 33, 30),
                bg_header: Color32::from_rgb(21, 18, 17),
                bg_glass_surface: Color32::TRANSPARENT,
                bg_glass_header: Color32::TRANSPARENT,
                backdrop_dim_overlay: Color32::TRANSPARENT,
                has_backdrop: false,
                row_alt: Color32::from_rgba_unmultiplied(255, 235, 210, 6),
                border_subtle: Color32::from_rgb(54, 46, 42),
                text_primary: Color32::from_rgb(240, 233, 224),
                text_muted: Color32::from_rgb(165, 150, 138),
                accent,
                accent_soft,
                success: Color32::from_rgb(108, 204, 136),
                warn: Color32::from_rgb(242, 184, 75),
                danger: Color32::from_rgb(228, 92, 78),
                rating_star: Color32::from_rgb(242, 184, 75),
            },
            ThemePreset::CatppuccinMocha => Self {
                is_dark: true,
                bg_canvas: Color32::from_rgb(24, 24, 37),
                bg_surface: Color32::from_rgb(30, 30, 46),
                bg_elevated: Color32::from_rgb(49, 50, 68),
                bg_header: Color32::from_rgb(17, 17, 27),
                bg_glass_surface: Color32::TRANSPARENT,
                bg_glass_header: Color32::TRANSPARENT,
                backdrop_dim_overlay: Color32::TRANSPARENT,
                has_backdrop: false,
                row_alt: Color32::from_rgba_unmultiplied(205, 214, 244, 6),
                border_subtle: Color32::from_rgb(69, 71, 90),
                text_primary: Color32::from_rgb(205, 214, 244),
                text_muted: Color32::from_rgb(147, 153, 178),
                accent,
                accent_soft,
                success: Color32::from_rgb(166, 227, 161),
                warn: Color32::from_rgb(249, 226, 175),
                danger: Color32::from_rgb(243, 139, 168),
                rating_star: Color32::from_rgb(249, 226, 175),
            },
            ThemePreset::PaperLight => Self {
                is_dark: false,
                bg_canvas: Color32::from_rgb(240, 242, 246),
                bg_surface: Color32::from_rgb(250, 251, 253),
                bg_elevated: Color32::from_rgb(232, 236, 242),
                bg_header: Color32::from_rgb(228, 232, 239),
                bg_glass_surface: Color32::TRANSPARENT,
                bg_glass_header: Color32::TRANSPARENT,
                backdrop_dim_overlay: Color32::TRANSPARENT,
                has_backdrop: false,
                row_alt: Color32::from_rgba_unmultiplied(0, 0, 0, 7),
                border_subtle: Color32::from_rgb(210, 216, 226),
                text_primary: Color32::from_rgb(26, 30, 38),
                text_muted: Color32::from_rgb(104, 114, 132),
                accent,
                accent_soft,
                success: Color32::from_rgb(26, 138, 66),
                warn: Color32::from_rgb(198, 132, 18),
                danger: Color32::from_rgb(205, 58, 62),
                rating_star: Color32::from_rgb(212, 148, 12),
            },
            ThemePreset::ClassicFoobar => Self {
                is_dark: false,
                bg_canvas: Color32::from_rgb(228, 229, 232),
                bg_surface: Color32::from_rgb(244, 244, 244),
                bg_elevated: Color32::from_rgb(220, 222, 226),
                bg_header: Color32::from_rgb(234, 235, 238),
                bg_glass_surface: Color32::TRANSPARENT,
                bg_glass_header: Color32::TRANSPARENT,
                backdrop_dim_overlay: Color32::TRANSPARENT,
                has_backdrop: false,
                row_alt: Color32::from_rgba_unmultiplied(0, 0, 0, 6),
                border_subtle: Color32::from_rgb(196, 198, 204),
                text_primary: Color32::from_rgb(22, 22, 24),
                text_muted: Color32::from_rgb(98, 100, 106),
                accent,
                accent_soft,
                success: Color32::from_rgb(24, 132, 62),
                warn: Color32::from_rgb(195, 130, 20),
                danger: Color32::from_rgb(200, 55, 55),
                rating_star: Color32::from_rgb(205, 140, 14),
            },
        };

        let backdrop_enabled = match cfg.background_mode {
            WorkspaceBackdropMode::None => false,
            WorkspaceBackdropMode::CustomImage => cfg
                .background_image_path
                .as_ref()
                .is_some_and(|p| !p.as_os_str().is_empty()),
            WorkspaceBackdropMode::AmbientAlbumArt => true,
        };
        tokens.has_backdrop = backdrop_enabled;
        if backdrop_enabled {
            let panel_alpha = cfg.panel_opacity.clamp(0.45, 1.0);
            let header_alpha = (panel_alpha + 0.06).clamp(0.55, 1.0);
            tokens.bg_glass_surface = with_alpha(tokens.bg_surface, panel_alpha);
            tokens.bg_glass_header = with_alpha(tokens.bg_header, header_alpha);
            tokens.backdrop_dim_overlay =
                with_alpha(tokens.bg_canvas, cfg.background_dim.clamp(0.0, 0.92));
        } else {
            tokens.bg_glass_surface = tokens.bg_surface;
            tokens.bg_glass_header = tokens.bg_header;
            tokens.backdrop_dim_overlay = Color32::TRANSPARENT;
        }
        tokens
    }
}

/// Registers crisp OS UI + monospace fonts (with egui's bundled fonts kept as fallback).
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    let ui_candidates: &[&str] = &[
        #[cfg(target_os = "windows")]
        r"C:\Windows\Fonts\segoeui.ttf",
        #[cfg(target_os = "macos")]
        "/System/Library/Fonts/SFNS.ttf",
        #[cfg(all(unix, not(target_os = "macos")))]
        "/usr/share/fonts/truetype/inter/Inter-Regular.ttf",
        #[cfg(all(unix, not(target_os = "macos")))]
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
    ];
    for p in ui_candidates {
        if let Ok(bytes) = std::fs::read(Path::new(p)) {
            fonts
                .font_data
                .insert("kassette_ui".to_owned(), FontData::from_owned(bytes).into());
            if let Some(fam) = fonts.families.get_mut(&FontFamily::Proportional) {
                fam.insert(0, "kassette_ui".to_owned());
            }
            break;
        }
    }

    let mono_candidates: &[&str] = &[
        #[cfg(target_os = "windows")]
        r"C:\Windows\Fonts\CascadiaMono.ttf",
        #[cfg(target_os = "windows")]
        r"C:\Windows\Fonts\consola.ttf",
        #[cfg(target_os = "macos")]
        "/System/Library/Fonts/Menlo.ttc",
        #[cfg(all(unix, not(target_os = "macos")))]
        "/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Regular.ttf",
        #[cfg(all(unix, not(target_os = "macos")))]
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
    ];
    for p in mono_candidates {
        if let Ok(bytes) = std::fs::read(Path::new(p)) {
            fonts.font_data.insert(
                "kassette_mono".to_owned(),
                FontData::from_owned(bytes).into(),
            );
            if let Some(fam) = fonts.families.get_mut(&FontFamily::Monospace) {
                fam.insert(0, "kassette_mono".to_owned());
            }
            break;
        }
    }

    ctx.set_fonts(fonts);
}

pub fn apply_theme(
    ctx: &egui::Context,
    cfg: &ThemeConfig,
    effective_accent: Option<[u8; 3]>,
) -> ThemeTokens {
    let tokens = ThemeTokens::from_config(cfg, effective_accent);

    let mut visuals = if tokens.is_dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };

    visuals.panel_fill = tokens.bg_surface;
    visuals.window_fill = tokens.bg_surface;
    visuals.extreme_bg_color = tokens.bg_canvas;
    visuals.faint_bg_color = tokens.row_alt;
    visuals.override_text_color = Some(tokens.text_primary);
    visuals.window_stroke = Stroke::new(1.0, tokens.border_subtle);
    visuals.window_corner_radius = CornerRadius::same(8);
    visuals.menu_corner_radius = CornerRadius::same(6);

    visuals.widgets.noninteractive.bg_fill = tokens.bg_surface;
    visuals.widgets.noninteractive.weak_bg_fill = tokens.bg_canvas;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, tokens.border_subtle);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, tokens.text_muted);

    visuals.widgets.inactive.bg_fill = tokens.bg_elevated;
    visuals.widgets.inactive.weak_bg_fill = tokens.bg_elevated;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, tokens.border_subtle);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, tokens.text_primary);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(5);

    visuals.widgets.hovered.bg_fill = tokens.bg_elevated.gamma_multiply(if tokens.is_dark { 1.25 } else { 0.94 });
    visuals.widgets.hovered.weak_bg_fill = visuals.widgets.hovered.bg_fill;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, tokens.accent.gamma_multiply(0.75));
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, tokens.text_primary);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(5);

    visuals.widgets.active.bg_fill = tokens.accent.gamma_multiply(0.30);
    visuals.widgets.active.weak_bg_fill = visuals.widgets.active.bg_fill;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, tokens.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.5, tokens.text_primary);
    visuals.widgets.active.corner_radius = CornerRadius::same(5);

    visuals.selection.bg_fill = tokens.accent.gamma_multiply(if tokens.is_dark { 0.30 } else { 0.25 });
    visuals.selection.stroke = Stroke::new(1.0, tokens.accent);
    visuals.hyperlink_color = tokens.accent;

    ctx.set_theme(if tokens.is_dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    ctx.set_visuals(visuals);

    ctx.style_mut_of(
        if tokens.is_dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        },
        |style| {
            style.spacing.item_spacing = egui::vec2(6.0, 4.0);
            style.spacing.button_padding = egui::vec2(8.0, 4.0);
            style.spacing.window_margin = egui::Margin::same(10);
            style.spacing.scroll.bar_width = 7.0;
        },
    );

    let zoom = cfg.font_scale.clamp(0.8, 1.5);
    if (ctx.zoom_factor() - zoom).abs() > 1e-4 {
        ctx.set_zoom_factor(zoom);
    }

    tokens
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
    fn theme_config_roundtrips_presets() {
        let cfg = ThemeConfig::default();
        let json = serde_json::to_string(&cfg).unwrap();
        let parsed: ThemeConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, cfg);
    }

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
    fn theme_config_backward_compat_deserializes_without_backdrop_fields() {
        let legacy_json = r#"{"preset":"KassetteMidnight","row_height":22.0,"font_scale":1.0,"accent_rgb":[82,214,145]}"#;
        let parsed: ThemeConfig = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(parsed.background_mode, WorkspaceBackdropMode::None);
        assert_eq!(parsed.background_image_path, None);
        assert!((parsed.panel_opacity - 0.84).abs() < 1e-4);
        assert!((parsed.background_dim - 0.55).abs() < 1e-4);
        assert!(parsed.accent_from_background);
        assert!(!parsed.audio_reactive_glow);
        assert!(!parsed.audio_reactive_backdrop);
    }
}

