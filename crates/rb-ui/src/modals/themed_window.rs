use crate::theme::ThemeTokens;
use eframe::egui;

#[cfg(test)]
pub(crate) fn mark_window_open_state(
    ctx: &egui::Context,
    layer_id: egui::LayerId,
    is_open: bool,
) {
    rack_ui::mark_window_open_state(ctx, layer_id, is_open);
}

fn i18n_labels() -> rack_ui::WindowControlLabels<'static> {
    rack_ui::WindowControlLabels {
        minimize: crate::i18n::t("window.minimize"),
        maximize: crate::i18n::t("window.maximize"),
        restore: crate::i18n::t("window.restore"),
        close: crate::i18n::t("window.close"),
    }
}

/// Renders a modal or floating window using Kassette's integrated titlebar chrome.
#[allow(clippy::too_many_arguments)]
pub(crate) fn show_themed_window(
    ctx: &egui::Context,
    title: impl Into<String>,
    open: &mut bool,
    tokens: &ThemeTokens,
    default_size: [f32; 2],
    resizable: bool,
    id_salt: Option<&str>,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    rack_ui::themed_window::show_themed_window_with_labels(
        ctx,
        title,
        open,
        &tokens.to_rack(),
        default_size,
        resizable,
        false,
        id_salt,
        &i18n_labels(),
        add_contents,
    );
}

