use crate::KassetteApp;
use crate::icons::{IconKind, icon_button, primary_play_button};
use crate::theme::ThemeTokens;
use crate::widgets::{draw_waveform_seekbar, mute_button};
use crate::window_chrome::handle_window_resize_edges;
use eframe::egui;
use egui::{Color32, PointerButton, Pos2, Rect, RichText, Sense, Stroke, Vec2, ViewportCommand};
use rb_core::{PlaybackState, Track, TrackId, format_duration_ms};
use std::sync::Arc;
use std::time::Instant;

/// Owns Mini-Deck mode flags, reel animation state, and normal-window geometry restore data.
#[derive(Default)]
pub(crate) struct MiniDeckState {
    pub(crate) active: bool,
    pub(crate) normal_window_size: Option<Vec2>,
    pub(crate) normal_window_pos: Option<Pos2>,
    pub(crate) startup_window_clamped: bool,
    pub(crate) reel_angle: f32,
    pub(crate) last_frame: Option<Instant>,
}

#[derive(Clone)]
struct MiniDeckTrackMeta {
    track_id: TrackId,
    rev: u64,
    title: String,
    artist: String,
}

fn cached_mini_deck_meta(app: &KassetteApp, ui: &egui::Ui, t: &Track) -> Arc<MiniDeckTrackMeta> {
    let cache_id = egui::Id::unique("mini_deck_track_meta");
    let rev = app.catalog.metadata_rev();
    if let Some(hit) = ui.ctx().data(|d| {
        d.get_temp::<Arc<MiniDeckTrackMeta>>(cache_id)
            .filter(|m| m.track_id == t.id && m.rev == rev)
    }) {
        return hit;
    }
    let meta = Arc::new(MiniDeckTrackMeta {
        track_id: t.id,
        rev,
        title: rb_titlefmt::resolve_field("title", t).text,
        artist: rb_titlefmt::resolve_field("artist", t).text,
    });
    ui.ctx().data_mut(|d| d.insert_temp(cache_id, Arc::clone(&meta)));
    meta
}

pub(crate) fn compute_restored_window_rect(
    saved_size: Option<Vec2>,
    saved_pos: Option<Pos2>,
    cur_outer_pos: Option<Pos2>,
    monitor_size: Option<Vec2>,
) -> (Vec2, Option<Pos2>) {
    let mut size = saved_size.unwrap_or(Vec2::new(1200.0, 760.0));
    if let Some(mon) = monitor_size {
        size.x = size.x.clamp(640.0, (mon.x - 16.0).max(640.0));
        size.y = size.y.clamp(420.0, (mon.y - 48.0).max(420.0));
    } else {
        size.x = size.x.max(640.0);
        size.y = size.y.max(420.0);
    }

    let mut target_pos = saved_pos.or(cur_outer_pos);
    if let (Some(pos), Some(mon)) = (target_pos.as_mut(), monitor_size) {
        if pos.x >= 0.0 {
            pos.x = pos.x.clamp(0.0, (mon.x - size.x).max(0.0));
        }
        if pos.y >= 0.0 {
            pos.y = pos.y.clamp(0.0, (mon.y - size.y - 40.0).max(0.0));
        }
    }
    (size, target_pos)
}

pub(crate) fn toggle_mini_mode(app: &mut KassetteApp, ctx: &egui::Context) {
    if !app.mini_deck.active {
        let (inner_size, outer_pos) = ctx.input(|i| {
            (
                i.viewport().inner_rect.map(|r| r.size()),
                i.viewport().outer_rect.map(|r| r.min),
            )
        });
        app.mini_deck.normal_window_size = inner_size;
        app.mini_deck.normal_window_pos = outer_pos;
        app.mini_deck.active = true;
        let scale = app.theme.font_scale.max(1.0);
        ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
        ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(Vec2::new(
            (390.0 * scale).round(),
            (142.0 * scale).round(),
        )));
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(Vec2::new(
            (420.0 * scale).round(),
            (152.0 * scale).round(),
        )));
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
    } else {
        app.mini_deck.active = false;
        let (cur_outer, mon_size) =
            ctx.input(|i| (i.viewport().outer_rect.map(|r| r.min), i.viewport().monitor_size));
        let (restore_size, restore_pos) = compute_restored_window_rect(
            app.mini_deck.normal_window_size,
            app.mini_deck.normal_window_pos,
            cur_outer,
            mon_size,
        );
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(egui::WindowLevel::Normal));
        ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(Vec2::new(640.0, 420.0)));
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(restore_size));
        if let Some(pos) = restore_pos {
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos));
        }
    }
}

