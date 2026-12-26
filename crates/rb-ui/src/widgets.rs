use crate::icons::{IconKind, paint_icon};
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{Color32, Pos2, Rect, Sense, Stroke, Vec2};

#[derive(Clone)]
struct DownsampledWaveform {
    sig: (usize, usize, usize, u32, u32, u32),
    bars: std::sync::Arc<Vec<f32>>,
}

fn downsample_waveform_bars(
    ui: &egui::Ui,
    peaks: &[f32],
    max_bars: usize,
) -> std::sync::Arc<Vec<f32>> {
    let num_bars = peaks.len().min(max_bars).max(1);
    let sig = (
        peaks.as_ptr() as usize,
        peaks.len(),
        num_bars,
        peaks[0].to_bits(),
        peaks[peaks.len() / 2].to_bits(),
        peaks[peaks.len() - 1].to_bits(),
    );
    let cache_id = egui::Id::unique("waveform_downsampled_cache");
    if let Some(hit) = ui.ctx().data(|d| {
        d.get_temp::<DownsampledWaveform>(cache_id)
            .filter(|c| c.sig == sig)
            .map(|c| c.bars)
    }) {
        return hit;
    }

    let bars: Vec<f32> = if peaks.len() == num_bars {
        peaks.to_vec()
    } else {
        let n = peaks.len();
        (0..num_bars)
            .map(|i| {
                let start = i * n / num_bars;
                let end = ((i + 1) * n / num_bars).max(start + 1).min(n);
                peaks[start..end]
                    .iter()
                    .copied()
                    .fold(0.0f32, f32::max)
            })
            .collect()
    };
    let arc = std::sync::Arc::new(bars);
    ui.ctx().data_mut(|d| {
        d.insert_temp(
            cache_id,
            DownsampledWaveform {
                sig,
                bars: std::sync::Arc::clone(&arc),
            },
        );
    });
    arc
}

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
        let max_bars = ((rect.width() / 2.5).floor() as usize).clamp(16, 200);
        let bars = downsample_waveform_bars(ui, peaks, max_bars);
        let step_x = rect.width() / bars.len() as f32;
        let bar_w = (step_x - 0.6).max(1.0);
        let mid_y = rect.center().y;
        let max_half = (rect.height() * 0.5) - 2.0;
        let mut mesh = egui::Mesh::default();
        for (i, &p) in bars.iter().enumerate() {
            let cx = rect.left() + (i as f32 + 0.5) * step_x;
            let h = (p.clamp(0.05, 1.0) * max_half).max(1.0);
            let color = if cx <= play_x { accent } else { inactive };
            let bar_rect = Rect::from_center_size(
                Pos2::new(cx, mid_y),
                Vec2::new(bar_w, h * 2.0),
            );
            mesh.add_colored_rect(bar_rect, color);
        }
        painter.add(egui::Shape::mesh(mesh));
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
        paint_seek_hover_tooltip(ui, rect, pointer.x, hover_ms, tokens);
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

