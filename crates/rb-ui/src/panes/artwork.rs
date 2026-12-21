use crate::RustbarApp;
use crate::icons::{IconKind, icon_button, paint_icon, primary_play_button};
use crate::theme::ThemeTokens;
use crate::widgets::draw_waveform_seekbar;
use eframe::egui;
use egui::{Color32, Pos2, Rect, RichText, Sense, Stroke, Vec2, ViewportCommand};
use rb_core::{PlaybackState, TrackId, format_duration_ms};

pub(crate) fn fit_size_preserving_aspect(bounds: Vec2, native: Vec2) -> Vec2 {
    let bw = bounds.x.max(1.0);
    let bh = bounds.y.max(1.0);
    if native.x <= 0.0 || native.y <= 0.0 {
        let side = bw.min(bh);
        return Vec2::splat(side);
    }
    let scale = (bw / native.x).min(bh / native.y);
    Vec2::new((native.x * scale).max(1.0), (native.y * scale).max(1.0))
}

fn resolve_artwork_target_tid(app: &RustbarApp) -> Option<TrackId> {
    let selected_tid = app
        .primary_row
        .and_then(|r| app.visible_track_ids.get(r).copied())
        .or(app.selected_library_track_id);
    if app.artwork_follow_selection {
        selected_tid.or(app.playback.playing_track_id)
    } else {
        app.playback.playing_track_id.or(selected_tid)
    }
}

pub(crate) fn show_artwork(app: &mut RustbarApp, tokens: ThemeTokens, ui: &mut egui::Ui) {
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
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .small_button("Fullscreen")
                .on_hover_text("Expand cover art (or double-click image)")
                .clicked()
            {
                app.artwork_fullscreen = true;
            }
        });
    });

    let target_tid = resolve_artwork_target_tid(app);
    let avail = ui.available_size();
    let prefer_full = app.artwork_fullscreen || avail.x.max(avail.y) > 170.0;
    let tex_info = target_tid.and_then(|tid| {
        app.get_track(tid).and_then(|t| {
            let mut cache = app.artwork_cache.borrow_mut();
            if prefer_full {
                cache
                    .get_or_request_full_with_size(tid, &t.path)
                    .or_else(|| {
                        cache
                            .get_or_request_thumb_for_track(t)
                            .map(|(id, _)| (id, Vec2::splat(144.0)))
                    })
            } else {
                cache
                    .get_or_request_thumb_for_track(t)
                    .map(|(id, _)| (id, Vec2::splat(144.0)))
            }
        })
    });

    if let Some((tid, native_size)) = tex_info {
        let is_showing_playing = target_tid.is_some() && target_tid == app.playback.playing_track_id;
        let bass_aura = if app.theme.audio_reactive_glow && is_showing_playing {
            app.spectrum_visual.bass_energy
        } else {
            0.0
        };
        let pad = if bass_aura > 0.005 { 10.0 } else { 0.0 };
        let bounds = Vec2::new((avail.x - pad).max(32.0), (avail.y - pad).max(32.0));
        let img_size = fit_size_preserving_aspect(bounds, native_size);
        let resp = ui
            .centered_and_justified(|ui| {
                ui.add(
                    egui::Image::new((tid, img_size))
                        .corner_radius(6.0)
                        .sense(Sense::click()),
                )
            })
            .inner
            .on_hover_text("Double-click for fullscreen");
        if resp.double_clicked() {
            app.artwork_fullscreen = true;
        }
        if bass_aura > 0.005 {
            let p = ui.painter();
            let r = resp.rect;
            p.rect_stroke(
                r.expand(2.5 + bass_aura * 3.5),
                8.0,
                Stroke::new(3.0, tokens.accent.gamma_multiply(0.14 + 0.24 * bass_aura)),
                egui::StrokeKind::Outside,
            );
            p.rect_stroke(
                r.expand(0.5),
                6.5,
                Stroke::new(1.5, tokens.accent.gamma_multiply(0.32 + 0.48 * bass_aura)),
                egui::StrokeKind::Outside,
            );
        }
    } else {
        let resp = ui
            .centered_and_justified(|ui| {
                ui.add(
                    egui::Label::new(RichText::new("No Cover Art").weak()).sense(Sense::click()),
                )
            })
            .inner;
        if resp.double_clicked() {
            app.artwork_fullscreen = true;
        }
    }
}

