use crate::icons::{IconKind, paint_icon};
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{Align, Pos2, Rect, Sense, Stroke, Vec2};

/// Foobar2000-inspired section group header with inline hairline divider and neatly indented body.
pub(super) fn pref_section(
    ui: &mut egui::Ui,
    tokens: &ThemeTokens,
    title: &str,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(title)
                .strong()
                .size(12.5)
                .color(tokens.text_primary),
        );
        let avail_w = ui.available_width();
        if avail_w > 12.0 {
            let (line_r, _) =
                ui.allocate_exact_size(Vec2::new(avail_w, 14.0), Sense::hover());
            let y = line_r.center().y.round();
            ui.painter().hline(
                (line_r.left() + 4.0)..=line_r.right(),
                y,
                Stroke::new(1.0, tokens.border_subtle),
            );
        }
    });
    ui.add_space(4.0);
    egui::Frame::NONE
        .inner_margin(egui::Margin {
            left: 12,
            right: 2,
            top: 0,
            bottom: 0,
        })
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            add_contents(ui);
        });
    ui.add_space(12.0);
}

/// Renders one row in the left Preferences navigation tree, returning `true` when selected.
pub(super) fn pref_tree_row(
    ui: &mut egui::Ui,
    tokens: &ThemeTokens,
    label: &str,
    selected: bool,
    indent: f32,
    expanded: Option<&mut bool>,
) -> bool {
    let row_w = ui.available_width().max(80.0);
    let row_h = 24.0_f32;
    let (row_rect, row_resp) = ui.allocate_exact_size(Vec2::new(row_w, row_h), Sense::click());

    if selected {
        ui.painter().rect_filled(row_rect, 4.0, tokens.accent_soft);
        let bar = Rect::from_min_max(
            Pos2::new(row_rect.left() + 1.0, row_rect.top() + 4.0),
            Pos2::new(row_rect.left() + 3.5, row_rect.bottom() - 4.0),
        );
        ui.painter().rect_filled(bar, 1.5, tokens.accent);
    } else if row_resp.hovered() {
        ui.painter().rect_filled(
            row_rect,
            4.0,
            tokens.bg_elevated.gamma_multiply(if tokens.is_dark { 0.9 } else { 0.65 }),
        );
    }

    let arrow_w = 14.0_f32;
    let arrow_left = row_rect.left() + 6.0 + indent;
    let mut toggled_expand = false;
    if let Some(is_exp) = expanded {
        let arrow_rect =
            Rect::from_min_size(Pos2::new(arrow_left, row_rect.top() + 5.0), Vec2::splat(14.0));
        let arrow_resp = ui.interact(
            arrow_rect.expand(3.0),
            ui.scope_id().with(("pref_tree_arrow", label)),
            Sense::click(),
        );
        let icon = if *is_exp {
            IconKind::ChevronDown
        } else {
            IconKind::ChevronRight
        };
        let col = if arrow_resp.hovered() || selected {
            tokens.text_primary
        } else {
            tokens.text_muted
        };
        paint_icon(ui.painter(), arrow_rect.shrink(2.0), icon, col);
        if arrow_resp.clicked() {
            *is_exp = !*is_exp;
            toggled_expand = true;
        }
    }

    let text_left = arrow_left + arrow_w + 3.0;
    let text_rect = Rect::from_min_max(
        Pos2::new(text_left, row_rect.top()),
        Pos2::new(row_rect.right() - 6.0, row_rect.bottom()),
    );
    let text_col = if selected {
        tokens.text_primary
    } else if row_resp.hovered() {
        tokens.text_primary
    } else if indent > 0.0 {
        tokens.text_muted
    } else {
        tokens.text_primary.gamma_multiply(0.92)
    };
    let mut text = egui::RichText::new(label).size(12.5).color(text_col);
    if selected || indent == 0.0 {
        text = text.strong();
    }
    let mut text_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(text_rect)
            .layout(egui::Layout::left_to_right(Align::Center)),
    );
    text_ui.add(egui::Label::new(text).selectable(false).truncate());

    row_resp.clicked() && !toggled_expand
}

