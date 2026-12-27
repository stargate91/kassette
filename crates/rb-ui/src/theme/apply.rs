use super::{ThemeConfig, ThemeTokens};
use eframe::egui;

/// Installs bundled SIL OFL IBM Plex Sans and IBM Plex Mono fonts via `rack-ui` (no OS fonts).
pub fn install_fonts(ctx: &egui::Context) {
    rack_ui::install_fonts(ctx);
}

pub fn apply_theme(
    ctx: &egui::Context,
    cfg: &ThemeConfig,
    effective_accent: Option<[u8; 3]>,
) -> ThemeTokens {
    let rgb = effective_accent.unwrap_or(cfg.accent_rgb);
    let spec = rack_ui::ThemeSpec::new(cfg.preset.to_rack(), rgb).with_scale(cfg.font_scale);
    rack_ui::apply_theme(ctx, &spec);
    ThemeTokens::from_config(cfg, effective_accent)
}