pub(crate) fn draw_mini_deck(
    app: &mut KassetteApp,
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    tokens: &ThemeTokens,
) {
    let border_col = Color32::from_rgba_unmultiplied(
        tokens.accent.r(),
        tokens.accent.g(),
        tokens.accent.b(),
        95,
    );
    handle_window_resize_edges(ctx, border_col);

    let st = app.audio.metrics.state();
    let now = Instant::now();
    if let Some(prev) = app.mini_deck.last_frame {
        let dt = (now - prev).as_secs_f32().min(0.1);
        if st == PlaybackState::Playing {
            let rate_mult = if app.seeking_ms.is_some() { 5.5 } else { 1.8 };
            app.mini_deck.reel_angle =
                (app.mini_deck.reel_angle + dt * rate_mult) % std::f32::consts::TAU;
        }
    }
    app.mini_deck.last_frame = Some(now);

    egui::CentralPanel::default()
        .frame(
            egui::Frame::new()
                .fill(tokens.bg_canvas)
                .inner_margin(egui::Margin::symmetric(10, 8)),
        )
        .show(ui, |ui| {
            // Compact drag titlebar + Expand + Close
            ui.horizontal(|ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new("KASSETTE")
                            .small()
                            .strong()
                            .color(tokens.accent),
                    )
                    .selectable(false),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_button(
                        ui,
                        IconKind::Close,
                        Vec2::splat(18.0),
                        "Close",
                        false,
                        tokens.danger,
                    )
                    .clicked()
                    {
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                    if ui
                        .small_button("Full")
                        .on_hover_text("Return to Full Workspace")
                        .clicked()
                    {
                        toggle_mini_mode(app, ctx);
                    }
                    let drag_w = ui.available_width().max(16.0);
                    let (_, drag_resp) =
                        ui.allocate_exact_size(Vec2::new(drag_w, 18.0), Sense::click_and_drag());
                    if drag_resp.drag_started_by(PointerButton::Primary) {
                        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                    }
                });
            });

            ui.add_space(4.0);

            ui.horizontal(|ui| {
                // Animated Cassette Deck Window
                draw_cassette_deck_graphic(app, ui, tokens);

                ui.add_space(6.0);

                // Track Info, Seekbar & Transport
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    if let Some(tid) = app.playback.playing_track_id
                        && let Some(t) = app.get_track(tid)
                    {
                        let meta = cached_mini_deck_meta(app, ui, t);
                        ui.add(
                            egui::Label::new(
                                RichText::new(meta.title.as_str())
                                    .strong()
                                    .color(tokens.text_primary),
                            )
                            .truncate(),
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(meta.artist.as_str())
                                    .small()
                                    .color(tokens.text_muted),
                            )
                            .truncate(),
                        );
                    } else {
                        ui.label(RichText::new("No Tape Loaded").strong().color(tokens.text_primary));
                        ui.label(RichText::new("Ready").small().color(tokens.text_muted));
                    }

                    // Waveform Seekbar + Time
                    let dur_ms = app.audio.metrics.duration_ms().max(1);
                    let live_ms = app.audio.metrics.position_ms().min(dur_ms);
                    let pos_ms = app.seeking_ms.unwrap_or(live_ms);
                    let peaks = app
                        .playback
                        .playing_track_id
                        .and_then(|tid| app.caches.waveform.get(&tid))
                        .map(Vec::as_slice);
                    let ts_budget =
                        (ui.text_style_height(&egui::TextStyle::Monospace) * 7.8).max(82.0);
                    let seek_w = (ui.available_width() - ts_budget).max(60.0);
                    let seek_res = ui
                        .horizontal(|ui| {
                            let res =
                                draw_waveform_seekbar(ui, seek_w, pos_ms, dur_ms, peaks, tokens);
                            ui.label(
                                RichText::new(format!(
                                    "{}/{}",
                                    format_duration_ms(pos_ms),
                                    format_duration_ms(dur_ms)
                                ))
                                .monospace()
                                .size(10.0)
                                .color(tokens.text_muted),
                            );
                            res
                        })
                        .inner;
                    if let Some((new_ms, committed)) = seek_res {
                        app.handle_seekbar_interaction(new_ms, committed);
                    }

                    // Compact Transport + Volume
                    ui.horizontal(|ui| {
                        if icon_button(
                            ui,
                            IconKind::Prev,
                            Vec2::splat(22.0),
                            "Previous",
                            false,
                            tokens.accent,
                        )
                        .clicked()
                        {
                            app.play_prev();
                        }
                        if primary_play_button(
                            ui,
                            st == PlaybackState::Playing,
                            tokens.accent,
                            "Play / Pause (Space)",
                        )
                        .clicked()
                        {
                            app.toggle_play_pause();
                        }
                        if icon_button(
                            ui,
                            IconKind::Next,
                            Vec2::splat(22.0),
                            "Next",
                            false,
                            tokens.accent,
                        )
                        .clicked()
                        {
                            app.play_next();
                        }
                        if icon_button(
                            ui,
                            IconKind::Stop,
                            Vec2::splat(22.0),
                            "Stop",
                            false,
                            tokens.accent,
                        )
                        .clicked()
                        {
                            app.stop_playback();
                        }

                        ui.add_space(4.0);
                        if mute_button(ui, app.playback.muted, app.playback.volume, tokens).clicked() {
                            app.toggle_mute();
                        }
                        let mut vol = app.playback.volume;
                        let vol_w = ui.available_width().clamp(36.0, 64.0);
                        if ui
                            .add_sized([vol_w, 16.0], egui::Slider::new(&mut vol, 0.0..=1.0).show_value(false))
                            .changed()
                        {
                            app.apply_volume_change(vol);
                        }
                    });
                });
            });
        });
}

