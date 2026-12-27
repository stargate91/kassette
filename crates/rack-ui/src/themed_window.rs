use crate::fonts::semibold_font;
use crate::tokens::ThemeTokens;
use crate::window_chrome::WindowControlLabels;
use egui::{Color32, Pos2, Rect, Sense, Stroke, Vec2};
use std::collections::HashSet;

fn closed_layers_id() -> egui::Id {
    egui::Id::unique("rack_ui_closed_modal_layers")
}

/// Tracks open/closed state of floating modal layers so Escape closes only the top-most window.
pub fn mark_window_open_state(ctx: &egui::Context, layer_id: egui::LayerId, is_open: bool) {
    ctx.data_mut(|d| {
        let closed = d.get_temp_mut_or_default::<HashSet<egui::LayerId>>(closed_layers_id());
        if is_open {
            closed.remove(&layer_id);
        } else {
            closed.insert(layer_id);
        }
    });
}

fn is_top_open_window(ctx: &egui::Context, layer_id: egui::LayerId) -> bool {
    let top = ctx.data(|d| {
        let closed = d.get_temp::<HashSet<egui::LayerId>>(closed_layers_id());
        ctx.memory(|m| {
            m.layer_ids()
                .filter(|l| {
                    l.order == egui::Order::Middle
                        && m.areas().is_visible(l)
                        && !closed.as_ref().is_some_and(|c| c.contains(l))
                })
                .last()
        })
    });
    top == Some(layer_id)
}

fn themed_window_frame(ctx: &egui::Context, tokens: &ThemeTokens) -> egui::Frame {
    let shadow = if tokens.is_dark {
        egui::Shadow {
            offset: [0, 6],
            blur: 18,
            spread: 0,
            color: Color32::from_black_alpha(115),
        }
    } else {
        egui::Shadow {
            offset: [0, 6],
            blur: 16,
            spread: 0,
            color: Color32::from_black_alpha(38),
        }
    };
    egui::Frame::window(&ctx.style_of(ctx.theme()))
        .fill(tokens.bg_surface)
        .stroke(Stroke::new(1.0, tokens.border_subtle))
        .corner_radius(egui::CornerRadius::same(6))
        .shadow(shadow)
        .inner_margin(egui::Margin::same(1))
}

/// Renders a modal or floating window using rack-ui's integrated titlebar chrome.
#[allow(clippy::too_many_arguments)]
pub fn show_themed_window(
    ctx: &egui::Context,
    title: impl Into<String>,
    open: &mut bool,
    tokens: &ThemeTokens,
    default_size: [f32; 2],
    resizable: bool,
    id_salt: Option<&str>,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    show_themed_window_with_labels(
        ctx,
        title,
        open,
        tokens,
        default_size,
        resizable,
        false,
        id_salt,
        &WindowControlLabels::default(),
        add_contents,
    );
}

/// Renders a floating window that also supports maximizing/restoring to the full viewport.
#[allow(clippy::too_many_arguments)]
pub fn show_themed_window_maximizable(
    ctx: &egui::Context,
    title: impl Into<String>,
    open: &mut bool,
    tokens: &ThemeTokens,
    default_size: [f32; 2],
    resizable: bool,
    id_salt: Option<&str>,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    show_themed_window_with_labels(
        ctx,
        title,
        open,
        tokens,
        default_size,
        resizable,
        true,
        id_salt,
        &WindowControlLabels::default(),
        add_contents,
    );
}

