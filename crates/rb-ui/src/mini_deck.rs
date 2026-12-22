use crate::KassetteApp;
use crate::color_utils::mix_color;
use crate::icons::{IconKind, icon_button, primary_play_button};
use crate::theme::ThemeTokens;
use crate::widgets::{draw_peak_meter, draw_timed_waveform_seekbar, mute_button};
use crate::window_chrome::handle_window_resize_edges;
use eframe::egui;
use egui::{Color32, PointerButton, Pos2, Rect, RichText, Sense, Stroke, Vec2, ViewportCommand};
use rb_core::{PlaybackOrder, PlaybackState, Track, TrackId};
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
            (430.0 * scale).round(),
            (142.0 * scale).round(),
        )));
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(Vec2::new(
            (484.0 * scale).round(),
            (148.0 * scale).round(),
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

    let mut expand_to_full = false;
    let active_track = app
        .playback
        .playing_track_id
        .and_then(|tid| app.get_track(tid).cloned());

    // Integrated compact header strip matching main workspace chrome.
    egui::Panel::top("mini_deck_titlebar")
        .exact_size(27.0)
        .frame(
            egui::Frame::new()
                .fill(tokens.bg_header)
                .inner_margin(egui::Margin::symmetric(10, 4))
                .stroke(Stroke::new(1.0, tokens.border_subtle)),
        )
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (pill, _) = ui.allocate_exact_size(Vec2::new(3.0, 12.0), Sense::hover());
                ui.painter().rect_filled(pill, 1.5, tokens.accent);
                ui.add(
                    egui::Label::new(
                        RichText::new("KASSETTE")
                            .size(10.5)
                            .strong()
                            .color(tokens.text_primary),
                    )
                    .selectable(false),
                );
                egui::Frame::new()
                    .fill(tokens.accent_soft)
                    .corner_radius(3.0)
                    .inner_margin(egui::Margin::symmetric(4, 1))
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new("DECK")
                                    .monospace()
                                    .size(9.0)
                                    .strong()
                                    .color(tokens.accent),
                            )
                            .selectable(false),
                        );
                    });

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
                        .on_hover_text("Return to Full Workspace (or double-click titlebar)")
                        .clicked()
                    {
                        expand_to_full = true;
                    }
                    if let Some(ref trk) = active_track
                        && !trk.audio.codec.is_empty()
                    {
                        let sp = app.audio.metrics.signal_path();
                        let rate_hz = if sp.output_sample_rate > 0 {
                            sp.output_sample_rate
                        } else {
                            trk.audio.sample_rate
                        };
                        let chip = format!(
                            "{} {:.1}k",
                            trk.audio.codec,
                            rate_hz as f32 / 1000.0
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(chip)
                                    .monospace()
                                    .size(9.5)
                                    .color(tokens.text_muted),
                            )
                            .selectable(false),
                        );
                    }
                    let drag_w = ui.available_width().max(16.0);
                    let (_, drag_resp) =
                        ui.allocate_exact_size(Vec2::new(drag_w, 18.0), Sense::click_and_drag());
                    if drag_resp.drag_started_by(PointerButton::Primary) {
                        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                    }
                    if drag_resp.double_clicked() {
                        expand_to_full = true;
                    }
                });
            });
        });

    egui::CentralPanel::default()
        .frame(
            egui::Frame::new()
                .fill(tokens.bg_canvas)
                .inner_margin(egui::Margin::symmetric(12, 10)),
        )
        .show(ui, |ui| {
            let body_avail = ui.available_size();
            let deck_h = body_avail.y.clamp(86.0, 108.0);
            let cassette_w = (deck_h * 1.38).clamp(118.0, 146.0);
            let gap = 12.0_f32;
            let right_w = (body_avail.x - cassette_w - gap).max(180.0);

            let (body_rect, _) = ui.allocate_exact_size(
                Vec2::new(body_avail.x.max(cassette_w + gap + 180.0), deck_h),
                Sense::hover(),
            );
            let cassette_rect = Rect::from_min_size(
                Pos2::new(
                    body_rect.left(),
                    body_rect.top() + (body_rect.height() - deck_h) * 0.5,
                ),
                Vec2::new(cassette_w, deck_h),
            );
            let right_rect = Rect::from_min_size(
                Pos2::new(cassette_rect.right() + gap, cassette_rect.top()),
                Vec2::new(right_w, deck_h),
            );

            // Left Zone: Tactile Cassette Deck Window
            let mut cas_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(cassette_rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            cas_ui.set_clip_rect(cassette_rect);
            draw_cassette_deck_graphic(app, &mut cas_ui, tokens, cassette_rect.size());

            // Right Zone: Track Info / Symmetrical Seekbar / Balanced Transport & Audio
            let mut right_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(right_rect)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            right_ui.set_clip_rect(right_rect);
            right_ui.spacing_mut().item_spacing.y = 0.0;

            // Row 1: Track Title & Artist
            let info_h = 33.0_f32;
            right_ui.allocate_ui_with_layout(
                Vec2::new(right_w, info_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    if let Some(ref t) = active_track {
                        let meta = cached_mini_deck_meta(app, ui, t);
                        ui.add(
                            egui::Label::new(
                                RichText::new(meta.title.as_str())
                                    .size(13.5)
                                    .strong()
                                    .color(tokens.text_primary),
                            )
                            .truncate(),
                        );
                        let artist_line = if meta.artist.is_empty() {
                            "Unknown Artist"
                        } else {
                            meta.artist.as_str()
                        };
                        ui.add(
                            egui::Label::new(
                                RichText::new(artist_line)
                                    .small()
                                    .color(tokens.text_muted),
                            )
                            .truncate(),
                        );
                    } else {
                        ui.add(
                            egui::Label::new(
                                RichText::new("No Tape Loaded")
                                    .size(13.5)
                                    .strong()
                                    .color(tokens.text_primary),
                            )
                            .truncate(),
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new("Select a track in Kassette")
                                    .small()
                                    .color(tokens.text_muted),
                            )
                            .truncate(),
                        );
                    }
                },
            );

            let seek_h = 20.0_f32;
            let transport_h = 30.0_f32;
            let slack = (deck_h - info_h - seek_h - transport_h).max(4.0);
            let gap_above_seek = (slack * 0.42).round();
            let gap_below_seek = (slack - gap_above_seek).max(2.0);

            right_ui.add_space(gap_above_seek);

            // Row 2: Symmetrical Timed Waveform Seekbar
            let dur_ms = app.audio.metrics.duration_ms().max(1);
            let live_ms = app.audio.metrics.position_ms().min(dur_ms);
            let pos_ms = app.seeking_ms.unwrap_or(live_ms);
            let peaks = app
                .playback
                .playing_track_id
                .and_then(|tid| app.caches.waveform.get(&tid))
                .map(Vec::as_slice);
            if let Some((new_ms, committed)) =
                draw_timed_waveform_seekbar(&mut right_ui, right_w, pos_ms, dur_ms, peaks, tokens)
            {
                app.handle_seekbar_interaction(new_ms, committed);
            }

            right_ui.add_space(gap_below_seek);

            // Row 3: Left-aligned Transport + Right-aligned Audio Controls
            let (ctrl_rect, _) = right_ui
                .allocate_exact_size(Vec2::new(right_w, transport_h), Sense::hover());

            let mut tr_ui = right_ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(ctrl_rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            tr_ui.set_clip_rect(ctrl_rect);
            tr_ui.spacing_mut().item_spacing.x = 3.0;

            let is_shuffle = matches!(
                app.playback.order,
                PlaybackOrder::Random
                    | PlaybackOrder::ShuffleTracks
                    | PlaybackOrder::ShuffleAlbums
                    | PlaybackOrder::ShuffleFolders
            );
            let shuf_resp = icon_button(
                &mut tr_ui,
                IconKind::Shuffle,
                Vec2::splat(20.0),
                &format!("Shuffle ({})", app.playback.order.label()),
                is_shuffle,
                tokens.accent,
            );
            if shuf_resp.clicked() {
                app.playback.order = if is_shuffle {
                    PlaybackOrder::Default
                } else {
                    PlaybackOrder::ShuffleTracks
                };
                app.rebuild_shuffle_deck();
                app.queue_next_track();
            }
            shuf_resp.context_menu(|ui| {
                for ord in PlaybackOrder::ALL {
                    if ui
                        .radio_value(&mut app.playback.order, ord, ord.label())
                        .clicked()
                    {
                        app.rebuild_shuffle_deck();
                        app.queue_next_track();
                        ui.close();
                    }
                }
            });

            if icon_button(
                &mut tr_ui,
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
                &mut tr_ui,
                st == PlaybackState::Playing,
                tokens.accent,
                "Play / Pause (Space)",
            )
            .clicked()
            {
                app.toggle_play_pause();
            }
            if icon_button(
                &mut tr_ui,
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
                &mut tr_ui,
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
            let (rep_icon, rep_active) = match app.playback.order {
                PlaybackOrder::RepeatTrack => (IconKind::RepeatOne, true),
                PlaybackOrder::RepeatPlaylist => (IconKind::Repeat, true),
                _ => (IconKind::Repeat, false),
            };
            if icon_button(
                &mut tr_ui,
                rep_icon,
                Vec2::splat(20.0),
                &format!("Repeat Mode ({})", app.playback.order.label()),
                rep_active,
                tokens.accent,
            )
            .clicked()
            {
                app.playback.order = match app.playback.order {
                    PlaybackOrder::RepeatPlaylist => PlaybackOrder::RepeatTrack,
                    PlaybackOrder::RepeatTrack => PlaybackOrder::Default,
                    _ => PlaybackOrder::RepeatPlaylist,
                };
                app.rebuild_shuffle_deck();
                app.queue_next_track();
            }

            if right_w >= 312.0
                && app.lastfm.enabled
                && app.lastfm.is_connected()
                && let Some(ref trk) = active_track
            {
                let loved = app.is_track_loved(trk.id);
                if icon_button(
                    &mut tr_ui,
                    IconKind::Heart,
                    Vec2::splat(20.0),
                    if loved {
                        "Loved on Last.fm (click to unlove)"
                    } else {
                        "Love track on Last.fm"
                    },
                    loved,
                    tokens.accent,
                )
                .clicked()
                {
                    app.toggle_track_love(trk.id);
                }
            }

            let mut audio_ui = right_ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(ctrl_rect)
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
            );
            audio_ui.set_clip_rect(ctrl_rect);
            audio_ui.spacing_mut().item_spacing.x = 4.0;

            if right_w >= 295.0 {
                let (pl, pr) = app.audio.metrics.peaks();
                draw_peak_meter(&mut audio_ui, pl, pr, tokens, 34.0);
            }
            let mut vol = app.playback.volume;
            let vol_w = if right_w >= 330.0 { 62.0 } else { 48.0 };
            if audio_ui
                .add_sized(
                    [vol_w, 16.0],
                    egui::Slider::new(&mut vol, 0.0..=1.0).show_value(false),
                )
                .changed()
            {
                app.apply_volume_change(vol);
            }
            if mute_button(&mut audio_ui, app.playback.muted, app.playback.volume, tokens).clicked()
            {
                app.toggle_mute();
            }
        });

    let border_col = Color32::from_rgba_unmultiplied(
        tokens.accent.r(),
        tokens.accent.g(),
        tokens.accent.b(),
        95,
    );
    handle_window_resize_edges(ctx, border_col);

    if expand_to_full {
        toggle_mini_mode(app, ctx);
    }
}