fn paint_seek_hover_tooltip(
    ui: &egui::Ui,
    rect: Rect,
    pointer_x: f32,
    hover_ms: u64,
    tokens: &ThemeTokens,
) {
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
    let pill_size = galley.size() + Vec2::new(10.0, 4.0);
    let screen = ui.ctx().content_rect().shrink(4.0);
    let half_w = pill_size.x * 0.5;
    let min_cx = (screen.left() + half_w).min(screen.center().x);
    let max_cx = (screen.right() - half_w).max(min_cx);
    let cx = pointer_x.clamp(min_cx, max_cx);
    let above_cy = rect.top() - pill_size.y * 0.5 - 4.0;
    let below_cy = rect.bottom() + pill_size.y * 0.5 + 4.0;
    let cy = if above_cy - pill_size.y * 0.5 < screen.top() + 26.0 {
        below_cy.min(screen.bottom() - pill_size.y * 0.5)
    } else {
        above_cy.max(screen.top() + pill_size.y * 0.5)
    };
    let pill = Rect::from_center_size(Pos2::new(cx, cy), pill_size);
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

/// Renders a sleek minimal cinema seekbar `[pos] [====o----] [dur]` for fullscreen HUDs.
pub(crate) fn draw_timed_cinema_seekbar(
    ui: &mut egui::Ui,
    row_w: f32,
    pos_ms: u64,
    dur_ms: u64,
    tokens: &ThemeTokens,
) -> Option<(u64, bool)> {
    let mut result = None;
    ui.allocate_ui_with_layout(
        Vec2::new(row_w, 22.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            let ts_w = if dur_ms >= 3_600_000 { 48.0 } else { 36.0 };
            ui.allocate_ui_with_layout(
                Vec2::new(ts_w, 22.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    ui.label(
                        egui::RichText::new(rb_core::format_duration_ms(pos_ms))
                            .monospace()
                            .size(11.0)
                            .color(tokens.text_muted),
                    );
                },
            );

            let gap_x = ui.spacing().item_spacing.x;
            let bar_w = (row_w - 2.0 * (ts_w + gap_x)).max(60.0);
            let (rect, resp) =
                ui.allocate_exact_size(Vec2::new(bar_w, 18.0), egui::Sense::click_and_drag());
            let active = resp.hovered() || resp.dragged();
            let painter = ui.painter();
            let half_h = if active { 2.5 } else { 1.75 };
            let track_r = Rect::from_min_max(
                Pos2::new(rect.left() + 4.0, rect.center().y - half_h),
                Pos2::new(rect.right() - 4.0, rect.center().y + half_h),
            );
            let inactive = if tokens.is_dark {
                Color32::from_white_alpha(54)
            } else {
                Color32::from_black_alpha(48)
            };
            painter.rect_filled(track_r, half_h, inactive);

            let frac = (pos_ms as f32 / dur_ms.max(1) as f32).clamp(0.0, 1.0);
            let knob_x = track_r.left() + track_r.width() * frac;
            let filled = Rect::from_min_max(
                track_r.min,
                Pos2::new(knob_x, track_r.bottom()),
            );
            painter.rect_filled(filled, half_h, tokens.accent);

            let knob_r = if resp.dragged() {
                6.0
            } else if resp.hovered() {
                5.0
            } else {
                3.8
            };
            painter.circle_filled(
                Pos2::new(knob_x, track_r.center().y),
                knob_r,
                if tokens.is_dark { Color32::WHITE } else { tokens.accent },
            );

            if active
                && let Some(pointer) = ui.ctx().input(|i| i.pointer.hover_pos())
                && rect.expand(4.0).contains(pointer)
            {
                let t = ((pointer.x - track_r.left()) / track_r.width().max(1.0)).clamp(0.0, 1.0);
                let hover_ms = (t as f64 * dur_ms as f64) as u64;
                paint_seek_hover_tooltip(ui, rect, pointer.x, hover_ms, tokens);
            }

            if (resp.dragged() || resp.clicked())
                && let Some(pointer) = resp.interact_pointer_pos()
            {
                let t = ((pointer.x - track_r.left()) / track_r.width().max(1.0)).clamp(0.0, 1.0);
                let target_ms = (t as f64 * dur_ms as f64) as u64;
                result = Some((target_ms, !resp.dragged() || resp.drag_stopped()));
            } else if resp.drag_stopped() {
                result = Some((pos_ms, true));
            }

            ui.allocate_ui_with_layout(
                Vec2::new(ts_w, 22.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.label(
                        egui::RichText::new(rb_core::format_duration_ms(dur_ms))
                            .monospace()
                            .size(11.0)
                            .color(tokens.text_muted),
                    );
                },
            );
        },
    );
    result
}

/// Renders `[pos] [==== Waveform Seekbar ====] [dur]` symmetrically centered within `row_w`.
pub(crate) fn draw_timed_waveform_seekbar(
    ui: &mut egui::Ui,
    row_w: f32,
    pos_ms: u64,
    dur_ms: u64,
    peaks: Option<&[f32]>,
    tokens: &ThemeTokens,
) -> Option<(u64, bool)> {
    let mut result = None;
    ui.allocate_ui_with_layout(
        Vec2::new(row_w, 20.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            let ts_w = if dur_ms >= 3_600_000 { 50.0 } else { 36.0 };

            ui.allocate_ui_with_layout(
                Vec2::new(ts_w, 20.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    ui.label(
                        egui::RichText::new(rb_core::format_duration_ms(pos_ms))
                            .monospace()
                            .size(11.0)
                            .color(tokens.text_muted),
                    );
                },
            );

            let gap_x = ui.spacing().item_spacing.x;
            let seek_w = (row_w - 2.0 * (ts_w + gap_x)).max(60.0);
            result = draw_waveform_seekbar(ui, seek_w, pos_ms, dur_ms, peaks, tokens);

            ui.allocate_ui_with_layout(
                Vec2::new(ts_w, 20.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.label(
                        egui::RichText::new(rb_core::format_duration_ms(dur_ms))
                            .monospace()
                            .size(11.0)
                            .color(tokens.text_muted),
                    );
                },
            );
        },
    );
    result
}

pub(crate) fn draw_peak_meter(
    ui: &mut egui::Ui,
    left: f32,
    right: f32,
    tokens: &ThemeTokens,
    width: f32,
) {
    let desired = Vec2::new(width.max(32.0), 16.0);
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

/// Speaker / Mute toggle icon button.
pub(crate) fn mute_button(
    ui: &mut egui::Ui,
    muted: bool,
    volume: f32,
    tokens: &ThemeTokens,
) -> egui::Response {
    let size = Vec2::new(22.0, 20.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, 4.0, ui.visuals().widgets.hovered.bg_fill);
    }
    let c = rect.center();
    let fg = if muted || volume <= 0.001 {
        tokens.danger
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
    resp.on_hover_text(if muted {
        crate::i18n::t("player.unmute_tip")
    } else {
        crate::i18n::t("player.mute_tip")
    })
}

/// Compact volume slider that strictly honors `width` instead of egui's default `100 px` minimum.
pub(crate) fn volume_slider(
    ui: &mut egui::Ui,
    volume: &mut f32,
    width: f32,
    height: f32,
) -> egui::Response {
    let prev = ui.spacing().slider_width;
    ui.spacing_mut().slider_width = width;
    let resp = ui.add_sized(
        [width, height],
        egui::Slider::new(volume, 0.0..=1.0).show_value(false),
    );
    ui.spacing_mut().slider_width = prev;
    resp
}

/// Compact vector clear ("x") button for filter inputs.
pub(crate) fn clear_icon_button(ui: &mut egui::Ui, tooltip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(16.0, 16.0), Sense::click());
    let visuals = ui.style().interact(&resp);
    if resp.hovered() {
        ui.painter().rect_filled(rect, 3.0, visuals.bg_fill);
    }
    let c = rect.center();
    let d = 3.2;
    let s = Stroke::new(1.3, visuals.text_color());
    ui.painter().line_segment([c + Vec2::new(-d, -d), c + Vec2::new(d, d)], s);
    ui.painter().line_segment([c + Vec2::new(-d, d), c + Vec2::new(d, -d)], s);
    resp.on_hover_text(tooltip)
}

pub(crate) struct SearchFilterResponse {
    pub(crate) changed: bool,
    pub(crate) cleared: bool,
    pub(crate) submitted: bool,
    pub(crate) response: egui::Response,
}

/// Unified single-line search/filter input with leading search icon, focus accent border,
/// and inline clear button.
#[allow(clippy::too_many_arguments)]
pub(crate) fn search_filter_input(
    ui: &mut egui::Ui,
    id_salt: &str,
    query: &mut String,
    hint: &str,
    width: f32,
    request_focus: bool,
    clear_tooltip: &str,
    tokens: &ThemeTokens,
) -> SearchFilterResponse {
    let box_w = width.max(72.0);
    let edit_id = ui.make_persistent_id(id_salt);
    let focused = ui.memory(|m| m.has_focus(edit_id));
    let border_col = if focused {
        tokens.accent.gamma_multiply(0.85)
    } else {
        tokens.border_subtle
    };

    let mut changed = false;
    let mut cleared = false;
    let mut submitted = false;

    let frame = egui::Frame::new()
        .fill(tokens.bg_canvas)
        .stroke(Stroke::new(1.0, border_col))
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(6, 2));

    let resp = frame
        .show(ui, |ui| {
            ui.set_height(18.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let (ico_r, _) = ui.allocate_exact_size(Vec2::splat(13.0), Sense::hover());
                paint_icon(
                    ui.painter(),
                    ico_r,
                    IconKind::Search,
                    if focused { tokens.accent } else { tokens.text_muted },
                );
                let has_text = !query.is_empty();
                let clear_reserve = if has_text { 20.0 } else { 0.0 };
                let edit_w = (box_w - 30.0 - clear_reserve).max(28.0);
                let te_resp = ui.add(
                    egui::TextEdit::singleline(query)
                        .id(edit_id)
                        .frame(egui::Frame::NONE)
                        .hint_text(hint)
                        .desired_width(edit_w),
                );
                if request_focus {
                    te_resp.request_focus();
                }
                changed = te_resp.changed();
                let enter_pressed = ui.input(|i| i.key_pressed(egui::Key::Enter));
                if enter_pressed && (te_resp.has_focus() || te_resp.lost_focus()) {
                    submitted = true;
                }
                if has_text {
                    let esc_clear = (te_resp.has_focus() || te_resp.lost_focus())
                        && ui.input(|i| i.key_pressed(egui::Key::Escape));
                    if clear_icon_button(ui, clear_tooltip).clicked() || esc_clear {
                        query.clear();
                        changed = true;
                        cleared = true;
                    }
                }
                te_resp
            })
            .inner
        })
        .inner;

    SearchFilterResponse {
        changed,
        cleared,
        submitted,
        response: resp,
    }
}

