use eframe::egui;

#[cfg(test)]
pub use rack_ui::{
    RackScrollbarPalette as KassetteScrollbarPalette, rack_scroll_style as kassette_scroll_style,
};
pub use rack_ui::{
    SavedScrollbarStyle, begin_rack_scrollbar as begin_kassette_scrollbar,
    restore_rack_scrollbar as restore_kassette_scrollbar,
};

/// Renders an [`egui::ScrollArea`] with scoped track & accent handle styling, without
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
        rack_ui::RackScrollAreaExt::show_rack(self, ui, add_contents)
    }

    fn show_rows_kassette<R>(
        self,
        ui: &mut egui::Ui,
        row_height_sans_spacing: f32,
        total_rows: usize,
        add_contents: impl FnOnce(&mut egui::Ui, std::ops::Range<usize>) -> R,
    ) -> egui::scroll_area::ScrollAreaOutput<R> {
        rack_ui::RackScrollAreaExt::show_rows_rack(
            self,
            ui,
            row_height_sans_spacing,
            total_rows,
            add_contents,
        )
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
            let from_tokens = KassetteScrollbarPalette::from_tokens(&tokens.to_rack());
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
}
