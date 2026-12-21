use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{Color32, CursorIcon, PointerButton, Pos2, Rect, ResizeDirection, Sense, Stroke, Vec2, ViewportCommand};
use rb_audio::{DspKind, OutputMode, SignalPathSnapshot};
use rb_core::Track;

/// Interactive Waveform Seekbar: returns `Some((target_ms, committed))` when clicked/dragged.
pub(crate) fn draw_waveform_seekbar(
    ui: &mut egui::Ui,
    width: f32,
    pos_ms: u64,
    dur_ms: u64,
    peaks: Option<&[f32]>,
    tokens: &ThemeTokens,
) -> Option<(u64, bool)> {
    let desired = Vec2::new(width, 20.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click_and_drag());
    let painter = ui.painter_at(rect);

    let bg = tokens.bg_canvas;
    let inactive = if tokens.is_dark {
        Color32::from_gray(78)
    } else {
        Color32::from_gray(165)
    };
    painter.rect_filled(rect, 4.0, bg);
    let frac = (pos_ms as f32 / dur_ms.max(1) as f32).clamp(0.0, 1.0);
    let play_x = rect.left() + rect.width() * frac;
    let accent = tokens.accent;

    if let Some(peaks) = peaks
        && !peaks.is_empty()
    {
        let n = peaks.len();
        let step_x = rect.width() / n as f32;
        let mid_y = rect.center().y;
        let max_half = (rect.height() * 0.5) - 2.0;
        let stroke_w = step_x.max(1.0);
        let mut shapes = Vec::with_capacity(n);
        for (i, &p) in peaks.iter().enumerate() {
            let x = rect.left() + (i as f32 + 0.5) * step_x;
            let h = (p.clamp(0.05, 1.0) * max_half).max(1.0);
            let color = if x <= play_x { accent } else { inactive };
            shapes.push(egui::Shape::line_segment(
                [Pos2::new(x, mid_y - h), Pos2::new(x, mid_y + h)],
                Stroke::new(stroke_w, color),
            ));
        }
        painter.add(egui::Shape::Vec(shapes));
    } else {
        let track_r = Rect::from_min_max(
            Pos2::new(rect.left() + 2.0, rect.center().y - 2.0),
            Pos2::new(rect.right() - 2.0, rect.center().y + 2.0),
        );
        painter.rect_filled(track_r, 2.0, inactive.gamma_multiply(0.55));
        let filled = Rect::from_min_max(
            track_r.min,
            Pos2::new(play_x.clamp(track_r.left(), track_r.right()), track_r.bottom()),
        );
        painter.rect_filled(filled, 2.0, accent);
    }

    let playhead_col = if tokens.is_dark { Color32::WHITE } else { Color32::from_gray(30) };
    painter.vline(
        play_x,
        rect.top()..=rect.bottom(),
        Stroke::new(1.5, playhead_col),
    );

    if (resp.hovered() || resp.dragged())
        && let Some(pointer) = ui.ctx().input(|i| i.pointer.hover_pos())
        && rect.expand(4.0).contains(pointer)
    {
        let t = ((pointer.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
        let hover_ms = (t as f64 * dur_ms as f64) as u64;
        let label = rb_core::format_duration_ms(hover_ms);
        let tip_painter = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::unique("waveform_time_tip"),
        ));
        let galley = tip_painter.layout_no_wrap(
            label,
            egui::FontId::monospace(11.0),
            tokens.text_primary,
        );
        let pill = Rect::from_center_size(
            Pos2::new(pointer.x.clamp(rect.left() + 24.0, rect.right() - 24.0), rect.top() - 12.0),
            galley.size() + Vec2::new(10.0, 4.0),
        );
        tip_painter.rect_filled(pill, 4.0, tokens.bg_elevated);
        tip_painter.rect_stroke(
            pill,
            4.0,
            Stroke::new(1.0, tokens.border_subtle),
            egui::StrokeKind::Inside,
        );
        tip_painter.galley(
            pill.center() - galley.size() * 0.5,
            galley,
            tokens.text_primary,
        );
    }

    if (resp.dragged() || resp.clicked())
        && let Some(pointer) = resp.interact_pointer_pos()
    {
        let t = ((pointer.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
        let target_ms = (t as f64 * dur_ms as f64) as u64;
        return Some((target_ms, !resp.dragged() || resp.drag_stopped()));
    }
    if resp.drag_stopped() {
        return Some((pos_ms, true));
    }
    None
}

pub(crate) fn draw_peak_meter(
    ui: &mut egui::Ui,
    left: f32,
    right: f32,
    tokens: &ThemeTokens,
) {
    let desired = Vec2::new(56.0, 16.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 3.0, tokens.bg_canvas);

    let half_h = (rect.height() - 3.0) * 0.5;
    for (idx, level) in [left, right].into_iter().enumerate() {
        let clamped = level.clamp(0.0, 1.0);
        let y = rect.top() + 1.0 + idx as f32 * (half_h + 1.0);
        let bar = Rect::from_min_max(
            Pos2::new(rect.left() + 1.0, y),
            Pos2::new(
                rect.left() + 1.0 + (rect.width() - 2.0) * clamped,
                y + half_h,
            ),
        );
        let color = if clamped > 0.92 {
            tokens.danger
        } else if clamped > 0.7 {
            tokens.warn
        } else {
            tokens.accent
        };
        painter.rect_filled(bar, 1.0, color);
    }
}

/// Paints a 1px border around undecorated windows and handles 8-direction OS edge resizing.
pub(crate) fn handle_window_resize_edges(ctx: &egui::Context, border_color: Color32) {
    let is_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    if is_maximized {
        return;
    }

    let rect = ctx.content_rect();
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("custom_window_border"),
    ));
    painter.rect_stroke(
        rect,
        0.0,
        Stroke::new(1.0, border_color),
        egui::StrokeKind::Inside,
    );

    let (hover_pos, primary_pressed) = ctx.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed()));
    let Some(pos) = hover_pos else {
        return;
    };

    const EDGE: f32 = 5.0;
    const TOP_BUTTON_GUARD_W: f32 = 180.0;
    let on_top_buttons = pos.x > rect.right() - TOP_BUTTON_GUARD_W && pos.y > rect.top() + 2.0;

    let left = pos.x <= rect.left() + EDGE;
    let right = pos.x >= rect.right() - EDGE;
    let top = !on_top_buttons && pos.y <= rect.top() + 3.0;
    let bottom = pos.y >= rect.bottom() - EDGE;

    let resize = match (left, right, top, bottom) {
        (true, _, true, _) => Some((ResizeDirection::NorthWest, CursorIcon::ResizeNwSe)),
        (_, true, true, _) => Some((ResizeDirection::NorthEast, CursorIcon::ResizeNeSw)),
        (true, _, _, true) => Some((ResizeDirection::SouthWest, CursorIcon::ResizeNeSw)),
        (_, true, _, true) => Some((ResizeDirection::SouthEast, CursorIcon::ResizeNwSe)),
        (true, _, false, false) => Some((ResizeDirection::West, CursorIcon::ResizeHorizontal)),
        (_, true, false, false) => Some((ResizeDirection::East, CursorIcon::ResizeHorizontal)),
        (false, false, true, _) => Some((ResizeDirection::North, CursorIcon::ResizeVertical)),
        (false, false, _, true) => Some((ResizeDirection::South, CursorIcon::ResizeVertical)),
        _ => None,
    };

    if let Some((dir, icon)) = resize {
        ctx.set_cursor_icon(icon);
        if primary_pressed {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
        }
    }
}

