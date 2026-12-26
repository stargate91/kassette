use crate::i18n::{t, tf};
use crate::masstagger::{
    CaseMode, MasstagAction, MasstagScript, default_masstag_scripts, preview_masstag_diff,
};
use crate::modals::show_themed_window;
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
use eframe::egui;
use egui::{RichText, Vec2};
use rb_core::Track;

#[derive(Default)]
pub struct MasstaggerDialog {
    pub open: bool,
    pub selected_idx: usize,
    pub tracks: Vec<Track>,
    pub working_script: Option<MasstagScript>,
}

impl MasstaggerDialog {
    pub fn open_with(&mut self, tracks: Vec<Track>, scripts: &[MasstagScript]) {
        self.tracks = tracks
            .into_iter()
            .filter(|t| !t.is_stream() && t.subsong_index.is_none())
            .collect();
        if self.selected_idx >= scripts.len() {
            self.selected_idx = 0;
        }
        self.working_script = scripts
            .get(self.selected_idx)
            .cloned()
            .or_else(|| default_masstag_scripts().into_iter().next());
        self.open = !self.tracks.is_empty();
    }
}

pub fn show_masstagger_dialog(
    ctx: &egui::Context,
    dlg: &mut MasstaggerDialog,
    scripts: &mut Vec<MasstagScript>,
    tokens: &ThemeTokens,
) -> Option<(Vec<Track>, MasstagScript)> {
    if !dlg.open {
        return None;
    }
    if dlg.working_script.is_none() {
        dlg.working_script = scripts
            .get(dlg.selected_idx)
            .cloned()
            .or_else(|| default_masstag_scripts().into_iter().next());
    }

    let mut open = dlg.open;
    let mut close_clicked = false;
    let mut apply_result: Option<(Vec<Track>, MasstagScript)> = None;

    let count_s = dlg.tracks.len().to_string();
    show_themed_window(
        ctx,
        tf("modals.masstagger.title", &[("count", &count_s)]),
        &mut open,
        tokens,
        [740.0, 520.0],
        true,
        Some("kassette_masstagger"),
        |ui| {
            let Some(ref mut script) = dlg.working_script else {
                return;
            };

            ui.horizontal(|ui| {
                ui.label(t("modals.masstagger.script"));
                egui::ComboBox::from_id_salt("masstag_script_combo")
                    .selected_text(&script.name)
                    .width(240.0)
                    .show_ui(ui, |ui| {
                        for (idx, sc) in scripts.iter().enumerate() {
                            if ui
                                .selectable_label(dlg.selected_idx == idx, &sc.name)
                                .clicked()
                            {
                                dlg.selected_idx = idx;
                                *script = sc.clone();
                            }
                        }
                    });
                ui.add_sized([150.0, 20.0], egui::TextEdit::singleline(&mut script.name));
                if ui.button(t("modals.masstagger.save_script")).clicked() {
                    if let Some(pos) = scripts.iter().position(|s| s.name == script.name) {
                        scripts[pos] = script.clone();
                        dlg.selected_idx = pos;
                    } else if !script.name.trim().is_empty() {
                        scripts.push(script.clone());
                        dlg.selected_idx = scripts.len() - 1;
                    }
                }
                if scripts.len() > 1 && ui.button(t("common.remove")).clicked() {
                    scripts.remove(dlg.selected_idx);
                    dlg.selected_idx = dlg.selected_idx.min(scripts.len().saturating_sub(1));
                    *script = scripts[dlg.selected_idx].clone();
                }
            });

            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(t("modals.masstagger.add_action")).small());
                if ui.button("+ Guess").clicked() {
                    script.actions.push(MasstagAction::GuessFromFilename {
                        pattern: "%tracknumber% - %artist% - %title%".into(),
                    });
                }
                if ui.button("+ Format").clicked() {
                    script.actions.push(MasstagAction::FormatField {
                        target: "TITLE".into(),
                        pattern: "%title%".into(),
                    });
                }
                if ui.button("+ Copy").clicked() {
                    script.actions.push(MasstagAction::CopyField {
                        from: "ARTIST".into(),
                        to: "ALBUM ARTIST".into(),
                    });
                }
                if ui.button("+ Replace").clicked() {
                    script.actions.push(MasstagAction::ReplaceText {
                        target: "TITLE".into(),
                        find: "_".into(),
                        replace: " ".into(),
                        case_sensitive: true,
                    });
                }
                if ui.button("+ Case").clicked() {
                    script.actions.push(MasstagAction::NormalizeCase {
                        target: "TITLE".into(),
                        mode: CaseMode::TitleCase,
                    });
                }
                if ui.button("+ Trim").clicked() {
                    script.actions.push(MasstagAction::TrimWhitespace { target: None });
                }
                if ui.button("+ Remove").clicked() {
                    script.actions.push(MasstagAction::RemoveField {
                        target: "COMMENT".into(),
                    });
                }
            });

            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt("masstag_actions_scroll")
                .max_height(155.0)
                .show_kassette(ui, |ui| {
                    let mut remove_idx = None;
                    let mut swap_pair = None;
                    let len = script.actions.len();
                    for (idx, act) in script.actions.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("{}. {}", idx + 1, act.kind_label()))
                                    .small()
                                    .strong()
                                    .color(tokens.accent),
                            );
                            match act {
                                MasstagAction::GuessFromFilename { pattern } => {
                                    ui.add_sized([290.0, 20.0], egui::TextEdit::singleline(pattern));
                                }
                                MasstagAction::FormatField { target, pattern } => {
                                    ui.add_sized([90.0, 20.0], egui::TextEdit::singleline(target));
                                    ui.label("<-");
                                    ui.add_sized([200.0, 20.0], egui::TextEdit::singleline(pattern));
                                }
                                MasstagAction::CopyField { from, to } => {
                                    ui.add_sized([95.0, 20.0], egui::TextEdit::singleline(from));
                                    ui.label("->");
                                    ui.add_sized([95.0, 20.0], egui::TextEdit::singleline(to));
                                }
                                MasstagAction::ReplaceText {
                                    target,
                                    find,
                                    replace,
                                    case_sensitive,
                                } => {
                                    ui.add_sized([75.0, 20.0], egui::TextEdit::singleline(target));
                                    ui.add_sized([95.0, 20.0], egui::TextEdit::singleline(find));
                                    ui.label("->");
                                    ui.add_sized([95.0, 20.0], egui::TextEdit::singleline(replace));
                                    ui.checkbox(case_sensitive, "Aa");
                                }
                                MasstagAction::NormalizeCase { target, mode } => {
                                    ui.add_sized([95.0, 20.0], egui::TextEdit::singleline(target));
                                    egui::ComboBox::from_id_salt(("masstag_case", idx))
                                        .selected_text(mode.label())
                                        .width(120.0)
                                        .show_ui(ui, |ui| {
                                            for m in CaseMode::ALL {
                                                ui.selectable_value(mode, m, m.label());
                                            }
                                        });
                                }
                                MasstagAction::TrimWhitespace { target } => {
                                    let mut field_str = target.clone().unwrap_or_default();
                                    if ui
                                        .add_sized(
                                            [130.0, 20.0],
                                            egui::TextEdit::singleline(&mut field_str)
                                                .hint_text("(all fields)"),
                                        )
                                        .changed()
                                    {
                                        let trimmed = field_str.trim().to_string();
                                        *target = (!trimmed.is_empty()).then_some(trimmed);
                                    }
                                }
                                MasstagAction::RemoveField { target } => {
                                    ui.add_sized([120.0, 20.0], egui::TextEdit::singleline(target));
                                }
                            }
                            if idx > 0 && ui.small_button("^").clicked() {
                                swap_pair = Some((idx - 1, idx));
                            }
                            if idx + 1 < len && ui.small_button("v").clicked() {
                                swap_pair = Some((idx, idx + 1));
                            }
                            if ui.small_button("×").clicked() {
                                remove_idx = Some(idx);
                            }
                        });
                    }
                    if let Some((a, b)) = swap_pair {
                        script.actions.swap(a, b);
                    }
                    if let Some(idx) = remove_idx {
                        script.actions.remove(idx);
                    }
                });

            ui.separator();
            let diffs = preview_masstag_diff(&dlg.tracks, script);
            let diff_s = diffs.len().to_string();
            ui.label(
                RichText::new(tf("modals.masstagger.preview_count", &[("count", &diff_s)]))
                    .strong(),
            );

            egui::ScrollArea::vertical()
                .id_salt("masstag_preview_scroll")
                .max_height(175.0)
                .show_kassette(ui, |ui| {
                    if diffs.is_empty() {
                        ui.label(
                            RichText::new(t("modals.masstagger.no_changes"))
                                .small()
                                .color(tokens.text_muted),
                        );
                    } else {
                        egui::Grid::new("masstag_diff_grid")
                            .num_columns(4)
                            .striped(true)
                            .show(ui, |ui| {
                                ui.strong(t("modals.masstagger.col_track"));
                                ui.strong(t("modals.masstagger.col_field"));
                                ui.strong(t("modals.masstagger.col_before"));
                                ui.strong(t("modals.masstagger.col_after"));
                                ui.end_row();
                                for d in diffs.iter().take(200) {
                                    ui.add(egui::Label::new(&d.track_title).truncate());
                                    ui.label(RichText::new(&d.field).small().color(tokens.accent));
                                    ui.label(
                                        RichText::new(&d.before)
                                            .small()
                                            .color(tokens.text_muted),
                                    );
                                    ui.label(
                                        RichText::new(&d.after)
                                            .small()
                                            .color(tokens.success),
                                    );
                                    ui.end_row();
                                }
                            });
                    }
                });

            ui.add_space(6.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(egui::Button::new(t("common.cancel")).min_size(Vec2::new(72.0, 24.0)))
                    .clicked()
                {
                    close_clicked = true;
                }
                if ui
                    .add_enabled(
                        !diffs.is_empty(),
                        egui::Button::new(t("modals.masstagger.run_write"))
                            .min_size(Vec2::new(110.0, 24.0)),
                    )
                    .clicked()
                {
                    apply_result = Some((dlg.tracks.clone(), script.clone()));
                    close_clicked = true;
                }
            });
        },
    );

    dlg.open = open && !close_clicked;
    apply_result
}

