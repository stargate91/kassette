use super::PreferencesState;
use super::section::pref_section;
use crate::i18n::t;
use crate::shortcuts::{ShortcutAction, ShortcutCombo, capture_pressed_combo};
use crate::theme::ThemeTokens;
use eframe::egui;
use std::collections::BTreeMap;

pub(super) fn show_shortcuts_tab(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    state: &mut PreferencesState,
    shortcuts: &mut BTreeMap<ShortcutAction, ShortcutCombo>,
    tokens: &ThemeTokens,
) {
    if let Some(target_act) = state.capturing_shortcut {
        let cancel = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        if cancel {
            state.capturing_shortcut = None;
        } else if let Some(combo) = ctx.input(capture_pressed_combo) {
            shortcuts.insert(target_act, combo);
            state.capturing_shortcut = None;
        }
    }

    pref_section(ui, tokens, t("prefs.shortcuts.bindings_heading"), |ui| {
        ui.label(
            egui::RichText::new(t("prefs.shortcuts.intro"))
                .small()
                .color(tokens.text_muted),
        );
        ui.add_space(2.0);
        egui::Grid::new("shortcuts_grid")
            .num_columns(3)
            .spacing([14.0, 5.0])
            .striped(true)
            .show(ui, |ui| {
                for act in ShortcutAction::ALL {
                    ui.label(act.label());
                    let is_cap = state.capturing_shortcut == Some(act);
                    let binding_txt = if is_cap {
                        t("prefs.shortcuts.press_key").to_string()
                    } else {
                        shortcuts
                            .get(&act)
                            .map(ShortcutCombo::display)
                            .unwrap_or_else(|| t("prefs.shortcuts.unbound").into())
                    };
                    ui.monospace(binding_txt);
                    if ui
                        .button(if is_cap {
                            t("common.cancel")
                        } else {
                            t("prefs.shortcuts.rebind")
                        })
                        .clicked()
                    {
                        state.capturing_shortcut = if is_cap { None } else { Some(act) };
                    }
                    ui.end_row();
                }
            });
    });
}