/// Compact vector cassette emblem drawn next to the app name inside the custom titlebar.
pub(crate) fn draw_brand_badge(ui: &mut egui::Ui, accent: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(20.0, 14.0), Sense::hover());
    let painter = ui.painter_at(rect);
    let ink = Color32::from_gray(20);
    painter.rect_filled(rect, 2.5, accent);
    let win = Rect::from_min_max(
        Pos2::new(rect.left() + 2.5, rect.top() + 2.5),
        Pos2::new(rect.right() - 2.5, rect.top() + 8.5),
    );
    painter.rect_filled(win, 1.0, ink);
    let reel_y = win.center().y;
    painter.circle_filled(Pos2::new(rect.left() + 6.0, reel_y), 1.6, accent);
    painter.circle_filled(Pos2::new(rect.right() - 6.0, reel_y), 1.6, accent);
    let bridge = Rect::from_min_max(
        Pos2::new(rect.left() + 4.5, rect.bottom() - 3.0),
        Pos2::new(rect.right() - 4.5, rect.bottom() - 1.0),
    );
    painter.rect_filled(bridge, 0.5, ink);
}

/// Interactive center drag strip + double-click maximize toggle for the custom titlebar.
pub(crate) fn draw_titlebar_drag_strip(ui: &mut egui::Ui, title: &str) {
    let avail = ui.available_size();
    if avail.x <= 8.0 {
        return;
    }
    let desired = Vec2::new(avail.x, 22.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click_and_drag());

    if !title.is_empty() {
        let painter = ui.painter_at(rect);
        let text_color = ui.visuals().weak_text_color();
        let font_id = egui::FontId::proportional(11.5);
        let galley = painter.layout(
            title.to_string(),
            font_id,
            text_color,
            (rect.width() - 16.0).max(20.0),
        );
        let text_pos = Pos2::new(
            (rect.center().x - galley.size().x * 0.5).max(rect.left() + 6.0),
            rect.center().y - galley.size().y * 0.5,
        );
        painter.galley(text_pos, galley, text_color);
    }

    if resp.double_clicked() {
        let is_max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        ui.ctx()
            .send_viewport_cmd(ViewportCommand::Maximized(!is_max));
    } else if resp.drag_started_by(PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
}

/// Vector-drawn Minimize / Maximize / Close buttons laid out right-to-left inside the titlebar.
pub(crate) fn draw_window_controls(ui: &mut egui::Ui) {
    let is_maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
    let btn_size = Vec2::new(30.0, 22.0);
    let icon_color = ui.visuals().text_color();
    let hover_bg = ui.visuals().widgets.hovered.bg_fill;

    let (close_rect, close_resp) = ui.allocate_exact_size(btn_size, Sense::click());
    let close_hovered = close_resp.hovered();
    if close_hovered {
        ui.painter()
            .rect_filled(close_rect, 3.0, Color32::from_rgb(212, 42, 52));
    }
    let cx = close_rect.center();
    let d = 4.2;
    let x_color = if close_hovered { Color32::WHITE } else { icon_color };
    let stroke = Stroke::new(1.3, x_color);
    let p = ui.painter();
    p.line_segment([cx + Vec2::new(-d, -d), cx + Vec2::new(d, d)], stroke);
    p.line_segment([cx + Vec2::new(-d, d), cx + Vec2::new(d, -d)], stroke);
    if close_resp.on_hover_text("Close").clicked() {
        ui.ctx().send_viewport_cmd(ViewportCommand::Close);
    }

    let (max_rect, max_resp) = ui.allocate_exact_size(btn_size, Sense::click());
    if max_resp.hovered() {
        ui.painter().rect_filled(max_rect, 3.0, hover_bg);
    }
    let mc = max_rect.center();
    let box_stroke = Stroke::new(1.2, icon_color);
    if is_maximized {
        let front = Rect::from_center_size(mc + Vec2::new(-1.2, 1.2), Vec2::splat(7.2));
        let back = Rect::from_center_size(mc + Vec2::new(1.4, -1.4), Vec2::splat(7.2));
        ui.painter().line_segment(
            [Pos2::new(back.left() + 1.5, back.top()), back.right_top()],
            box_stroke,
        );
        ui.painter()
            .line_segment([back.right_top(), Pos2::new(back.right(), back.bottom() - 1.5)], box_stroke);
        ui.painter()
            .rect_stroke(front, 0.5, box_stroke, egui::StrokeKind::Inside);
    } else {
        let sq = Rect::from_center_size(mc, Vec2::splat(8.5));
        ui.painter()
            .rect_stroke(sq, 0.5, box_stroke, egui::StrokeKind::Inside);
    }
    let max_tip = if is_maximized { "Restore" } else { "Maximize" };
    if max_resp.on_hover_text(max_tip).clicked() {
        ui.ctx()
            .send_viewport_cmd(ViewportCommand::Maximized(!is_maximized));
    }

    let (min_rect, min_resp) = ui.allocate_exact_size(btn_size, Sense::click());
    if min_resp.hovered() {
        ui.painter().rect_filled(min_rect, 3.0, hover_bg);
    }
    let min_c = min_resp.rect.center();
    ui.painter().line_segment(
        [
            Pos2::new(min_c.x - 4.5, min_c.y + 2.5),
            Pos2::new(min_c.x + 4.5, min_c.y + 2.5),
        ],
        Stroke::new(1.3, icon_color),
    );
    if min_resp.on_hover_text("Minimize").clicked() {
        ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
    }
}

/// Speaker / Mute toggle icon button.
pub(crate) fn mute_button(ui: &mut egui::Ui, muted: bool, volume: f32) -> egui::Response {
    let size = Vec2::new(22.0, 20.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, 4.0, ui.visuals().widgets.hovered.bg_fill);
    }
    let c = rect.center();
    let fg = if muted || volume <= 0.001 {
        Color32::from_rgb(220, 90, 90)
    } else {
        ui.visuals().text_color()
    };
    let p = ui.painter();
    p.rect_filled(
        Rect::from_center_size(c + Vec2::new(-4.5, 0.0), Vec2::new(3.0, 4.8)),
        0.5,
        fg,
    );
    p.add(egui::Shape::convex_polygon(
        vec![
            c + Vec2::new(-3.2, -2.4),
            c + Vec2::new(0.8, -5.2),
            c + Vec2::new(0.8, 5.2),
            c + Vec2::new(-3.2, 2.4),
        ],
        fg,
        Stroke::NONE,
    ));
    if muted || volume <= 0.001 {
        let s = Stroke::new(1.5, fg);
        p.line_segment([c + Vec2::new(2.2, -2.8), c + Vec2::new(6.8, 2.8)], s);
        p.line_segment([c + Vec2::new(2.2, 2.8), c + Vec2::new(6.8, -2.8)], s);
    } else {
        let s = Stroke::new(1.3, fg);
        p.line_segment([c + Vec2::new(2.8, -2.5), c + Vec2::new(3.8, 0.0)], s);
        p.line_segment([c + Vec2::new(3.8, 0.0), c + Vec2::new(2.8, 2.5)], s);
        if volume > 0.45 {
            p.line_segment([c + Vec2::new(5.2, -4.2), c + Vec2::new(6.6, 0.0)], s);
            p.line_segment([c + Vec2::new(6.6, 0.0), c + Vec2::new(5.2, 4.2)], s);
        }
    }
    resp.on_hover_text(if muted { "Unmute (M)" } else { "Mute (M)" })
}

