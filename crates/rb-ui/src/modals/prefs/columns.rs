use super::section::pref_section;
use super::{PreferencesState, UiPrefActions};
use crate::ColumnSpec;
use crate::i18n::{t, tf};
use crate::icons::{IconKind, icon_button, paint_icon};
use crate::theme::{KassetteScrollAreaExt, ThemeConfig, ThemeTokens};
use eframe::egui;
use rb_titlefmt::TitleFormat;

pub(super) fn show_columns_tab(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    columns: &mut Vec<ColumnSpec>,
    theme: &mut ThemeConfig,
    tokens: &ThemeTokens,
    actions: &mut UiPrefActions,
) {
    let accent = tokens.accent;

    pref_section(ui, tokens, t("prefs.columns.row_appearance_heading"), |ui| {
        if ui
            .checkbox(
                &mut theme.alternating_row_bg,
                t("prefs.columns.alternating_row_bg"),
            )
            .changed()
        {
            actions.theme_changed = true;
        }
    });

    pref_section(ui, tokens, t("prefs.columns.columns_list_heading"), |ui| {
        ui.label(
            egui::RichText::new(t("prefs.columns.intro"))
                .small()
                .color(tokens.text_muted),
        );
        let mut remove_idx: Option<usize> = None;
        let mut swap_indices: Option<(usize, usize)> = None;
        let col_count = columns.len();
        egui::ScrollArea::vertical()
            .max_height(210.0)
            .show_kassette(ui, |ui| {
                for (i, col) in columns.iter_mut().enumerate().skip(1) {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!("#{i}"))
                                .small()
                                .monospace()
                                .color(tokens.text_muted),
                        );
                        if ui
                            .add_enabled_ui(i > 1, |ui| {
                                icon_button(
                                    ui,
                                    IconKind::ChevronUp,
                                    egui::vec2(20.0, 20.0),
                                    t("prefs.columns.move_earlier"),
                                    false,
                                    accent,
                                )
                            })
                            .inner
                            .clicked()
                        {
                            swap_indices = Some((i, i - 1));
                        }
                        if ui
                            .add_enabled_ui(i + 1 < col_count, |ui| {
                                icon_button(
                                    ui,
                                    IconKind::ChevronDown,
                                    egui::vec2(20.0, 20.0),
                                    t("prefs.columns.move_later"),
                                    false,
                                    accent,
                                )
                            })
                            .inner
                            .clicked()
                        {
                            swap_indices = Some((i, i + 1));
                        }
                        if ui
                            .add_sized([90.0, 20.0], egui::TextEdit::singleline(&mut col.title))
                            .changed()
                        {
                            actions.columns_changed = true;
                        }
                        if ui
                            .add_sized([130.0, 20.0], egui::TextEdit::singleline(&mut col.pattern))
                            .changed()
                        {
                            actions.columns_changed = true;
                        }
                        if !col.pattern.is_empty()
                            && let Err(err) = TitleFormat::compile(&col.pattern)
                        {
                            let (warn_r, warn_resp) =
                                ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
                            paint_icon(
                                ui.painter(),
                                warn_r.shrink(1.0),
                                IconKind::Warning,
                                tokens.danger,
                            );
                            let err_s = err.to_string();
                            warn_resp
                                .on_hover_text(tf("prefs.columns.pattern_error", &[("err", &err_s)]));
                        }
                        if ui
                            .add(
                                egui::DragValue::new(&mut col.width)
                                    .range(40.0..=1400.0)
                                    .suffix("px"),
                            )
                            .changed()
                        {
                            actions.columns_changed = true;
                        }
                        if ui.button(t("common.remove")).clicked() {
                            remove_idx = Some(i);
                        }
                    });
                }
            });
        if let Some((a, b)) = swap_indices {
            columns.swap(a, b);
            actions.columns_changed = true;
        }
        if let Some(idx) = remove_idx {
            columns.remove(idx);
            actions.columns_changed = true;
        }
    });

    pref_section(ui, tokens, t("prefs.columns.presets_heading"), |ui| {
        ui.horizontal_wrapped(|ui| {
            for &(title, pattern, width) in ColumnSpec::PRESETS {
                let active = columns.iter().any(|c| c.matches_preset(title, pattern));
                if ui.selectable_label(active, title).clicked() {
                    ColumnSpec::toggle_preset(columns, title, pattern, width);
                    actions.columns_changed = true;
                }
            }
        });
    });

    pref_section(ui, tokens, t("prefs.columns.add_column_heading"), |ui| {
        ui.horizontal_wrapped(|ui| {
            let avail = ui.available_width();
            let title_w = (avail * 0.24).clamp(80.0, 120.0);
            let pat_w = (avail - title_w - 105.0).clamp(110.0, 280.0);
            ui.add_sized(
                [title_w, 20.0],
                egui::TextEdit::singleline(&mut state.new_col_title)
                    .hint_text(t("prefs.columns.title_hint")),
            );
            ui.add_sized(
                [pat_w, 20.0],
                egui::TextEdit::singleline(&mut state.new_col_pattern)
                    .hint_text(t("prefs.columns.pattern_hint")),
            );
            let new_valid = state.new_col_pattern.is_empty()
                || TitleFormat::compile(&state.new_col_pattern).is_ok();
            let can_add = !state.new_col_title.trim().is_empty() && new_valid;
            if ui
                .add_enabled(can_add, egui::Button::new(t("prefs.columns.add_column")))
                .clicked()
            {
                columns.push(ColumnSpec {
                    title: std::mem::take(&mut state.new_col_title),
                    pattern: std::mem::take(&mut state.new_col_pattern),
                    width: 140.0,
                });
                actions.columns_changed = true;
            }
        });
        if !state.new_col_pattern.is_empty()
            && let Err(err) = TitleFormat::compile(&state.new_col_pattern)
        {
            let err_s = err.to_string();
            ui.colored_label(
                tokens.danger,
                tf("prefs.columns.pattern_error", &[("err", &err_s)]),
            );
        }
    });
}
