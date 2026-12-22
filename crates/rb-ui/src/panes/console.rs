use crate::KassetteApp;
use crate::panes::{PaneKind, PendingAction, pane_close_button, pane_count_in_tree};
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::RichText;
use tracing::warn;

pub(crate) fn show_console(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    let show_close = pane_count_in_tree(&app.tree) > 1;
    ui.horizontal(|ui| {
        if ui.small_button("Open Log Folder").clicked() {
            let log_dir = app
                .db_path
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."))
                .join("logs");
            if let Err(e) = std::fs::create_dir_all(&log_dir) {
                warn!("Failed to create log folder {}: {e}", log_dir.display());
                app.log(format!("Failed to create log folder: {e}"));
            } else {
                #[cfg(target_os = "windows")]
                let res = std::process::Command::new("explorer").arg(&log_dir).spawn();
                #[cfg(target_os = "macos")]
                let res = std::process::Command::new("open").arg(&log_dir).spawn();
                #[cfg(all(unix, not(target_os = "macos")))]
                let res = std::process::Command::new("xdg-open").arg(&log_dir).spawn();

                if let Err(e) = res {
                    warn!("Failed to open log folder {}: {e}", log_dir.display());
                    app.log(format!("Failed to open log folder: {e}"));
                }
            }
        }
        if ui.small_button("Clear").clicked() {
            app.console_log.clear();
        }
        if show_close {
            pane_close_button(ui, action, tokens, PaneKind::Console);
        }
    });
    ui.separator();
    let row_h = ui.text_style_height(&egui::TextStyle::Small).max(16.0);
    let len = app.console_log.len();
    egui::ScrollArea::vertical()
        .id_salt("console_log_scroll")
        .stick_to_bottom(true)
        .auto_shrink([false, false])
        .show_rows(ui, row_h, len, |ui, row_range| {
            for idx in row_range {
                if let Some(line) = app.console_log.get(idx) {
                    ui.add(egui::Label::new(RichText::new(line).monospace().small()).truncate());
                }
            }
        });
}