/// Renders a floating window that also supports maximizing/restoring to the full viewport
/// via a titlebar button or double-clicking the titlebar.
#[allow(clippy::too_many_arguments)]
pub(crate) fn show_themed_window_maximizable(
    ctx: &egui::Context,
    title: impl Into<String>,
    open: &mut bool,
    tokens: &ThemeTokens,
    default_size: [f32; 2],
    resizable: bool,
    id_salt: Option<&str>,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    rack_ui::themed_window::show_themed_window_with_labels(
        ctx,
        title,
        open,
        &tokens.to_rack(),
        default_size,
        resizable,
        true,
        id_salt,
        &i18n_labels(),
        add_contents,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{ThemeConfig, ThemeTokens};

    #[test]
    fn show_themed_window_keeps_compact_titlebar_and_body_top() {
        let ctx = egui::Context::default();
        let tokens = ThemeTokens::from_config(&ThemeConfig::default(), None);
        let mut open = true;
        let mut body_top = 0.0_f32;
        let mut win_top = 0.0_f32;
        let mut win_rect = egui::Rect::NOTHING;

        for _ in 0..3 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1920.0, 1080.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    show_themed_window(
                        ui.ctx(),
                        "Preferences",
                        &mut open,
                        &tokens,
                        [640.0, 500.0],
                        true,
                        Some("test_themed_win"),
                        |ui| {
                            win_rect = ui.max_rect();
                            body_top = ui.cursor().top();
                            win_top = ui.clip_rect().top();
                            ui.label("Body");
                        },
                    );
                },
            );
            out.textures_delta.clear();
        }

        assert!(body_top > win_top);
        assert!(
            body_top - win_top < 80.0,
            "titlebar expanded unexpectedly: body_top={body_top}, win_top={win_top}"
        );
        assert!(
            win_rect.width() <= 680.0,
            "window expanded horizontally: width={}",
            win_rect.width()
        );
    }

    fn escape_input() -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1920.0, 1080.0),
            )),
            events: vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        }
    }

    fn plain_input() -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1920.0, 1080.0),
            )),
            ..Default::default()
        }
    }

    #[test]
    fn show_themed_window_closes_on_escape_even_with_focused_text_edit() {
        let ctx = egui::Context::default();
        let tokens = ThemeTokens::from_config(&ThemeConfig::default(), None);
        let mut open = true;
        let mut text = String::from("hello");
        let te_id = egui::Id::unique("themed_win_focus_input");

        let mut out = ctx.run_ui(plain_input(), |ui| {
            show_themed_window(
                ui.ctx(),
                "Rename",
                &mut open,
                &tokens,
                [400.0, 200.0],
                false,
                Some("test_esc_focused"),
                |ui| {
                    let resp = ui.add(egui::TextEdit::singleline(&mut text).id(te_id));
                    resp.request_focus();
                },
            );
        });
        out.textures_delta.clear();
        assert!(open);
        assert!(ctx.memory(|m| m.has_focus(te_id)));

        let mut out = ctx.run_ui(escape_input(), |ui| {
            show_themed_window(
                ui.ctx(),
                "Rename",
                &mut open,
                &tokens,
                [400.0, 200.0],
                false,
                Some("test_esc_focused"),
                |ui| {
                    ui.add(egui::TextEdit::singleline(&mut text).id(te_id));
                },
            );
        });
        out.textures_delta.clear();
        assert!(!open, "Escape must close focused themed window");
    }

    #[test]
    fn show_themed_window_escape_closes_only_top_window_and_respects_open_popup() {
        let ctx = egui::Context::default();
        let tokens = ThemeTokens::from_config(&ThemeConfig::default(), None);
        let mut base_open = true;
        let mut top_open = true;
        let combo_id = egui::Id::unique("test_esc_combo");
        let mut selected = 0usize;

        // Frame 1: open base window, top window, and open ComboBox popup inside top window.
        let mut out = ctx.run_ui(plain_input(), |ui| {
            show_themed_window(
                ui.ctx(),
                "Base",
                &mut base_open,
                &tokens,
                [400.0, 300.0],
                false,
                Some("test_esc_base"),
                |ui| {
                    ui.label("Base");
                },
            );
            show_themed_window(
                ui.ctx(),
                "Top",
                &mut top_open,
                &tokens,
                [320.0, 240.0],
                false,
                Some("test_esc_top"),
                |ui| {
                    egui::ComboBox::from_id_salt(combo_id)
                        .selected_text("A")
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut selected, 0, "A");
                            ui.selectable_value(&mut selected, 1, "B");
                        });
                },
            );
            egui::Popup::open_id(ui.ctx(), combo_id);
        });
        out.textures_delta.clear();
        assert!(egui::Popup::is_id_open(&ctx, combo_id));

        // First Escape closes only the open popup; both windows stay open.
        let mut out = ctx.run_ui(escape_input(), |ui| {
            show_themed_window(
                ui.ctx(),
                "Base",
                &mut base_open,
                &tokens,
                [400.0, 300.0],
                false,
                Some("test_esc_base"),
                |ui| {
                    ui.label("Base");
                },
            );
            show_themed_window(
                ui.ctx(),
                "Top",
                &mut top_open,
                &tokens,
                [320.0, 240.0],
                false,
                Some("test_esc_top"),
                |ui| {
                    egui::ComboBox::from_id_salt(combo_id)
                        .selected_text("A")
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut selected, 0, "A");
                            ui.selectable_value(&mut selected, 1, "B");
                        });
                },
            );
        });
        out.textures_delta.clear();
        assert!(!egui::Popup::is_id_open(&ctx, combo_id));
        assert!(top_open, "top window must remain open when popup consumed Escape");
        assert!(base_open);

        // Second Escape closes the top window while keeping the base window open.
        let mut out = ctx.run_ui(escape_input(), |ui| {
            show_themed_window(
                ui.ctx(),
                "Base",
                &mut base_open,
                &tokens,
                [400.0, 300.0],
                false,
                Some("test_esc_base"),
                |ui| {
                    ui.label("Base");
                },
            );
            show_themed_window(
                ui.ctx(),
                "Top",
                &mut top_open,
                &tokens,
                [320.0, 240.0],
                false,
                Some("test_esc_top"),
                |ui| {
                    ui.label("Top");
                },
            );
        });
        out.textures_delta.clear();
        assert!(!top_open, "second Escape must close the top window");
        assert!(base_open, "underlying base window must stay open");

        // Third Escape closes the base window.
        let mut out = ctx.run_ui(escape_input(), |ui| {
            show_themed_window(
                ui.ctx(),
                "Base",
                &mut base_open,
                &tokens,
                [400.0, 300.0],
                false,
                Some("test_esc_base"),
                |ui| {
                    ui.label("Base");
                },
            );
        });
        out.textures_delta.clear();
        assert!(!base_open, "third Escape must close the base window");
    }

    #[test]
    fn show_themed_window_maximizable_toggles_full_view_on_titlebar_double_click_and_restores() {
        let ctx = egui::Context::default();
        let tokens = ThemeTokens::from_config(&ThemeConfig::default(), None);
        let mut open = true;
        let mut body_rect = egui::Rect::NOTHING;

        // Establish initial floating geometry.
        for _ in 0..3 {
            let mut out = ctx.run_ui(plain_input(), |ui| {
                show_themed_window_maximizable(
                    ui.ctx(),
                    "Spectrogram - Track",
                    &mut open,
                    &tokens,
                    [860.0, 520.0],
                    true,
                    Some("test_spec_max"),
                    |ui| {
                        body_rect = ui.max_rect();
                    },
                );
            });
            out.textures_delta.clear();
        }
        let floating_rect = body_rect;
        assert!(floating_rect.width() < 1200.0);

        // Titlebar sits immediately above `body_rect` (inside 12px margin + 30px header).
        let title_pos = egui::pos2(floating_rect.center().x, floating_rect.top() - 25.0);
        let dbl_click = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1920.0, 1080.0),
            )),
            time: Some(0.1),
            events: vec![
                egui::Event::PointerMoved(title_pos),
                egui::Event::PointerButton {
                    pos: title_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: title_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: title_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: title_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        let mut out = ctx.run_ui(dbl_click, |ui| {
            show_themed_window_maximizable(
                ui.ctx(),
                "Spectrogram - Track",
                &mut open,
                &tokens,
                [860.0, 520.0],
                true,
                Some("test_spec_max"),
                |ui| {
                    body_rect = ui.max_rect();
                },
            );
        });
        out.textures_delta.clear();

        // Render maximized frames and verify it fills the 1920x1080 viewport.
        for _ in 0..2 {
            let mut out = ctx.run_ui(plain_input(), |ui| {
                show_themed_window_maximizable(
                    ui.ctx(),
                    "Spectrogram - Track",
                    &mut open,
                    &tokens,
                    [860.0, 520.0],
                    true,
                    Some("test_spec_max"),
                    |ui| {
                        body_rect = ui.max_rect();
                    },
                );
            });
            out.textures_delta.clear();
        }
        assert!(
            body_rect.width() > 1880.0 && body_rect.height() > 1000.0,
            "expected full-viewport maximized body, got {body_rect:?}"
        );

        // Double-click the maximized titlebar to restore original floating geometry.
        let max_title_pos = egui::pos2(960.0, 15.0);
        let dbl_restore = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1920.0, 1080.0),
            )),
            time: Some(1.0),
            events: vec![
                egui::Event::PointerMoved(max_title_pos),
                egui::Event::PointerButton {
                    pos: max_title_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: max_title_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: max_title_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: max_title_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        let mut out = ctx.run_ui(dbl_restore, |ui| {
            show_themed_window_maximizable(
                ui.ctx(),
                "Spectrogram - Track",
                &mut open,
                &tokens,
                [860.0, 520.0],
                true,
                Some("test_spec_max"),
                |ui| {
                    body_rect = ui.max_rect();
                },
            );
        });
        out.textures_delta.clear();

        for _ in 0..2 {
            let mut out = ctx.run_ui(plain_input(), |ui| {
                show_themed_window_maximizable(
                    ui.ctx(),
                    "Spectrogram - Track",
                    &mut open,
                    &tokens,
                    [860.0, 520.0],
                    true,
                    Some("test_spec_max"),
                    |ui| {
                        body_rect = ui.max_rect();
                    },
                );
            });
            out.textures_delta.clear();
        }
        assert!(
            (body_rect.width() - floating_rect.width()).abs() < 2.0
                && (body_rect.height() - floating_rect.height()).abs() < 2.0
                && (body_rect.min - floating_rect.min).length() < 2.0,
            "expected restored floating rect {floating_rect:?}, got {body_rect:?}"
        );
    }
}

