use crate::SondeApp;
use crate::panes::{self, has_active_visualizer_pane};
use crate::theme::{ThemeTokens, WorkspaceBackdropMode};
use crate::window_chrome::compute_restored_window_rect;
use eframe::egui;
use egui::RichText;
use std::time::Duration;

impl SondeApp {
    pub(crate) fn clamp_startup_window(&mut self, ctx: &egui::Context) {
        if self.startup_window_clamped {
            return;
        }
        let (outer, mon, is_max) = ctx.input(|i| {
            (
                i.viewport().outer_rect,
                i.viewport().monitor_size,
                i.viewport().maximized.unwrap_or(false),
            )
        });
        if let (Some(out), Some(mon)) = (outer, mon) {
            self.startup_window_clamped = true;
            if !is_max && (out.right() > mon.x || out.bottom() > mon.y) {
                let (clamped_size, clamped_pos) =
                    compute_restored_window_rect(Some(out.size()), None, Some(out.min), Some(mon));
                if clamped_size != out.size() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(clamped_size));
                }
                if let Some(pos) = clamped_pos
                    && pos != out.min
                {
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos));
                }
            }
        }
    }

    pub(crate) fn sync_spectrum_and_reactive_backdrop(
        &mut self,
        is_playing: bool,
    ) -> (bool, bool, f32) {
        let reactive_active = self.appearance.theme.audio_reactive_backdrop
            && self.appearance.theme.background_mode != WorkspaceBackdropMode::None;
        let has_viz = !self.window_hidden && has_active_visualizer_pane(&self.tree);
        let needs_spectrum = !self.window_hidden
            && ((has_viz && self.visualizers.mode.is_spectrum()) || reactive_active);
        let needs_scope = has_viz && self.visualizers.mode.needs_scope();
        self.audio.metrics.set_spectrum_active(needs_spectrum);
        self.audio.metrics.set_scope_active(needs_scope);

        self.visualizers
            .sync_spectrum(&self.audio.metrics, is_playing, needs_spectrum);

        let bass_backdrop = if self.appearance.theme.audio_reactive_backdrop {
            self.visualizers.spectrum_visual.bass_energy
        } else {
            0.0
        };

        (has_viz, reactive_active, bass_backdrop)
    }

    pub(crate) fn draw_dnd_tooltip_overlay(&self, ctx: &egui::Context, tokens: &ThemeTokens) {
        if let Some(payload) = egui::DragAndDrop::payload::<panes::DragTracksPayload>(ctx)
            && let Some(pos) = ctx.pointer_latest_pos()
        {
            egui::Area::new(egui::Id::unique("sonde_dnd_preview"))
                .fixed_pos(pos + egui::vec2(12.0, 12.0))
                .constrain_to(ctx.content_rect().shrink(4.0))
                .interactable(false)
                .order(egui::Order::Tooltip)
                .show(ctx, |ui| {
                    egui::Frame::new()
                        .fill(tokens.bg_elevated)
                        .stroke(egui::Stroke::new(1.2, tokens.accent))
                        .corner_radius(5.0)
                        .inner_margin(egui::Margin::symmetric(8, 4))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(format!(
                                    "+ {} ({} track(s))",
                                    payload.label,
                                    payload.track_ids.len()
                                ))
                                .small()
                                .strong()
                                .color(tokens.accent),
                            );
                            if payload.source_playlist_idx == Some(self.playlist.active_idx)
                                && !self.manual_reorder_allowed()
                            {
                                let reason = if self.playlist.group_by_album {
                                    "Grouped by album - ungroup to reorder tracks"
                                } else if !self.playlist.search_query.trim().is_empty()
                                    || self.has_library_browse_filter()
                                {
                                    "Filtered view - clear filter to reorder tracks"
                                } else {
                                    "Autoplaylist cannot be manually reordered"
                                };
                                ui.label(RichText::new(reason).small().color(tokens.text_muted));
                            }
                        });
                });
        }
    }

    pub(crate) fn compute_repaint_cadence(
        window_hidden: bool,
        is_playing: bool,
        has_viz: bool,
        reactive_active: bool,
        seeking: bool,
        bass_energy: f32,
        bg_active: bool,
    ) -> Option<Duration> {
        if window_hidden {
            // Poll tray/IPC/media-keys/gapless transitions at a low cadence while hidden so
            // Show/Restore and background playback keep responding without waking GPU rendering.
            return Some(Duration::from_millis(200));
        }
        let high_fps_active = has_viz || reactive_active || seeking || bass_energy > 0.002;
        if (is_playing && high_fps_active) || (!is_playing && bass_energy > 0.002) {
            return Some(Duration::ZERO);
        }
        if is_playing {
            // Run active playback seekbar/animations at up to ~120 FPS (VSync clamps to monitor Hz).
            return Some(Duration::from_millis(8));
        }
        if bg_active {
            return Some(Duration::from_millis(80));
        }
        None
    }

    pub(crate) fn schedule_frame_repaint(
        &self,
        ctx: &egui::Context,
        is_playing: bool,
        has_viz: bool,
        reactive_active: bool,
    ) {
        let bg_active = self.scanning
            || self.active_bg_jobs > 0
            || self.services.lastfm_status.auth_in_progress
            || self.mpv.is_active();
        let mpv_high_fps = self.mpv.needs_high_fps();
        match Self::compute_repaint_cadence(
            self.window_hidden,
            is_playing,
            has_viz || mpv_high_fps,
            reactive_active,
            self.seeking_ms.is_some(),
            self.visualizers.spectrum_visual.bass_energy,
            bg_active,
        ) {
            Some(d) if d.is_zero() => ctx.request_repaint(),
            Some(d) => ctx.request_repaint_after(d),
            None => {}
        }
    }

    pub(crate) fn set_always_on_top(&mut self, ctx: &egui::Context, on_top: bool) {
        self.always_on_top = on_top;
        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(if on_top {
            egui::WindowLevel::AlwaysOnTop
        } else {
            egui::WindowLevel::Normal
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repaint_cadence_runs_high_fps_during_active_playback() {
        assert_eq!(
            SondeApp::compute_repaint_cadence(false, true, false, false, false, 0.0, false),
            Some(Duration::from_millis(8))
        );
        assert_eq!(
            SondeApp::compute_repaint_cadence(false, true, true, false, false, 0.0, false),
            Some(Duration::ZERO)
        );
        assert_eq!(
            SondeApp::compute_repaint_cadence(true, true, true, true, true, 0.5, true),
            Some(Duration::from_millis(200))
        );
        assert_eq!(
            SondeApp::compute_repaint_cadence(false, false, false, false, false, 0.0, false),
            None
        );
    }
}

