use crate::KassetteApp;
use crate::i18n::t;
use crate::panes::{PaneKind, PendingAction, pane_count_in_tree, pane_header_bar};
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
use crate::widgets::pane_pill_button;
use eframe::egui;
use egui::RichText;
use tracing::warn;

pub(crate) fn show_console(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    let close_kind = (pane_count_in_tree(&app.tree) > 1).then_some(PaneKind::Console);
    pane_header_bar(ui, action, tokens, close_kind, |ui, _action| {
        ui.strong(t("console.title"));
        if pane_pill_button(ui, t("console.open_log_folder"), false, tokens).clicked() {
            let log_dir = app
                .db
                .path
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."))
                .join("logs");
            if let Err(e) = std::fs::create_dir_all(&log_dir) {
                warn!("Failed to create log folder {}: {e}", log_dir.display());
                app.log(format!("Failed to create log folder: {e}"));
            } else if let Err(e) = crate::file_dialogs::open_dir_in_os(&log_dir) {
                warn!("Failed to open log folder {}: {e}", log_dir.display());
                app.log(format!("Failed to open log folder: {e}"));
            }
        }
        if pane_pill_button(ui, t("common.clear"), false, tokens).clicked() {
            app.console_log.clear();
        }
    });
    let row_h = ui.text_style_height(&egui::TextStyle::Small).max(16.0);
    let len = app.console_log.len();
    egui::ScrollArea::vertical()
        .id_salt("console_log_scroll")
        .stick_to_bottom(true)
        .auto_shrink([false, false])
        .show_rows_kassette(ui, row_h, len, |ui, row_range| {
            for idx in row_range {
                if let Some(line) = app.console_log.get(idx) {
                    ui.add(egui::Label::new(RichText::new(line).monospace().small()).truncate());
                }
            }
        });
}

