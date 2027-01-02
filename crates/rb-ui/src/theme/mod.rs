mod apply;
pub mod noctalia;
mod scrollbar;

pub use apply::{apply_theme_with_palette, install_fonts};
#[cfg(test)]
pub use apply::apply_theme;
pub use noctalia::{NoctaliaLoadStatus, default_noctalia_theme_path};
pub use scrollbar::{
    SondeScrollAreaExt, SavedScrollbarStyle, begin_sonde_scrollbar,
    restore_sonde_scrollbar,
};

use eframe::egui::Color32;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ThemePreset {
    #[default]
    GraphiteBlack,
    #[serde(alias = "KassetteMidnight", alias = "kassette_midnight")]
    SondeMidnight,
    NordicSlate,
    WarmAnalog,
    CatppuccinMocha,
    PaperLight,
    ClassicFoobar,
}

impl ThemePreset {
    pub const ALL: [Self; 7] = [
        Self::GraphiteBlack,
        Self::SondeMidnight,
        Self::NordicSlate,
        Self::WarmAnalog,
        Self::CatppuccinMocha,
        Self::PaperLight,
        Self::ClassicFoobar,
    ];

    pub fn to_rack(self) -> rack_ui::ThemePreset {
        match self {
            Self::GraphiteBlack => rack_ui::ThemePreset::GraphiteBlack,
            Self::SondeMidnight => rack_ui::ThemePreset::SondeMidnight,
            Self::NordicSlate => rack_ui::ThemePreset::NordicSlate,
            Self::WarmAnalog => rack_ui::ThemePreset::WarmAnalog,
            Self::CatppuccinMocha => rack_ui::ThemePreset::CatppuccinMocha,
            Self::PaperLight => rack_ui::ThemePreset::PaperLight,
            Self::ClassicFoobar => rack_ui::ThemePreset::ClassicFoobar,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::GraphiteBlack => crate::i18n::t("enums.theme_graphite_black"),
            Self::SondeMidnight => crate::i18n::t("enums.theme_sonde_midnight"),
            Self::NordicSlate => crate::i18n::t("enums.theme_nordic_slate"),
            Self::WarmAnalog => crate::i18n::t("enums.theme_warm_analog"),
            Self::CatppuccinMocha => crate::i18n::t("enums.theme_catppuccin_mocha"),
            Self::PaperLight => crate::i18n::t("enums.theme_paper_light"),
            Self::ClassicFoobar => crate::i18n::t("enums.theme_classic_foobar"),
        }
    }

    pub fn default_accent(self) -> [u8; 3] {
        match self {
            Self::GraphiteBlack | Self::SondeMidnight => [58, 102, 152],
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

pub(crate) const DEFAULT_WINDOW_TITLE_FORMAT: &str = "[%artist% - ]$if2(%title%,%filename%)";

fn default_window_title_format() -> String {
    DEFAULT_WINDOW_TITLE_FORMAT.to_string()
}

fn default_alternating_row_bg() -> bool {
    false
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
    pub auto_fetch_lyrics: bool,
    pub artist_slideshow_secs: u64,
    pub artist_fallback_to_album: bool,
    pub background_dim: f32,
    pub background_blur: f32,
    pub panel_opacity: f32,
    pub accent_from_background: bool,
    pub audio_reactive_backdrop: bool,
    #[serde(default = "default_alternating_row_bg")]
    pub alternating_row_bg: bool,
    #[serde(default = "default_window_title_format")]
    pub window_title_format: String,
    #[serde(default)]
    pub noctalia_enabled: bool,
    #[serde(default)]
    pub noctalia_path: Option<PathBuf>,
    #[serde(default = "default_true")]
    pub noctalia_follow_mode: bool,
    #[serde(default)]
    pub noctalia_accent_overrides_adaptive: bool,
}

fn default_true() -> bool {
    true
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            preset: ThemePreset::GraphiteBlack,
            row_height: 22.0,
            font_scale: 1.0,
            accent_rgb: ThemePreset::GraphiteBlack.default_accent(),
            adaptive_accent: true,
            dock_position: PlayerDockPosition::Bottom,
            dock_style: PlayerDockStyle::Standard,
            background_mode: WorkspaceBackdropMode::None,
            background_image_path: None,
            artist_art_folder: None,
            auto_fetch_artist_art: true,
            auto_fetch_lyrics: true,
            artist_slideshow_secs: default_artist_slideshow_secs(),
            artist_fallback_to_album: true,
            background_dim: default_background_dim(),
            background_blur: default_background_blur(),
            panel_opacity: default_panel_opacity(),
            accent_from_background: true,
            audio_reactive_backdrop: false,
            alternating_row_bg: default_alternating_row_bg(),
            window_title_format: default_window_title_format(),
            noctalia_enabled: false,
            noctalia_path: None,
            noctalia_follow_mode: true,
            noctalia_accent_overrides_adaptive: false,
        }
    }
}

impl ThemeConfig {
    pub fn reset_appearance(&mut self) {
        let def = Self::default();
        self.preset = def.preset;
        self.accent_rgb = def.accent_rgb;
        self.adaptive_accent = def.adaptive_accent;
        self.dock_position = def.dock_position;
        self.dock_style = def.dock_style;
        self.row_height = def.row_height;
        self.font_scale = def.font_scale;
        self.window_title_format = def.window_title_format;
        self.noctalia_enabled = def.noctalia_enabled;
        self.noctalia_path = def.noctalia_path;
        self.noctalia_follow_mode = def.noctalia_follow_mode;
        self.noctalia_accent_overrides_adaptive = def.noctalia_accent_overrides_adaptive;
    }

