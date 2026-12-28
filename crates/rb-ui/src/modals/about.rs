use crate::i18n::{t, tf};
use crate::modals::show_themed_window;
use crate::theme::ThemeTokens;
use crate::window_chrome::draw_brand_logo_sized;
use eframe::egui;
use egui::{RichText, Vec2};

pub(crate) fn show_about_window(ctx: &egui::Context, open: &mut bool, tokens: &ThemeTokens) {
    if !*open {
        return;
    }
    let mut is_open = *open;
    let mut close_clicked = false;
    show_themed_window(
        ctx,
        t("modals.about.title"),
        &mut is_open,
        tokens,
        [360.0, 228.0],
        false,
        Some("sonde_about"),
        |ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.horizontal(|ui| {
                    draw_brand_logo_sized(ui, Vec2::splat(50.0));
                    ui.add_space(8.0);
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("Sonde")
                                .heading()
                                .strong()
                                .color(tokens.text_primary),
                        );
                        ui.label(
                            RichText::new(tf(
                                "modals.about.version",
                                &[("version", env!("CARGO_PKG_VERSION"))],
                            ))
                            .small()
                            .color(tokens.text_muted),
                        );
                    });
                });
                ui.separator();
                ui.label(
                    RichText::new(t("modals.about.tagline")).color(tokens.text_primary),
                );
                ui.label(
                    RichText::new(t("modals.about.stack"))
                        .small()
                        .color(tokens.text_muted),
                );
                ui.add_space(4.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(egui::Button::new(t("common.close")).min_size(Vec2::new(72.0, 24.0)))
                        .clicked()
                    {
                        close_clicked = true;
                    }
                });
            });
        },
    );
    *open = is_open && !close_clicked;
}

