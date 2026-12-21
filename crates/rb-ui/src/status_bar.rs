use crate::RustbarApp;
use crate::icons::{IconKind, paint_icon};
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::RichText;
use rb_core::format_duration_ms;

pub(crate) fn draw_status_bar(app: &mut RustbarApp, ui: &mut egui::Ui, tokens: &ThemeTokens) {
    let accent = tokens.accent;

    egui::Panel::bottom("status_bar")
        .frame(
            egui::Frame::new()
                .fill(tokens.bg_canvas)
                .stroke(egui::Stroke::new(1.0, tokens.border_subtle))
                .inner_margin(egui::Margin::symmetric(10, 3)),
        )
        .show(ui, |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let sel_count = app.selected_rows.len();
                let sel_summary = if sel_count > 0 {
                    format!(
                        "Selected: {} ({})",
                        sel_count,
                        format_duration_ms(app.selected_total_duration_ms())
                    )
                } else {
                    "Selected: 0".into()
                };
                let sp = app.audio.metrics.signal_path();
                let (sp_label, sp_color) = if sp.source_sample_rate == 0 {
                    (format!("Out: {} Hz", sp.output_sample_rate), tokens.text_muted)
                } else if sp.is_bit_perfect {
                    (format!("Bit-Perfect {} Hz", sp.output_sample_rate), tokens.success)
                } else if sp.resampling_active {
                    (
                        format!("{} -> {} Hz", sp.source_sample_rate, sp.output_sample_rate),
                        accent,
                    )
                } else {
                    (format!("{} Hz (DSP)", sp.output_sample_rate), accent)
                };
                let sp_resp = ui
                    .horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;
                        let btn_resp = ui.add(
                            egui::Button::new(RichText::new(sp_label).small().color(sp_color))
                                .frame(false),
                        );
                        if sp.source_sample_rate > 0 {
                            let (dot_r, _) = ui.allocate_exact_size(
                                egui::vec2(8.0, 12.0),
                                egui::Sense::hover(),
                            );
                            paint_icon(ui.painter(), dot_r, IconKind::Dot, sp_color);
                        }
                        btn_resp
                    })
                    .inner;
                if sp_resp
                    .on_hover_text("Inspect active audio signal path")
                    .clicked()
                {
                    app.signal_path_open = !app.signal_path_open;
                }
                ui.separator();
                ui.label(
                    RichText::new(format!(
                        "Visible: {} | {}",
                        app.visible_track_ids.len(),
                        sel_summary,
                    ))
                    .small()
                    .color(tokens.text_muted),
                );
                if app.active_bg_jobs > 0 {
                    ui.separator();
                    let job_label = if let Some((done, total)) = app.converter_progress {
                        format!("Converting {done}/{total}...")
                    } else {
                        format!("Working ({})...", app.active_bg_jobs)
                    };
                    ui.label(RichText::new(job_label).small());
                    ui.spinner();
                }
                if !app.playback.queue.is_empty() {
                    ui.separator();
                    ui.label(
                        RichText::new(format!("Queue: {}", app.playback.queue.len()))
                            .small()
                            .color(accent),
                    );
                }
                if app.playback.stop_after_current {
                    ui.separator();
                    ui.label(
                        RichText::new("Stop After Current")
                            .small()
                            .color(tokens.warn),
                    );
                }
                if app.portable_mode {
                    ui.separator();
                    ui.label(RichText::new("Portable").small().color(tokens.text_muted));
                }

                // Fill remaining left space so status text truncates cleanly before colliding
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let status_text = if let Some(tid) = app.playback.playing_track_id
                        && let Some(t) = app.get_track(tid)
                    {
                        app.status_pattern.evaluate(t)
                    } else {
                        "Ready.".into()
                    };
                    let status_resp = ui
                        .add(
                            egui::Label::new(
                                RichText::new(status_text).small().color(tokens.text_muted),
                            )
                            .truncate()
                            .sense(egui::Sense::click()),
                        )
                        .on_hover_text("Double-click to jump to playing track");
                    if status_resp.double_clicked()
                        && let Some(row) = app.playback.playing_row_idx
                    {
                        app.primary_row = Some(row);
                        app.selected_rows.clear();
                        app.selected_rows.insert(row);
                        app.scroll_to_row = Some(row);
                    }
                });
            });
        });
}