#[allow(clippy::too_many_arguments)]
pub fn show_themed_window_with_labels(
    ctx: &egui::Context,
    title: impl Into<String>,
    open: &mut bool,
    tokens: &ThemeTokens,
    default_size: [f32; 2],
    resizable: bool,
    maximizable: bool,
    id_salt: Option<&str>,
    labels: &WindowControlLabels<'_>,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    if !*open {
        return;
    }

    let title_str = title.into();
    let base_id = id_salt
        .map(egui::Id::unique)
        .unwrap_or_else(|| egui::Id::unique(&title_str));
    let max_state_id = base_id.with("__maximized_state");
    let maximized = maximizable
        && ctx.data(|d| d.get_temp::<bool>(max_state_id).unwrap_or(false));
    let win_id = if maximized {
        base_id.with("__maximized_win")
    } else {
        base_id
    };

    let content_rect = ctx.content_rect();
    let mut win = egui::Window::new(&title_str)
        .id(win_id)
        .title_bar(false)
        .collapsible(false)
        .constrain(true);

    if maximized {
        win = win
            .fixed_rect(content_rect)
            .resizable(false)
            .movable(false)
            .min_size(content_rect.size())
            .max_size(content_rect.size())
            .frame(
                egui::Frame::window(&ctx.style_of(ctx.theme()))
                    .fill(tokens.bg_surface)
                    .stroke(Stroke::new(1.0, tokens.border_subtle))
                    .corner_radius(egui::CornerRadius::ZERO)
                    .shadow(egui::Shadow::NONE)
                    .inner_margin(egui::Margin::same(1)),
            );
    } else {
        let max_win = if maximizable {
            content_rect.size().max(egui::vec2(320.0, 240.0))
        } else {
            (content_rect.size() - egui::vec2(32.0, 32.0)).max(egui::vec2(320.0, 240.0))
        };
        win = win
            .resizable(resizable)
            .default_size([
                default_size[0].min(max_win.x),
                default_size[1].min(max_win.y),
            ])
            .min_size([260.0, 110.0])
            .max_size(max_win)
            .frame(themed_window_frame(ctx, tokens));
    }

    let any_popup_open = egui::Popup::is_any_open(ctx);
    let mut close_clicked = false;
    let mut toggle_maximize = false;
    let win_resp = win.show(ctx, |ui| {
        let prev_spacing = ui.spacing().item_spacing;
        ui.spacing_mut().item_spacing.y = 0.0;

        let (_, slot) = ui.allocate_space(egui::vec2(180.0, 30.0));
        let bar_rect = Rect::from_min_max(
            egui::pos2(ui.max_rect().left(), slot.top()),
            egui::pos2(ui.max_rect().right(), slot.bottom()),
        );
        ui.painter().rect_filled(
            bar_rect,
            if maximized {
                egui::CornerRadius::ZERO
            } else {
                egui::CornerRadius {
                    nw: 5,
                    ne: 5,
                    sw: 0,
                    se: 0,
                }
            },
            tokens.bg_header,
        );
        ui.painter().hline(
            bar_rect.left()..=bar_rect.right(),
            bar_rect.bottom(),
            Stroke::new(1.0, tokens.border_subtle),
        );

        let close_rect = Rect::from_center_size(
            egui::pos2(bar_rect.right() - 18.0, bar_rect.center().y),
            Vec2::splat(20.0),
        );
        if modal_close_button(ui, close_rect, tokens.danger, tokens.text_primary)
            .on_hover_text(labels.close)
            .clicked()
        {
            close_clicked = true;
        }

        let buttons_left = if maximizable {
            let max_rect = Rect::from_center_size(
                egui::pos2(bar_rect.right() - 42.0, bar_rect.center().y),
                Vec2::splat(20.0),
            );
            let max_tip = if maximized {
                labels.restore
            } else {
                labels.maximize
            };
            if modal_maximize_button(ui, max_rect, maximized, tokens.accent, tokens.text_primary)
                .on_hover_text(max_tip)
                .clicked()
            {
                toggle_maximize = true;
            }
            max_rect.left()
        } else {
            close_rect.left()
        };

        if maximizable {
            let bar_hit_rect = Rect::from_min_max(
                bar_rect.min,
                egui::pos2(
                    (buttons_left - 4.0).max(bar_rect.left() + 20.0),
                    bar_rect.bottom(),
                ),
            );
            let bar_resp = ui.interact(
                bar_hit_rect,
                win_id.with("__titlebar_dbl"),
                Sense::click(),
            );
            if bar_resp.double_clicked() {
                toggle_maximize = true;
            }
        }

        let title_rect = Rect::from_min_max(
            egui::pos2(bar_rect.left() + 10.0, bar_rect.top() + 4.0),
            egui::pos2(
                (buttons_left - 6.0).max(bar_rect.left() + 40.0),
                bar_rect.bottom() - 4.0,
            ),
        );
        let mut title_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(title_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        title_ui.set_clip_rect(title_rect);
        let (pill, _) = title_ui.allocate_exact_size(egui::vec2(3.0, 14.0), Sense::hover());
        title_ui.painter().rect_filled(pill, 1.5, tokens.accent);
        title_ui.add_space(4.0);
        title_ui.add(
            egui::Label::new(
                egui::RichText::new(&title_str)
                    .font(semibold_font(12.5))
                    .color(tokens.text_primary),
            )
            .truncate()
            .selectable(false),
        );

        ui.spacing_mut().item_spacing = prev_spacing;
        egui::Frame::NONE
            .inner_margin(egui::Margin::same(12))
            .show(ui, add_contents);
    });

    if let Some(resp) = &win_resp {
        mark_window_open_state(ctx, resp.response.layer_id, true);
        let is_top_window = is_top_open_window(ctx, resp.response.layer_id);
        let escape_close = !any_popup_open
            && is_top_window
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));

        if toggle_maximize {
            mark_window_open_state(ctx, resp.response.layer_id, false);
            ctx.data_mut(|d| d.insert_temp(max_state_id, !maximized));
            ctx.request_repaint();
        }
        if close_clicked || escape_close {
            *open = false;
        }
        if !*open {
            mark_window_open_state(ctx, resp.response.layer_id, false);
        }
    } else if close_clicked {
        *open = false;
    }
}