/// Compact vector clear ("x") button for filter inputs.
pub(crate) fn clear_icon_button(ui: &mut egui::Ui, tooltip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(20.0, 20.0), Sense::click());
    let visuals = ui.style().interact(&resp);
    ui.painter().rect_filled(rect, 4.0, visuals.bg_fill);
    let c = rect.center();
    let d = 3.5;
    let s = Stroke::new(1.3, visuals.text_color());
    ui.painter().line_segment([c + Vec2::new(-d, -d), c + Vec2::new(d, d)], s);
    ui.painter().line_segment([c + Vec2::new(-d, d), c + Vec2::new(d, -d)], s);
    resp.on_hover_text(tooltip)
}

/// Interactive 5-star rating selector; returns `Some(new_rating)` on click.
pub(crate) fn draw_rating_stars(ui: &mut egui::Ui, current: Option<u8>) -> Option<Option<u8>> {
    let mut updated = None;
    let cur = current.unwrap_or(0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for star in 1..=5_u8 {
            let filled = star <= cur;
            let glyph = if filled { "★" } else { "☆" };
            let col = if filled {
                Color32::from_rgb(240, 190, 55)
            } else {
                ui.visuals().weak_text_color()
            };
            if ui
                .add(
                    egui::Button::new(egui::RichText::new(glyph).size(15.0).color(col))
                        .frame(false),
                )
                .on_hover_text(format!("Rate {star}/5"))
                .clicked()
            {
                updated = Some(if current == Some(star) { None } else { Some(star) });
            }
        }
        if current.is_some()
            && ui
                .small_button("Clear")
                .on_hover_text("Clear rating")
                .clicked()
        {
            updated = Some(None);
        }
    });
    updated
}

