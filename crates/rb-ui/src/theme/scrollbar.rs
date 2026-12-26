#[cfg(test)]
use super::ThemeTokens;
use eframe::egui;
use egui::style::{ScrollStyle, WidgetVisuals};
use egui::{Color32, CornerRadius};

/// Derived Kassette scrollbar colors for the active light/dark theme and accent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct KassetteScrollbarPalette {
    pub track_bg: Color32,
    pub handle_dormant: Color32,
    pub handle_hovered: Color32,
    pub handle_active: Color32,
    pub corner_radius: CornerRadius,
}

impl KassetteScrollbarPalette {
    #[cfg(test)]
    fn from_tokens(tokens: &ThemeTokens) -> Self {
        Self::build(
            tokens.is_dark,
            tokens.bg_canvas,
            tokens.border_subtle,
            tokens.text_muted,
            tokens.text_primary,
            tokens.accent,
        )
    }

    pub fn from_visuals(visuals: &egui::Visuals) -> Self {
        Self::build(
            visuals.dark_mode,
            visuals.extreme_bg_color,
            visuals.widgets.noninteractive.bg_stroke.color,
            visuals.widgets.noninteractive.fg_stroke.color,
            visuals.widgets.inactive.fg_stroke.color,
            visuals.selection.stroke.color,
        )
    }

    fn build(
        is_dark: bool,
        bg_canvas: Color32,
        border_subtle: Color32,
        text_muted: Color32,
        text_primary: Color32,
        accent: Color32,
    ) -> Self {
        let track_bg = if is_dark {
            bg_canvas.lerp_to_gamma(Color32::BLACK, 0.28)
        } else {
            bg_canvas.lerp_to_gamma(border_subtle, 0.50)
        };
        let handle_dormant = text_muted.lerp_to_gamma(accent, 0.30);
        let handle_hovered = if is_dark {
            accent.lerp_to_gamma(text_primary, 0.20)
        } else {
            accent.lerp_to_gamma(text_muted, 0.10)
        };
        Self {
            track_bg,
            handle_dormant,
            handle_hovered,
            handle_active: accent,
            corner_radius: CornerRadius::same(5),
        }
    }
}

/// Global Modern Kassette / Hi-Fi scrollbar proportions and opacity curve.
pub fn kassette_scroll_style() -> ScrollStyle {
    ScrollStyle {
        floating: true,
        bar_width: 9.0,
        handle_min_length: 28.0,
        bar_inner_margin: 3.0,
        bar_outer_margin: 2.0,
        floating_width: 4.5,
        floating_allocated_width: 8.5,
        foreground_color: true,
        dormant_background_opacity: 0.38,
        active_background_opacity: 0.65,
        interact_background_opacity: 0.92,
        dormant_handle_opacity: 0.58,
        active_handle_opacity: 0.85,
        interact_handle_opacity: 1.0,
        ..ScrollStyle::floating()
    }
}

/// Snapshot of style fields temporarily replaced while painting a Kassette scrollbar.
#[derive(Clone, Copy)]
pub struct SavedScrollbarStyle {
    foreground_color: bool,
    extreme_bg_color: Color32,
    inactive: WidgetVisuals,
    hovered: WidgetVisuals,
    active: WidgetVisuals,
}

/// Applies Kassette track/handle colors to `ui`'s current `Style` and returns the prior values.
pub fn begin_kassette_scrollbar(ui: &mut egui::Ui) -> SavedScrollbarStyle {
    let saved = {
        let style = ui.style();
        SavedScrollbarStyle {
            foreground_color: style.spacing.scroll.foreground_color,
            extreme_bg_color: style.visuals.extreme_bg_color,
            inactive: style.visuals.widgets.inactive,
            hovered: style.visuals.widgets.hovered,
            active: style.visuals.widgets.active,
        }
    };
    let palette = KassetteScrollbarPalette::from_visuals(ui.visuals());
    let style = ui.style_mut();
    style.spacing.scroll.foreground_color = false;
    style.visuals.extreme_bg_color = palette.track_bg;
    style.visuals.widgets.inactive.bg_fill = palette.handle_dormant;
    style.visuals.widgets.inactive.corner_radius = palette.corner_radius;
    style.visuals.widgets.hovered.bg_fill = palette.handle_hovered;
    style.visuals.widgets.hovered.corner_radius = palette.corner_radius;
    style.visuals.widgets.active.bg_fill = palette.handle_active;
    style.visuals.widgets.active.corner_radius = palette.corner_radius;
    saved
}

/// Restores widget/track visuals captured by [`begin_kassette_scrollbar`].
pub fn restore_kassette_scrollbar(ui: &mut egui::Ui, saved: &SavedScrollbarStyle) {
    let style = ui.style_mut();
    style.spacing.scroll.foreground_color = saved.foreground_color;
    style.visuals.extreme_bg_color = saved.extreme_bg_color;
    style.visuals.widgets.inactive = saved.inactive;
    style.visuals.widgets.hovered = saved.hovered;
    style.visuals.widgets.active = saved.active;
}

