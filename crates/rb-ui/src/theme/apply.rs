use super::{ThemeConfig, ThemeTokens};
use eframe::egui;
use egui::{CornerRadius, FontData, FontDefinitions, FontFamily, Stroke};
use std::path::Path;
use tracing::warn;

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
        match std::fs::read(Path::new(p)) {
            Ok(bytes) => {
                fonts
                    .font_data
                    .insert("kassette_ui".to_owned(), FontData::from_owned(bytes).into());
                if let Some(fam) = fonts.families.get_mut(&FontFamily::Proportional) {
                    fam.insert(0, "kassette_ui".to_owned());
                }
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => warn!("Failed to read UI font {p}: {e}"),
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
        match std::fs::read(Path::new(p)) {
            Ok(bytes) => {
                fonts.font_data.insert(
                    "kassette_mono".to_owned(),
                    FontData::from_owned(bytes).into(),
                );
                if let Some(fam) = fonts.families.get_mut(&FontFamily::Monospace) {
                    fam.insert(0, "kassette_mono".to_owned());
                }
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => warn!("Failed to read monospace font {p}: {e}"),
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

    visuals.widgets.hovered.bg_fill =
        tokens.bg_elevated.gamma_multiply(if tokens.is_dark { 1.25 } else { 0.94 });
    visuals.widgets.hovered.weak_bg_fill = visuals.widgets.hovered.bg_fill;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, tokens.accent.gamma_multiply(0.75));
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, tokens.text_primary);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(5);

    visuals.widgets.active.bg_fill = tokens.accent.gamma_multiply(0.30);
    visuals.widgets.active.weak_bg_fill = visuals.widgets.active.bg_fill;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, tokens.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.5, tokens.text_primary);
    visuals.widgets.active.corner_radius = CornerRadius::same(5);

    visuals.selection.bg_fill = tokens
        .accent
        .gamma_multiply(if tokens.is_dark { 0.30 } else { 0.25 });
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
            style.spacing.scroll = super::kassette_scroll_style();
        },
    );

    let zoom = cfg.font_scale.clamp(0.8, 1.5);
    if (ctx.zoom_factor() - zoom).abs() > 1e-4 {
        ctx.set_zoom_factor(zoom);
    }

    tokens
}