fn modal_close_button(
    ui: &mut egui::Ui,
    rect: Rect,
    hover_accent: Color32,
    ink: Color32,
) -> egui::Response {
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    let (r, resp) = child.allocate_exact_size(rect.size(), Sense::click());
    if resp.hovered() {
        child
            .painter()
            .rect_filled(r, 4.0, hover_accent.gamma_multiply(0.24));
    }
    let c = r.center();
    let d = 3.8;
    let col = if resp.hovered() { hover_accent } else { ink };
    let stroke = Stroke::new(1.3, col);
    child
        .painter()
        .line_segment([c + Vec2::new(-d, -d), c + Vec2::new(d, d)], stroke);
    child
        .painter()
        .line_segment([c + Vec2::new(-d, d), c + Vec2::new(d, -d)], stroke);
    resp
}

fn modal_maximize_button(
    ui: &mut egui::Ui,
    rect: Rect,
    maximized: bool,
    hover_accent: Color32,
    ink: Color32,
) -> egui::Response {
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    let (r, resp) = child.allocate_exact_size(rect.size(), Sense::click());
    if resp.hovered() {
        child
            .painter()
            .rect_filled(r, 4.0, hover_accent.gamma_multiply(0.20));
    }
    let c = r.center();
    let col = if resp.hovered() { hover_accent } else { ink };
    let stroke = Stroke::new(1.2, col);
    if maximized {
        let front = Rect::from_center_size(c + Vec2::new(-1.0, 1.0), Vec2::splat(6.8));
        let back = Rect::from_center_size(c + Vec2::new(1.2, -1.2), Vec2::splat(6.8));
        child.painter().line_segment(
            [Pos2::new(back.left() + 1.2, back.top()), back.right_top()],
            stroke,
        );
        child.painter().line_segment(
            [back.right_top(), Pos2::new(back.right(), back.bottom() - 1.2)],
            stroke,
        );
        child
            .painter()
            .rect_stroke(front, 0.5, stroke, egui::StrokeKind::Inside);
    } else {
        let sq = Rect::from_center_size(c, Vec2::splat(8.0));
        child
            .painter()
            .rect_stroke(sq, 0.5, stroke, egui::StrokeKind::Inside);
    }
    resp
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ThemeSpec, apply_theme};

    #[test]
    fn show_themed_window_keeps_compact_titlebar_and_body_top() {
        let ctx = egui::Context::default();
        let tokens = apply_theme(&ctx, &ThemeSpec::default());
        let mut open = true;
        let mut body_top = 0.0_f32;
        let mut win_top = 0.0_f32;

        for _ in 0..3 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1920.0, 1080.0))),
                    ..Default::default()
                },
                |ui| {
                    show_themed_window(
                        ui.ctx(),
                        "Preferences",
                        &mut open,
                        &tokens,
                        [640.0, 500.0],
                        true,
                        Some("test_themed_win"),
                        |ui| {
                            body_top = ui.cursor().top();
                            win_top = ui.clip_rect().top();
                            ui.label("Body");
                        },
                    );
                },
            );
            out.textures_delta.clear();
        }
        assert!(open);
        assert!(body_top > win_top);
        assert!(body_top - win_top < 64.0);
    }
}
