use crate::KassetteApp;
use crate::panes::{self, active_visualizer_panes};
use crate::theme::{ThemeTokens, WorkspaceBackdropMode};
use crate::window_chrome::compute_restored_window_rect;
use eframe::egui;
use egui::RichText;
use std::time::Duration;

impl KassetteApp {
    pub(crate) fn clamp_startup_window(&mut self, ctx: &egui::Context) {
        if self.mini_deck.startup_window_clamped || self.mini_deck.active {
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
            self.mini_deck.startup_window_clamped = true;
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

    pub(crate) fn sync_spectrum_and_reactive_glow(
        &mut self,
        is_playing: bool,
        effective_accent: [u8; 3],
    ) -> (bool, bool, bool, f32, egui::Color32) {
        let reactive_active = self.appearance.theme.audio_reactive_glow
            || (self.appearance.theme.audio_reactive_backdrop
                && self.appearance.theme.background_mode != WorkspaceBackdropMode::None);
        let (has_spec, has_vu) = if !self.window_hidden && !self.mini_deck.active {
            active_visualizer_panes(&self.tree)
        } else {
            (false, false)
        };
        let needs_spectrum =
            !self.window_hidden && (has_spec || (!self.mini_deck.active && reactive_active));
        let needs_scope = !self.window_hidden
            && !self.mini_deck.active
            && has_vu
            && self.visualizers.vu_meter_style == crate::visualizers::VuMeterStyle::DigitalAndScope;
        self.audio.metrics.set_spectrum_active(needs_spectrum);
        self.audio.metrics.set_scope_active(needs_scope);

        self.visualizers.sync_spectrum(
            &self.audio.metrics,
            is_playing,
            needs_spectrum,
            self.mini_deck.active,
        );

        let bass_glow = if self.appearance.theme.audio_reactive_glow {
            self.visualizers.spectrum_visual.bass_energy
        } else {
            0.0
        };
        let bass_backdrop = if self.appearance.theme.audio_reactive_backdrop {
            self.visualizers.spectrum_visual.bass_energy
        } else {
            0.0
        };

        let boost = bass_glow * 0.25;
        let mix = |c: u8| {
            ((c as f32) + (255.0 - c as f32) * boost)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        let alpha = (75.0 + bass_glow * 155.0).round().clamp(75.0, 230.0) as u8;
        let border_col = egui::Color32::from_rgba_unmultiplied(
            mix(effective_accent[0]),
            mix(effective_accent[1]),
            mix(effective_accent[2]),
            alpha,
        );

        (has_spec, has_vu, reactive_active, bass_backdrop, border_col)
    }

    pub(crate) fn draw_dnd_tooltip_overlay(&self, ctx: &egui::Context, tokens: &ThemeTokens) {
        if let Some(payload) = egui::DragAndDrop::payload::<panes::DragTracksPayload>(ctx)
            && let Some(pos) = ctx.pointer_latest_pos()
        {
            egui::Area::new(egui::Id::unique("kassette_dnd_preview"))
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
                                let reason = if self.playlist.sort_col.is_some() {
                                    "Sorted by column - click header again to clear sort"
                                } else if self.playlist.group_by_album {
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

    pub(crate) fn schedule_frame_repaint(
        &self,
        ctx: &egui::Context,
        is_playing: bool,
        has_spec: bool,
        has_vu: bool,
        reactive_active: bool,
    ) {
        if self.window_hidden {
            return;
        }
        let high_fps_active = has_spec
            || has_vu
            || reactive_active
            || self.seeking_ms.is_some()
            || self.visualizers.spectrum_visual.bass_energy > 0.002;
        if (is_playing && high_fps_active)
            || (!is_playing && self.visualizers.spectrum_visual.bass_energy > 0.002)
        {
            ctx.request_repaint();
        } else if is_playing {
            ctx.request_repaint_after(Duration::from_millis(50));
        } else if self.scanning
            || self.active_bg_jobs > 0
            || self.services.lastfm_status.auth_in_progress
        {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }

    pub(crate) fn set_always_on_top(&mut self, ctx: &egui::Context, on_top: bool) {
        self.always_on_top = on_top;
        let effective = on_top || self.mini_deck.active;
        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(if effective {
            egui::WindowLevel::AlwaysOnTop
        } else {
            egui::WindowLevel::Normal
        }));
    }
}

