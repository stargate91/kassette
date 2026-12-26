use crate::i18n::t;
use crate::modals::show_themed_window;
use crate::text_tools::{TextToolPreset, format_tracks_with_preset};
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
use eframe::egui;
use egui::{RichText, Vec2};
use rb_core::Track;

#[derive(Default)]
pub struct TextToolsDialog {
    pub open: bool,
    pub selected_idx: usize,
    pub tracks: Vec<Track>,
    pub working_preset: Option<TextToolPreset>,
}

impl TextToolsDialog {
    pub fn open_with(&mut self, tracks: Vec<Track>, presets: &[TextToolPreset]) {
        self.tracks = tracks;
        if self.selected_idx >= presets.len() {
            self.selected_idx = 0;
        }
        self.working_preset = presets.get(self.selected_idx).cloned();
        self.open = !self.tracks.is_empty();
    }
}

pub fn show_text_tools_dialog(
    ctx: &egui::Context,
    dlg: &mut TextToolsDialog,
    presets: &mut Vec<TextToolPreset>,
    tokens: &ThemeTokens,
) {
    if !dlg.open {
        return;
    }
    if dlg.working_preset.is_none() {
        dlg.working_preset = presets.get(dlg.selected_idx).cloned().or_else(|| {
            Some(TextToolPreset {
                name: "Custom".into(),
                header: String::new(),
                row_pattern: "[%artist% - ]%title%".into(),
                footer: String::new(),
            })
        });
    }

    let mut open = dlg.open;
    let mut close_clicked = false;
    show_themed_window(
        ctx,
        t("modals.text_tools.title"),
        &mut open,
        tokens,
        [620.0, 440.0],
        true,
        Some("kassette_text_tools"),
        |ui| {
            let Some(ref mut preset) = dlg.working_preset else {
                return;
            };
            ui.horizontal(|ui| {
                ui.label(t("modals.text_tools.preset"));
                egui::ComboBox::from_id_salt("text_tools_preset_combo")
                    .selected_text(&preset.name)
                    .width(200.0)
                    .show_ui(ui, |ui| {
                        for (idx, p) in presets.iter().enumerate() {
                            if ui
                                .selectable_label(dlg.selected_idx == idx, &p.name)
                                .clicked()
                            {
                                dlg.selected_idx = idx;
                                *preset = p.clone();
                            }
                        }
                    });
                if ui.button(t("modals.text_tools.save_preset")).clicked() {
                    if let Some(pos) = presets.iter().position(|p| p.name == preset.name) {
                        presets[pos] = preset.clone();
                        dlg.selected_idx = pos;
                    } else if !preset.name.trim().is_empty() {
                        presets.push(preset.clone());
                        dlg.selected_idx = presets.len() - 1;
                    }
                }
                if presets.len() > 1 && ui.button(t("common.remove")).clicked() {
                    presets.remove(dlg.selected_idx);
                    dlg.selected_idx = dlg.selected_idx.min(presets.len().saturating_sub(1));
                    *preset = presets[dlg.selected_idx].clone();
                }
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(t("modals.text_tools.name"));
                ui.add_sized([220.0, 20.0], egui::TextEdit::singleline(&mut preset.name));
            });
            ui.label(RichText::new(t("modals.text_tools.row_pattern")).small());
            ui.add_sized(
                [ui.available_width().max(200.0), 22.0],
                egui::TextEdit::singleline(&mut preset.row_pattern),
            );
            ui.columns(2, |cols| {
                cols[0].label(RichText::new(t("modals.text_tools.header")).small());
                cols[0].add_sized(
                    [cols[0].available_width().max(100.0), 46.0],
                    egui::TextEdit::multiline(&mut preset.header),
                );
                cols[1].label(RichText::new(t("modals.text_tools.footer")).small());
                cols[1].add_sized(
                    [cols[1].available_width().max(100.0), 46.0],
                    egui::TextEdit::multiline(&mut preset.footer),
                );
            });

            ui.separator();
            ui.label(RichText::new(t("modals.text_tools.preview")).strong());
            let preview_res = format_tracks_with_preset(preset, &dlg.tracks);
            let copy_text_opt = match &preview_res {
                Ok(text) => {
                    let mut ro = text.as_str();
                    egui::ScrollArea::vertical()
                        .id_salt("text_tools_preview")
                        .max_height(155.0)
                        .show_kassette(ui, |ui| {
                            ui.add_sized(
                                [ui.available_width().max(180.0), 145.0],
                                egui::TextEdit::multiline(&mut ro).code_editor(),
                            );
                        });
                    Some(text.clone())
                }
                Err(err) => {
                    ui.colored_label(tokens.danger, err);
                    None
                }
            };

            ui.add_space(6.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(egui::Button::new(t("common.close")).min_size(Vec2::new(72.0, 24.0)))
                    .clicked()
                {
                    close_clicked = true;
                }
                if let Some(txt) = copy_text_opt
                    && ui
                        .add(
                            egui::Button::new(t("modals.text_tools.copy_close"))
                                .min_size(Vec2::new(110.0, 24.0)),
                        )
                        .clicked()
                {
                    ctx.copy_text(txt);
                    close_clicked = true;
                }
            });
        },
    );
    dlg.open = open && !close_clicked;
}

