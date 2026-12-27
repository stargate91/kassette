mod apply;
mod scrollbar;

pub use apply::{apply_theme, install_fonts};
pub use scrollbar::{
    KassetteScrollAreaExt, SavedScrollbarStyle, begin_kassette_scrollbar, kassette_scroll_style,
    restore_kassette_scrollbar,
};

use eframe::egui::Color32;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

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
            Self::KassetteMidnight => crate::i18n::t("enums.theme_kassette_midnight"),
            Self::NordicSlate => crate::i18n::t("enums.theme_nordic_slate"),
            Self::WarmAnalog => crate::i18n::t("enums.theme_warm_analog"),
            Self::CatppuccinMocha => crate::i18n::t("enums.theme_catppuccin_mocha"),
            Self::PaperLight => crate::i18n::t("enums.theme_paper_light"),
            Self::ClassicFoobar => crate::i18n::t("enums.theme_classic_foobar"),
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
pub enum PlayerDockStyle {
    #[default]
    Standard,
    Compact,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum WorkspaceBackdropMode {
    #[default]
    None,
    CustomImage,
    AmbientAlbumArt,
    ArtistArt,
}

impl WorkspaceBackdropMode {
    pub const ALL: [Self; 4] = [
        Self::None,
        Self::CustomImage,
        Self::AmbientAlbumArt,
        Self::ArtistArt,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => crate::i18n::t("enums.backdrop_none"),
            Self::CustomImage => crate::i18n::t("enums.backdrop_custom_image"),
            Self::AmbientAlbumArt => crate::i18n::t("enums.backdrop_ambient_album"),
            Self::ArtistArt => crate::i18n::t("enums.backdrop_artist_art"),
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

fn default_artist_slideshow_secs() -> u64 {
    20
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeConfig {
    pub preset: ThemePreset,
    pub row_height: f32,
    pub font_scale: f32,
    pub accent_rgb: [u8; 3],
    pub adaptive_accent: bool,
    pub dock_position: PlayerDockPosition,
    pub dock_style: PlayerDockStyle,
    pub background_mode: WorkspaceBackdropMode,
    pub background_image_path: Option<PathBuf>,
    pub artist_art_folder: Option<PathBuf>,
    pub auto_fetch_artist_art: bool,
    pub auto_fetch_artist_art_on_scan: bool,
    pub artist_slideshow_secs: u64,
    pub artist_fallback_to_album: bool,
    pub background_dim: f32,
    pub background_blur: f32,
    pub panel_opacity: f32,
    pub accent_from_background: bool,
    pub audio_reactive_glow: bool,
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
            dock_style: PlayerDockStyle::Standard,
            background_mode: WorkspaceBackdropMode::None,
            background_image_path: None,
            artist_art_folder: None,
            auto_fetch_artist_art: false,
            auto_fetch_artist_art_on_scan: false,
            artist_slideshow_secs: default_artist_slideshow_secs(),
            artist_fallback_to_album: true,
            background_dim: default_background_dim(),
            background_blur: default_background_blur(),
            panel_opacity: default_panel_opacity(),
            accent_from_background: true,
            audio_reactive_glow: false,
            audio_reactive_backdrop: false,
        }
    }
}

impl ThemeConfig {
    pub fn reset_appearance(&mut self) {
        let def = Self::default();
        self.preset = def.preset;
        self.accent_rgb = def.accent_rgb;
        self.adaptive_accent = def.adaptive_accent;
        self.audio_reactive_glow = def.audio_reactive_glow;
        self.dock_position = def.dock_position;
        self.dock_style = def.dock_style;
        self.row_height = def.row_height;
        self.font_scale = def.font_scale;
    }

    pub fn reset_backdrop(&mut self) {
        let def = Self::default();
        self.background_mode = def.background_mode;
        self.background_image_path = def.background_image_path;
        self.artist_art_folder = def.artist_art_folder;
        self.auto_fetch_artist_art = def.auto_fetch_artist_art;
        self.auto_fetch_artist_art_on_scan = def.auto_fetch_artist_art_on_scan;
        self.artist_slideshow_secs = def.artist_slideshow_secs;
        self.artist_fallback_to_album = def.artist_fallback_to_album;
        self.background_dim = def.background_dim;
        self.background_blur = def.background_blur;
        self.panel_opacity = def.panel_opacity;
        self.accent_from_background = def.accent_from_background;
        self.audio_reactive_backdrop = def.audio_reactive_backdrop;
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
            WorkspaceBackdropMode::AmbientAlbumArt | WorkspaceBackdropMode::ArtistArt => true,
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
}