fn draw_cassette_deck_graphic(
    app: &mut KassetteApp,
    ui: &mut egui::Ui,
    tokens: &ThemeTokens,
    size: Vec2,
) {
    let (rect, cas_resp) = ui.allocate_exact_size(size, Sense::click());
    let cas_resp = cas_resp.on_hover_text("Click to Play / Pause");
    if cas_resp.clicked() {
        app.toggle_play_pause();
    }
    let p = ui.painter_at(rect);

    let bass_glow = if app.theme.audio_reactive_glow
        && app.audio.metrics.state() == PlaybackState::Playing
    {
        app.visualizers.spectrum_visual.bass_energy
    } else {
        0.0
    };
    let shell_stroke = if bass_glow > 0.01 {
        mix_color(tokens.border_subtle, tokens.accent, bass_glow * 0.8)
    } else if cas_resp.hovered() {
        tokens.accent.gamma_multiply(0.75)
    } else {
        tokens.border_subtle
    };

    // Cassette outer shell
    p.rect_filled(rect, 7.0, tokens.bg_elevated);
    p.rect_stroke(
        rect,
        7.0,
        Stroke::new(1.1, shell_stroke),
        egui::StrokeKind::Inside,
    );

    // Label strip (tinted with playing album art thumb or accent)
    let pad_x = (size.x * 0.065).round();
    let pad_top = (size.y * 0.095).round();
    let bottom_bridge_h = (size.y * 0.22).round();
    let label_rect = Rect::from_min_max(
        Pos2::new(rect.left() + pad_x, rect.top() + pad_top),
        Pos2::new(rect.right() - pad_x, rect.bottom() - bottom_bridge_h),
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

    // Center tape window cutout + two spinning reels (proportional to cassette shell)
    let fg_painter = ui.painter_at(rect);
    let win_w = (label_rect.width() * 0.72).clamp(64.0, 94.0);
    let win_h = (label_rect.height() * 0.48).clamp(24.0, 34.0);
    let win = Rect::from_center_size(
        label_rect.center() + Vec2::new(0.0, 2.0),
        Vec2::new(win_w, win_h),
    );
    fg_painter.rect_filled(win, win_h * 0.44, tokens.bg_canvas);
    fg_painter.rect_stroke(
        win,
        win_h * 0.44,
        Stroke::new(1.0, tokens.border_subtle),
        egui::StrokeKind::Inside,
    );

    let reel_dx = win_w * 0.25;
    let ring_r = (win_h * 0.39).clamp(9.0, 13.0);
    let hub_r = (ring_r * 0.60).clamp(5.5, 7.8);
    for dx in [-reel_dx, reel_dx] {
        let center = win.center() + Vec2::new(dx, 0.0);
        // Tape pack ring
        fg_painter.circle_stroke(
            center,
            ring_r,
            Stroke::new(2.5, tokens.text_muted.gamma_multiply(0.45)),
        );
        // Reel hub
        fg_painter.circle_filled(center, hub_r, tokens.bg_elevated);
        fg_painter.circle_stroke(center, hub_r, Stroke::new(1.1, tokens.accent));
        // 3 spinning teeth
        for k in 0..3 {
            let ang = app.mini_deck.reel_angle + (k as f32) * (std::f32::consts::TAU / 3.0);
            let dir = Vec2::new(ang.cos(), ang.sin());
            fg_painter.line_segment(
                [center + dir * 1.8, center + dir * (hub_r - 0.6)],
                Stroke::new(1.5, tokens.accent),
            );
        }
    }

    // Bottom trapezoidal bridge
    let bridge_inset = (size.x * 0.17).round();
    let bridge = Rect::from_min_max(
        Pos2::new(rect.left() + bridge_inset, rect.bottom() - (bottom_bridge_h - 4.0).max(11.0)),
        Pos2::new(rect.right() - bridge_inset, rect.bottom() - 2.0),
    );
    fg_painter.rect_filled(bridge, 2.0, tokens.bg_canvas);
    fg_painter.circle_filled(
        Pos2::new(bridge.left() + 10.0, bridge.center().y),
        2.2,
        tokens.text_muted,
    );
    fg_painter.circle_filled(
        Pos2::new(bridge.right() - 10.0, bridge.center().y),
        2.2,
        tokens.text_muted,
    );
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