    pub fn reset_backdrop(&mut self) {
        let def = Self::default();
        self.background_mode = def.background_mode;
        self.background_image_path = def.background_image_path;
        self.artist_art_folder = def.artist_art_folder;
        self.auto_fetch_artist_art = def.auto_fetch_artist_art;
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
    pub bg_input: Color32,
    pub bg_hover: Color32,
    pub bg_active: Color32,
    pub bg_glass_surface: Color32,
    pub bg_glass_header: Color32,
    pub backdrop_dim_overlay: Color32,
    pub has_backdrop: bool,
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

    /// Alternating playlist row tint layered over the pane's glass surface (never opaque when a backdrop is active).
    pub fn row_alt_fill(&self, backdrop_rendered: bool) -> Color32 {
        if backdrop_rendered {
            if self.is_dark {
                Color32::from_white_alpha(8)
            } else {
                Color32::from_black_alpha(10)
            }
        } else {
            self.row_alt
        }
    }

    /// Column header overlay layered over the pane's glass surface.
    pub fn table_header_fill(&self, backdrop_rendered: bool) -> Color32 {
        if backdrop_rendered {
            with_alpha(self.bg_header, 0.36)
        } else {
            self.bg_header
        }
    }

    /// Album group header overlay layered over the pane's glass surface.
    pub fn group_header_fill(&self, backdrop_rendered: bool) -> Color32 {
        if backdrop_rendered {
            with_alpha(self.bg_elevated, 0.48)
        } else {
            self.bg_elevated
        }
    }

    pub fn to_rack(&self) -> rack_ui::ThemeTokens {
        rack_ui::ThemeTokens {
            is_dark: self.is_dark,
            bg_canvas: self.bg_canvas,
            bg_surface: self.bg_surface,
            bg_elevated: self.bg_elevated,
            bg_header: self.bg_header,
            bg_input: self.bg_input,
            bg_hover: self.bg_hover,
            bg_active: self.bg_active,
            row_alt: self.row_alt,
            border_subtle: self.border_subtle,
            text_primary: self.text_primary,
            text_muted: self.text_muted,
            accent: self.accent,
            accent_text: self.accent_text,
            accent_soft: self.accent_soft,
            success: self.success,
            warn: self.warn,
            danger: self.danger,
        }
    }

    #[cfg(test)]
    pub fn from_config(cfg: &ThemeConfig, effective_accent: Option<[u8; 3]>) -> Self {
        Self::from_config_with_palette(cfg, effective_accent, None)
    }

    pub fn from_config_with_palette(
        cfg: &ThemeConfig,
        effective_accent: Option<[u8; 3]>,
        custom_palette: Option<&rack_ui::CustomPalette>,
    ) -> Self {
        let rack = if let Some(pal) = custom_palette {
            rack_ui::ThemeTokens::from_custom_palette(pal, effective_accent)
        } else {
            let rgb = effective_accent.unwrap_or(cfg.accent_rgb);
            rack_ui::ThemeTokens::from_spec(&rack_ui::ThemeSpec::new(cfg.preset.to_rack(), rgb))
        };
        let rating_star = match cfg.preset {
            _ if custom_palette.is_some() => rack.warn,
            ThemePreset::WarmAnalog => Color32::from_rgb(242, 184, 75),
            ThemePreset::CatppuccinMocha => Color32::from_rgb(249, 226, 175),
            ThemePreset::PaperLight => Color32::from_rgb(212, 148, 12),
            ThemePreset::ClassicFoobar => Color32::from_rgb(205, 140, 14),
            _ => Color32::from_rgb(240, 190, 55),
        };

        let backdrop_enabled = match cfg.background_mode {
            WorkspaceBackdropMode::None => false,
            WorkspaceBackdropMode::CustomImage => cfg
                .background_image_path
                .as_ref()
                .is_some_and(|p| !p.as_os_str().is_empty()),
            WorkspaceBackdropMode::AmbientAlbumArt | WorkspaceBackdropMode::ArtistArt => true,
        };
        let (bg_glass_surface, bg_glass_header, backdrop_dim_overlay) = if backdrop_enabled {
            let panel_alpha = cfg.panel_opacity.clamp(0.45, 1.0);
            let header_alpha = (panel_alpha + 0.06).clamp(0.55, 1.0);
            (
                with_alpha(rack.bg_surface, panel_alpha),
                with_alpha(rack.bg_header, header_alpha),
                with_alpha(rack.bg_canvas, cfg.background_dim.clamp(0.0, 0.92)),
            )
        } else {
            (rack.bg_surface, rack.bg_header, Color32::TRANSPARENT)
        };

        Self {
            is_dark: rack.is_dark,
            bg_canvas: rack.bg_canvas,
            bg_surface: rack.bg_surface,
            bg_elevated: rack.bg_elevated,
            bg_header: rack.bg_header,
            bg_input: rack.bg_input,
            bg_hover: rack.bg_hover,
            bg_active: rack.bg_active,
            bg_glass_surface,
            bg_glass_header,
            backdrop_dim_overlay,
            has_backdrop: backdrop_enabled,
            row_alt: rack.row_alt,
            border_subtle: rack.border_subtle,
            text_primary: rack.text_primary,
            text_muted: rack.text_muted,
            accent: rack.accent,
            accent_text: rack.accent_text,
            accent_soft: rack.accent_soft,
            success: rack.success,
            warn: rack.warn,
            danger: rack.danger,
            rating_star,
        }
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
