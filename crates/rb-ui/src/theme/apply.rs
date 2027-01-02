use super::{ThemeConfig, ThemeTokens};
use eframe::egui;

/// Installs bundled SIL OFL IBM Plex Sans and IBM Plex Mono fonts via `rack-ui` (no OS fonts).
pub fn install_fonts(ctx: &egui::Context) {
    rack_ui::install_fonts(ctx);
}

#[cfg(test)]
pub fn apply_theme(
    ctx: &egui::Context,
    cfg: &ThemeConfig,
    effective_accent: Option<[u8; 3]>,
) -> ThemeTokens {
    apply_theme_with_palette(ctx, cfg, effective_accent, None)
}

pub fn apply_theme_with_palette(
    ctx: &egui::Context,
    cfg: &ThemeConfig,
    effective_accent: Option<[u8; 3]>,
    custom_palette: Option<&rack_ui::CustomPalette>,
) -> ThemeTokens {
    let tokens = ThemeTokens::from_config_with_palette(cfg, effective_accent, custom_palette);
    rack_ui::apply_theme_tokens(ctx, tokens.to_rack(), cfg.font_scale);
    tokens
}
