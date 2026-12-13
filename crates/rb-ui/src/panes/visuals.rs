use crate::RustbarApp;
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{Color32, Pos2, Rect, RichText, Sense, Vec2};
use tracing::warn;

pub(crate) fn show_artwork(app: &mut RustbarApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        let lbl = if app.artwork_follow_selection {
            "Follow: Selection"
        } else {
            "Follow: Playing"
        };
        if ui
            .small_button(lbl)
            .on_hover_text("Toggle whether artwork follows selected track or playing track")
            .clicked()
        {
            app.artwork_follow_selection = !app.artwork_follow_selection;
        }
    });

    let selected_tid = app
        .primary_row
        .and_then(|r| app.visible_track_ids.get(r).copied());
    let target_tid = if app.artwork_follow_selection {
        selected_tid.or(app.playing_track_id)
    } else {
        app.playing_track_id.or(selected_tid)
    };
    let tex_id = target_tid.and_then(|tid| {
        app.get_track(tid).and_then(|t| {
            app.artwork_cache
                .borrow_mut()
                .get_or_request_full(tid, &t.path)
        })
    });

    if let Some(tid) = tex_id {
        let avail = ui.available_size();
        let side = avail.x.min(avail.y).max(32.0);
        ui.centered_and_justified(|ui| {
            ui.add(
                egui::Image::new((tid, Vec2::splat(side)))
                    .corner_radius(6.0),
            );
        });
    } else {
        ui.centered_and_justified(|ui| {
            ui.label(RichText::new("No Cover Art").weak());
        });
    }
}

pub(crate) fn show_spectrum(app: &RustbarApp, tokens: ThemeTokens, ui: &mut egui::Ui) {
    let bands = app.audio.metrics.spectrum();
    let avail = ui.available_size();
    let (rect, _) = ui.allocate_exact_size(avail.max(Vec2::new(80.0, 60.0)), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, tokens.bg_canvas);

    for frac in [0.25_f32, 0.5, 0.75] {
        let y = rect.bottom() - 4.0 - (rect.height() - 8.0) * frac;
        painter.hline(
            rect.left() + 4.0..=rect.right() - 4.0,
            y,
            egui::Stroke::new(1.0, tokens.border_subtle),
        );
    }

    let n = bands.len();
    let gap = 2.0;
    let bar_w = ((rect.width() - gap * (n as f32 + 1.0)) / n as f32).max(2.0);
    for (i, &val) in bands.iter().enumerate() {
        let h = (rect.height() - 8.0) * val.clamp(0.0, 1.0);
        let x = rect.left() + gap + i as f32 * (bar_w + gap);
        let bar = Rect::from_min_max(
            Pos2::new(x, rect.bottom() - 4.0 - h),
            Pos2::new(x + bar_w, rect.bottom() - 4.0),
        );
        let color = if val > 0.85 {
            tokens.danger
        } else if val > 0.55 {
            tokens.warn
        } else {
            tokens.accent
        };
        painter.rect_filled(bar, 1.5, color);
    }
    let _ = Color32::TRANSPARENT;
}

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