/// Renders an [`egui::ScrollArea`] with scoped Kassette track & accent handle styling, without
/// altering widget visuals inside the scrolled contents.
pub trait KassetteScrollAreaExt {
    fn show_kassette<R>(
        self,
        ui: &mut egui::Ui,
        add_contents: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::scroll_area::ScrollAreaOutput<R>;

    fn show_rows_kassette<R>(
        self,
        ui: &mut egui::Ui,
        row_height_sans_spacing: f32,
        total_rows: usize,
        add_contents: impl FnOnce(&mut egui::Ui, std::ops::Range<usize>) -> R,
    ) -> egui::scroll_area::ScrollAreaOutput<R>;
}

impl KassetteScrollAreaExt for egui::ScrollArea {
    fn show_kassette<R>(
        self,
        ui: &mut egui::Ui,
        add_contents: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::scroll_area::ScrollAreaOutput<R> {
        let saved = begin_kassette_scrollbar(ui);
        let out = self.show(ui, |inner_ui| {
            restore_kassette_scrollbar(inner_ui, &saved);
            add_contents(inner_ui)
        });
        restore_kassette_scrollbar(ui, &saved);
        out
    }

    fn show_rows_kassette<R>(
        self,
        ui: &mut egui::Ui,
        row_height_sans_spacing: f32,
        total_rows: usize,
        add_contents: impl FnOnce(&mut egui::Ui, std::ops::Range<usize>) -> R,
    ) -> egui::scroll_area::ScrollAreaOutput<R> {
        let saved = begin_kassette_scrollbar(ui);
        let out = self.show_rows(ui, row_height_sans_spacing, total_rows, |inner_ui, range| {
            restore_kassette_scrollbar(inner_ui, &saved);
            add_contents(inner_ui, range)
        });
        restore_kassette_scrollbar(ui, &saved);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{ThemeConfig, ThemePreset, apply_theme};

    #[test]
    fn palette_matches_tokens_and_visuals_across_all_presets() {
        let ctx = egui::Context::default();
        for preset in ThemePreset::ALL {
            let cfg = ThemeConfig {
                preset,
                accent_rgb: preset.default_accent(),
                ..ThemeConfig::default()
            };
            let tokens = apply_theme(&ctx, &cfg, None);
            let from_tokens = KassetteScrollbarPalette::from_tokens(&tokens);
            let style = ctx.global_style();
            let from_visuals = KassetteScrollbarPalette::from_visuals(&style.visuals);
            assert_eq!(from_tokens, from_visuals, "preset {preset:?} mismatch");
            assert_eq!(from_tokens.handle_active, tokens.accent);
            assert_ne!(from_tokens.track_bg, from_tokens.handle_dormant);
            assert_ne!(from_tokens.track_bg, from_tokens.handle_active);
        }
    }

    #[test]
    fn apply_theme_configures_kassette_scroll_style_for_dark_and_light() {
        let ctx = egui::Context::default();
        for preset in [ThemePreset::KassetteMidnight, ThemePreset::PaperLight] {
            let cfg = ThemeConfig {
                preset,
                accent_rgb: preset.default_accent(),
                ..ThemeConfig::default()
            };
            apply_theme(&ctx, &cfg, None);
            let scroll = ctx.global_style().spacing.scroll;
            assert_eq!(scroll, kassette_scroll_style());
            assert!(scroll.floating);
            assert_eq!(scroll.bar_width, 9.0);
            assert_eq!(scroll.floating_allocated_width, 8.5);
        }
    }

    fn run_headless_panel(ctx: &egui::Context, body: impl FnMut(&mut egui::Ui)) -> egui::FullOutput {
        let mut body = body;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                body(ui);
            });
        });
        out.textures_delta.clear();
        out
    }

    #[test]
    fn show_kassette_preserves_inner_and_outer_widget_visuals() {
        let ctx = egui::Context::default();
        let cfg = ThemeConfig::default();
        let tokens = apply_theme(&ctx, &cfg, None);
        let orig_style = ctx.global_style();
        let orig_inactive = orig_style.visuals.widgets.inactive;
        let orig_extreme = orig_style.visuals.extreme_bg_color;
        let orig_fg_flag = orig_style.spacing.scroll.foreground_color;

        let mut inner_matched = false;
        let mut outer_matched = false;
        let _out = run_headless_panel(&ctx, |ui| {
            ui.set_height(120.0);
            egui::ScrollArea::vertical()
                .max_height(80.0)
                .show_kassette(ui, |inner| {
                    inner_matched = inner.visuals().widgets.inactive == orig_inactive
                        && inner.visuals().extreme_bg_color == orig_extreme
                        && inner.spacing().scroll.foreground_color == orig_fg_flag;
                    for i in 0..20 {
                        inner.label(format!("Track {i}"));
                    }
                });
            outer_matched = ui.visuals().widgets.inactive == orig_inactive
                && ui.visuals().extreme_bg_color == orig_extreme
                && ui.spacing().scroll.foreground_color == orig_fg_flag;
        });

        assert!(inner_matched);
        assert!(outer_matched);
        assert_eq!(
            KassetteScrollbarPalette::from_tokens(&tokens).handle_active,
            tokens.accent
        );
    }

    #[test]
    fn show_rows_kassette_preserves_widget_visuals() {
        let ctx = egui::Context::default();
        let cfg = ThemeConfig {
            preset: ThemePreset::PaperLight,
            accent_rgb: ThemePreset::PaperLight.default_accent(),
            ..ThemeConfig::default()
        };
        apply_theme(&ctx, &cfg, None);
        let orig_hovered = ctx.global_style().visuals.widgets.hovered;

        let mut inner_matched = false;
        let mut outer_matched = false;
        let _out = run_headless_panel(&ctx, |ui| {
            ui.set_height(100.0);
            egui::ScrollArea::vertical()
                .max_height(80.0)
                .show_rows_kassette(ui, 18.0, 50, |inner, range| {
                    inner_matched = inner.visuals().widgets.hovered == orig_hovered;
                    for r in range {
                        inner.label(format!("Row {r}"));
                    }
                });
            outer_matched = ui.visuals().widgets.hovered == orig_hovered;
        });

        assert!(inner_matched);
        assert!(outer_matched);
    }
}