/// Uniform compact pill button used across pane toolbars (`Follow`, `Fullscreen`, mode toggles).
pub(crate) fn pane_pill_button(
    ui: &mut egui::Ui,
    label: &str,
    active: bool,
    tokens: ThemeTokens,
) -> egui::Response {
    let enabled = ui.is_enabled();
    let font = egui::TextStyle::Small.resolve(ui.style());
    let text_col = if !enabled {
        tokens.text_muted.gamma_multiply(0.55)
    } else if active {
        tokens.accent
    } else {
        tokens.text_primary
    };
    let text_galley = ui.fonts_mut(|f| f.layout_no_wrap(label.to_string(), font, text_col));
    let desired = Vec2::new((text_galley.size().x + 14.0).max(28.0), 20.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let hovered = enabled && resp.hovered();
    let fill = if active {
        tokens.accent.gamma_multiply(if hovered { 0.26 } else { 0.18 })
    } else if hovered {
        tokens.bg_elevated
    } else {
        tokens.bg_surface.gamma_multiply(0.75)
    };
    let stroke_col = if active {
        tokens.accent.gamma_multiply(if hovered { 0.85 } else { 0.60 })
    } else if hovered {
        tokens.accent.gamma_multiply(0.45)
    } else {
        tokens.border_subtle
    };
    let p = ui.painter();
    p.rect_filled(rect, 5.0, fill);
    p.rect_stroke(rect, 5.0, Stroke::new(1.0, stroke_col), egui::StrokeKind::Inside);

    let text_pos = Pos2::new(
        rect.center().x - text_galley.size().x * 0.5,
        rect.center().y - text_galley.size().y * 0.5,
    );
    p.galley(text_pos, text_galley, text_col);
    resp
}

/// Interactive 5-star rating selector; returns `Some(new_rating)` on click.
pub(crate) fn draw_rating_stars(
    ui: &mut egui::Ui,
    current: Option<u8>,
    tokens: &ThemeTokens,
) -> Option<Option<u8>> {
    let mut updated = None;
    let cur = current.unwrap_or(0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for star in 1..=5_u8 {
            let filled = star <= cur;
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::click());
            let hovered = resp.hovered();
            let col = if filled {
                tokens.rating_star
            } else if hovered {
                tokens.accent
            } else {
                tokens.text_muted.gamma_multiply(0.65)
            };
            paint_icon(
                ui.painter(),
                rect.shrink(1.5),
                if filled { IconKind::Star } else { IconKind::StarOutline },
                col,
            );
            let star_s = star.to_string();
            if resp
                .on_hover_text(crate::i18n::tf("widgets.rate_star_tip", &[("star", &star_s)]))
                .clicked()
            {
                updated = Some(if current == Some(star) { None } else { Some(star) });
            }
        }
        if current.is_some()
            && ui
                .small_button(crate::i18n::t("common.clear"))
                .on_hover_text(crate::i18n::t("widgets.clear_rating_tip"))
                .clicked()
        {
            updated = Some(None);
        }
    });
    updated
}