pub(crate) fn draw_signal_path_popover(
    ctx: &egui::Context,
    open: &mut bool,
    playing_track: Option<&Track>,
    snap: &SignalPathSnapshot,
    dsp_order: &[DspKind],
    device_name: &str,
    tokens: &ThemeTokens,
) {
    let mut is_open = *open;
    egui::Window::new("Audio Signal Path")
        .open(&mut is_open)
        .collapsible(false)
        .resizable(false)
        .default_width(360.0)
        .show(ctx, |ui| {
            let (badge_txt, badge_col) = if snap.source_sample_rate == 0 {
                ("Stopped", tokens.text_muted)
            } else if snap.is_bit_perfect {
                ("● Bit-Perfect", Color32::from_rgb(76, 195, 118))
            } else {
                ("● High-Precision 32-bit Float", tokens.accent)
            };
            ui.label(egui::RichText::new(badge_txt).strong().color(badge_col));
            ui.separator();

            let step_row = |ui: &mut egui::Ui, label: &str, detail: String, active: bool, col: Color32| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(if active { "●" } else { "○" }).color(col));
                    ui.strong(format!("{label}:"));
                    ui.label(egui::RichText::new(detail).color(if active {
                        tokens.text_primary
                    } else {
                        tokens.text_muted
                    }));
                });
            };

            if let Some(t) = playing_track {
                let codec = if t.audio.codec.trim().is_empty() {
                    "PCM".to_string()
                } else {
                    t.audio.codec.to_ascii_uppercase()
                };
                let bit_str = snap
                    .source_bit_depth
                    .map(|b| format!("{b}-bit"))
                    .unwrap_or_else(|| "Float".into());
                step_row(
                    ui,
                    "Source",
                    format!("{codec} · {} Hz · {bit_str}", snap.source_sample_rate),
                    true,
                    tokens.accent,
                );
            } else {
                step_row(ui, "Source", "No active stream".into(), false, tokens.text_muted);
            }

            let rg_db = 20.0 * snap.replay_gain_linear.max(1e-6).log10();
            let rg_active = (snap.replay_gain_linear - 1.0).abs() > 1e-4;
            step_row(
                ui,
                "ReplayGain",
                if rg_active {
                    format!("{rg_db:+.2} dB")
                } else {
                    "Bypassed (0.00 dB)".into()
                },
                rg_active,
                if rg_active { tokens.warn } else { tokens.text_muted },
            );

            let active_dsps: Vec<&'static str> = dsp_order
                .iter()
                .filter(|k| {
                    let bit = match k {
                        DspKind::Crossfeed => 0,
                        DspKind::Equalizer => 1,
                        DspKind::ParametricEq => 2,
                        DspKind::SkipSilence => 3,
                        DspKind::Downmix => 4,
                        DspKind::Limiter => 5,
                    };
                    (snap.active_dsp_mask & (1 << bit)) != 0
                })
                .map(|k| k.label())
                .collect();
            step_row(
                ui,
                "DSP Rack",
                if active_dsps.is_empty() {
                    "All Bypassed".into()
                } else {
                    active_dsps.join(" → ")
                },
                !active_dsps.is_empty(),
                if active_dsps.is_empty() {
                    tokens.text_muted
                } else {
                    tokens.warn
                },
            );

            step_row(
                ui,
                "Resampler",
                if snap.resampling_active {
                    format!(
                        "Rubato FFT ({} Hz → {} Hz)",
                        snap.source_sample_rate, snap.output_sample_rate
                    )
                } else {
                    format!("Native / Bypassed ({} Hz)", snap.output_sample_rate)
                },
                snap.resampling_active,
                if snap.resampling_active {
                    tokens.warn
                } else {
                    Color32::from_rgb(76, 195, 118)
                },
            );

            let vol_pct = (snap.volume * 100.0).round();
            let vol_unity = (snap.volume - 1.0).abs() < 1e-4;
            step_row(
                ui,
                "Volume",
                if vol_unity {
                    "Unity Gain (100%)".into()
                } else {
                    format!("{vol_pct:.0}%")
                },
                !vol_unity,
                if vol_unity {
                    Color32::from_rgb(76, 195, 118)
                } else {
                    tokens.accent
                },
            );

            let mode_str = match snap.output_mode {
                OutputMode::WasapiExclusive => "WASAPI Exclusive",
                OutputMode::Shared => "OS Shared Mixer",
            };
            step_row(
                ui,
                "Output",
                format!(
                    "{device_name} ({mode_str}) · {} Hz · {} ch",
                    snap.output_sample_rate, snap.output_channels
                ),
                true,
                if snap.is_bit_perfect {
                    Color32::from_rgb(76, 195, 118)
                } else {
                    tokens.accent
                },
            );
            step_row(
                ui,
                "Buffer Health",
                if snap.underruns == 0 {
                    "800 ms ringbuffer · 0 underruns".into()
                } else {
                    format!("{} buffer underrun(s) detected", snap.underruns)
                },
                snap.underruns > 0,
                if snap.underruns == 0 {
                    Color32::from_rgb(76, 195, 118)
                } else {
                    tokens.warn
                },
            );
        });
    *open = is_open;
}