fn draw_cassette_deck_graphic(app: &KassetteApp, ui: &mut egui::Ui, tokens: &ThemeTokens) {
    let size = Vec2::new(118.0, 78.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter_at(rect);

    // Cassette outer shell
    p.rect_filled(rect, 7.0, tokens.bg_elevated);
    p.rect_stroke(
        rect,
        7.0,
        Stroke::new(1.2, tokens.border_subtle),
        egui::StrokeKind::Inside,
    );

    // Label strip (tinted with playing album art thumb or accent)
    let label_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 8.0, rect.top() + 8.0),
        Pos2::new(rect.right() - 8.0, rect.bottom() - 20.0),
    );
    let thumb_id = app.playback.playing_track_id.and_then(|tid| {
        app.get_track(tid).and_then(|t| {
            app.artwork_cache
                .borrow_mut()
                .get_or_request_thumb_for_track(t)
                .map(|(id, _)| id)
        })
    });
    if let Some(tid) = thumb_id {
        ui.put(
            label_rect,
            egui::Image::new((tid, label_rect.size())).corner_radius(4.0),
        );
        // Dark smoked tape window overlay
        let op = ui.painter_at(label_rect);
        op.rect_filled(
            label_rect,
            4.0,
            Color32::from_rgba_unmultiplied(12, 14, 18, 155),
        );
    } else {
        p.rect_filled(label_rect, 4.0, tokens.bg_surface);
        p.rect_filled(
            Rect::from_min_max(
                label_rect.min,
                Pos2::new(label_rect.right(), label_rect.top() + 7.0),
            ),
            2.0,
            tokens.accent,
        );
    }

    // Center tape window cutout + two spinning reels
    let fg_painter = ui.painter_at(rect);
    let win = Rect::from_center_size(label_rect.center() + Vec2::new(0.0, 3.0), Vec2::new(72.0, 26.0));
    fg_painter.rect_filled(win, 11.0, tokens.bg_canvas);
    fg_painter.rect_stroke(
        win,
        11.0,
        Stroke::new(1.0, tokens.border_subtle),
        egui::StrokeKind::Inside,
    );

    for dx in [-18.0_f32, 18.0_f32] {
        let center = win.center() + Vec2::new(dx, 0.0);
        // Tape pack ring
        fg_painter.circle_stroke(center, 10.5, Stroke::new(2.5, tokens.text_muted.gamma_multiply(0.45)));
        // Reel hub
        fg_painter.circle_filled(center, 6.2, tokens.bg_elevated);
        fg_painter.circle_stroke(center, 6.2, Stroke::new(1.1, tokens.accent));
        // 3 spinning teeth
        for k in 0..3 {
            let ang = app.mini_deck.reel_angle + (k as f32) * (std::f32::consts::TAU / 3.0);
            let dir = Vec2::new(ang.cos(), ang.sin());
            fg_painter.line_segment(
                [center + dir * 1.8, center + dir * 5.6],
                Stroke::new(1.5, tokens.accent),
            );
        }
    }

    // Bottom trapezoidal bridge
    let bridge = Rect::from_min_max(
        Pos2::new(rect.left() + 20.0, rect.bottom() - 14.0),
        Pos2::new(rect.right() - 20.0, rect.bottom() - 2.0),
    );
    fg_painter.rect_filled(bridge, 2.0, tokens.bg_canvas);
    fg_painter.circle_filled(Pos2::new(bridge.left() + 10.0, bridge.center().y), 2.2, tokens.text_muted);
    fg_painter.circle_filled(Pos2::new(bridge.right() - 10.0, bridge.center().y), 2.2, tokens.text_muted);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restored_window_rect_clamps_bottom_right_overflow_onto_monitor() {
        let (size, pos) = compute_restored_window_rect(
            Some(Vec2::new(1200.0, 760.0)),
            None,
            Some(Pos2::new(1450.0, 880.0)),
            Some(Vec2::new(1920.0, 1080.0)),
        );
        assert_eq!(size, Vec2::new(1200.0, 760.0));
        let p = pos.unwrap();
        assert!(p.x <= 720.0 && p.x >= 0.0);
        assert!(p.y <= 280.0 && p.y >= 0.0);
    }

    #[test]
    fn restored_window_rect_prefers_saved_position_and_shrinks_oversized_window() {
        let (size, pos) = compute_restored_window_rect(
            Some(Vec2::new(1400.0, 1100.0)),
            Some(Pos2::new(120.0, 80.0)),
            Some(Pos2::new(1450.0, 880.0)),
            Some(Vec2::new(1280.0, 720.0)),
        );
        assert_eq!(size, Vec2::new(1264.0, 672.0));
        assert_eq!(pos, Some(Pos2::new(16.0, 8.0)));
    }
}

