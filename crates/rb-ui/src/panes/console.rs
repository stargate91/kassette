use crate::RustbarApp;
use eframe::egui;
use egui::RichText;
use tracing::warn;

pub(crate) fn show_console(app: &mut RustbarApp, ui: &mut egui::Ui) {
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
    });
    ui.separator();
    egui::ScrollArea::vertical()
        .stick_to_bottom(true)
        .show(ui, |ui| {
            for line in &app.console_log {
                ui.label(RichText::new(line).monospace().small());
            }
        });
}

