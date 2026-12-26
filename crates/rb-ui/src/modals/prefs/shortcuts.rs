use super::PreferencesState;
use crate::i18n::t;
use crate::shortcuts::{ShortcutAction, ShortcutCombo, capture_pressed_combo, default_shortcuts};
use crate::theme::KassetteScrollAreaExt;
use eframe::egui;
use std::collections::BTreeMap;

pub(super) fn show_shortcuts_tab(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    state: &mut PreferencesState,
    shortcuts: &mut BTreeMap<ShortcutAction, ShortcutCombo>,
) {
    if let Some(target_act) = state.capturing_shortcut {
        let cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        if cancel {
            state.capturing_shortcut = None;
        } else if let Some(combo) = ctx.input(capture_pressed_combo) {
            shortcuts.insert(target_act, combo);
            state.capturing_shortcut = None;
        }
    }

    ui.horizontal(|ui| {
        ui.label(t("prefs.shortcuts.intro"));
        if ui.button(t("prefs.shortcuts.reset_defaults")).clicked() {
            *shortcuts = default_shortcuts();
            state.capturing_shortcut = None;
        }
    });
    ui.separator();
    egui::ScrollArea::vertical().show_kassette(ui, |ui| {
        egui::Grid::new("shortcuts_grid")
            .num_columns(3)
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