pub(crate) fn show_artwork_fullscreen(
    app: &mut RustbarApp,
    ctx: &egui::Context,
    tokens: &ThemeTokens,
) {
    if !app.artwork_fullscreen {
        return;
    }

    let screen = ctx.content_rect();
    let target_tid = resolve_artwork_target_tid(app);
    let tex_info = target_tid.and_then(|tid| {
        app.get_track(tid).and_then(|t| {
            let mut cache = app.artwork_cache.borrow_mut();
            cache
                .get_or_request_full_with_size(tid, &t.path)
                .or_else(|| {
                    cache
                        .get_or_request_thumb_for_track(t)
                        .map(|(id, _)| (id, Vec2::splat(144.0)))
                })
        })
    });

    let mut request_close = false;
    let is_playing = app.audio.metrics.state() == PlaybackState::Playing;
    let bass_aura = if app.theme.audio_reactive_glow && is_playing {
        app.spectrum_visual.bass_energy
    } else {
        0.0
    };

    egui::Area::new(egui::Id::unique("kassette_artwork_fullscreen"))
        .fixed_pos(screen.min)
        .constrain(false)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            let (bg_rect, bg_resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            let bg_col = Color32::from_rgba_unmultiplied(
                tokens.bg_canvas.r(),
                tokens.bg_canvas.g(),
                tokens.bg_canvas.b(),
                242,
            );
            ui.painter().rect_filled(bg_rect, 0.0, bg_col);
            if bg_resp.double_clicked() {
                request_close = true;
            }

            // Top bar controls (OS Fullscreen toggle + Close)
            let top_bar_rect = Rect::from_min_max(
                Pos2::new(bg_rect.left() + 18.0, bg_rect.top() + 14.0),
                Pos2::new(bg_rect.right() - 18.0, bg_rect.top() + 46.0),
            );
            let mut top_ui = ui.new_child(egui::UiBuilder::new().max_rect(top_bar_rect));
            top_ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_button(
                    ui,
                    IconKind::Close,
                    Vec2::splat(26.0),
                    "Exit Fullscreen (Esc / Double-click)",
                    false,
                    tokens.danger,
                )
                .clicked()
                {
                    request_close = true;
                }
                let os_lbl = if app.artwork_fullscreen_os {
                    "Exit OS Fullscreen"
                } else {
                    "OS Fullscreen"
                };
                if ui
                    .selectable_label(app.artwork_fullscreen_os, os_lbl)
                    .on_hover_text("Toggle monitor-wide OS fullscreen")
                    .clicked()
                {
                    app.artwork_fullscreen_os = !app.artwork_fullscreen_os;
                    ctx.send_viewport_cmd(ViewportCommand::Fullscreen(app.artwork_fullscreen_os));
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new("Double-click or press Esc to exit")
                            .small()
                            .color(tokens.text_muted),
                    );
                });
            });

            // Center artwork frame
            let hud_reserve = 112.0;
            let art_area = Rect::from_min_max(
                Pos2::new(bg_rect.left() + 36.0, bg_rect.top() + 56.0),
                Pos2::new(
                    bg_rect.right() - 36.0,
                    (bg_rect.bottom() - hud_reserve - 16.0).max(bg_rect.top() + 160.0),
                ),
            );
            let mut art_ui = ui.new_child(egui::UiBuilder::new().max_rect(art_area));
            if let Some((tex_id, native_size)) = tex_info {
                let fitted = fit_size_preserving_aspect(art_area.size(), native_size);
                let img_resp = art_ui
                    .centered_and_justified(|ui| {
                        ui.add(
                            egui::Image::new((tex_id, fitted))
                                .corner_radius(10.0)
                                .sense(Sense::click()),
                        )
                    })
                    .inner;
                if img_resp.double_clicked() {
                    request_close = true;
                }
                let r = img_resp.rect;
                let p = ui.painter();
                if bass_aura > 0.005 {
                    p.rect_stroke(
                        r.expand(4.0 + bass_aura * 5.0),
                        13.0,
                        Stroke::new(3.5, tokens.accent.gamma_multiply(0.18 + 0.30 * bass_aura)),
                        egui::StrokeKind::Outside,
                    );
                }
                p.rect_stroke(
                    r,
                    10.0,
                    Stroke::new(1.0, tokens.border_subtle),
                    egui::StrokeKind::Outside,
                );
            } else {
                let placeholder_side = art_area.width().min(art_area.height()).clamp(120.0, 320.0);
                let p_rect = Rect::from_center_size(art_area.center(), Vec2::splat(placeholder_side));
                let p_resp = ui.interact(
                    p_rect,
                    egui::Id::unique("fullscreen_art_placeholder"),
                    Sense::click(),
                );
                let p = ui.painter_at(p_rect);
                p.rect_filled(p_rect, 12.0, tokens.bg_elevated);
                p.rect_stroke(
                    p_rect,
                    12.0,
                    Stroke::new(1.0, tokens.border_subtle),
                    egui::StrokeKind::Inside,
                );
                paint_icon(&p, p_rect.shrink(placeholder_side * 0.28), IconKind::Disc, tokens.text_muted);
                if p_resp.double_clicked() {
                    request_close = true;
                }
            }

            // Bottom Now Playing & Transport HUD
            let hud_w = 560.0_f32.min((bg_rect.width() - 32.0).max(260.0));
            let hud_rect = Rect::from_center_size(
                Pos2::new(bg_rect.center().x, bg_rect.bottom() - hud_reserve * 0.5 - 8.0),
                Vec2::new(hud_w, hud_reserve - 8.0),
            );
            let mut hud_ui = ui.new_child(egui::UiBuilder::new().max_rect(hud_rect));
            let dock_meta = target_tid.and_then(|tid| crate::player_bar::cached_dock_meta(app, tid));
            egui::Frame::new()
                .fill(tokens.bg_surface.gamma_multiply(0.92))
                .stroke(Stroke::new(1.0, tokens.border_subtle))
                .corner_radius(10.0)
                .inner_margin(egui::Margin::symmetric(16, 10))
                .show(&mut hud_ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        if let Some(ref meta) = dock_meta {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(meta.title.as_str())
                                        .size(15.0)
                                        .strong()
                                        .color(tokens.text_primary),
                                )
                                .truncate(),
                            );
                            if !meta.sub.is_empty() {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(meta.sub.as_str())
                                            .small()
                                            .color(tokens.text_muted),
                                    )
                                    .truncate(),
                                );
                            }
                        } else {
                            ui.label(
                                RichText::new("Nothing playing")
                                    .strong()
                                    .color(tokens.text_muted),
                            );
                        }

                        ui.horizontal(|ui| {
                            let spacing_x = ui.spacing().item_spacing.x;
                            let btns_w = 26.0 + 34.0 + 26.0 + spacing_x * 2.0;
                            let pad_x = ((ui.available_width() - btns_w) * 0.5).max(0.0);
                            if pad_x > 0.0 {
                                ui.add_space(pad_x);
                            }
                            if icon_button(
                                ui,
                                IconKind::Prev,
                                Vec2::splat(26.0),
                                "Previous Track",
                                false,
                                tokens.accent,
                            )
                            .clicked()
                            {
                                app.play_prev();
                            }
                            if primary_play_button(
                                ui,
                                is_playing,
                                tokens.accent,
                                if is_playing { "Pause (Space)" } else { "Play (Space)" },
                            )
                            .clicked()
                            {
                                app.toggle_play_pause();
                            }
                            if icon_button(
                                ui,
                                IconKind::Next,
                                Vec2::splat(26.0),
                                "Next Track",
                                false,
                                tokens.accent,
                            )
                            .clicked()
                            {
                                app.play_next();
                            }
                        });

                        ui.horizontal(|ui| {
                            let dur_ms = app.audio.metrics.duration_ms().max(1);
                            let live_ms = app.audio.metrics.position_ms().min(dur_ms);
                            let pos_ms = app.seeking_ms.unwrap_or(live_ms);
                            ui.label(
                                RichText::new(format_duration_ms(pos_ms))
                                    .monospace()
                                    .size(11.0)
                                    .color(tokens.text_muted),
                            );
                            let ts_budget =
                                (ui.text_style_height(&egui::TextStyle::Monospace) * 7.8).max(94.0);
                            let seek_w = (ui.available_width() - ts_budget * 0.55).max(80.0);
                            let peaks = app
                                .playback
                                .playing_track_id
                                .and_then(|tid| app.waveform_cache.get(&tid))
                                .map(Vec::as_slice);
                            if let Some((new_ms, committed)) =
                                draw_waveform_seekbar(ui, seek_w, pos_ms, dur_ms, peaks, tokens)
                            {
                                app.handle_seekbar_interaction(new_ms, committed);
                            }
                            ui.label(
                                RichText::new(format_duration_ms(dur_ms))
                                    .monospace()
                                    .size(11.0)
                                    .color(tokens.text_muted),
                            );
                        });
                    });
                });
        });

    if request_close {
        app.close_artwork_fullscreen(ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_size_preserving_aspect_scales_without_distortion() {
        let wide = fit_size_preserving_aspect(Vec2::new(400.0, 400.0), Vec2::new(1920.0, 1080.0));
        assert!((wide.x - 400.0).abs() < 1e-3);
        assert!((wide.y - 225.0).abs() < 1e-3);

        let tall = fit_size_preserving_aspect(Vec2::new(800.0, 400.0), Vec2::new(600.0, 1200.0));
        assert!((tall.x - 200.0).abs() < 1e-3);
        assert!((tall.y - 400.0).abs() < 1e-3);

        let sq = fit_size_preserving_aspect(Vec2::new(500.0, 300.0), Vec2::new(1000.0, 1000.0));
        assert!((sq.x - 300.0).abs() < 1e-3);
        assert!((sq.y - 300.0).abs() < 1e-3);
    }
}
