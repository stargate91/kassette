use super::menus::draw_group_context_menu;
use crate::KassetteApp;
use crate::icons::{IconKind, icon_button, paint_icon};
use crate::panes::PendingAction;
use crate::playlist_state::PlaylistDisplayRow;
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{Align, Rect, RichText, Sense, Vec2};
use rb_core::format_duration_ms;

pub(super) fn draw_group_header_cell(
    app: &KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
    display_nr: usize,
    col_nr: usize,
    header: &PlaylistDisplayRow,
) {
    let PlaylistDisplayRow::GroupHeader {
        group_key,
        sample_track_id,
        artist,
        album,
        date,
        codec,
        track_rows,
        total_ms,
        collapsed,
    } = header
    else {
        return;
    };

    let rect = ui.max_rect();
    let accent = tokens.accent;
    ui.painter().rect_filled(rect, 0.0, tokens.bg_elevated);
    ui.painter().hline(
        rect.left()..=rect.right(),
        rect.top(),
        egui::Stroke::new(1.0, accent.gamma_multiply(0.45)),
    );
    ui.painter().hline(
        rect.left()..=rect.right(),
        rect.bottom(),
        egui::Stroke::new(1.0, tokens.border_subtle),
    );
    let resp = ui.interact(
        rect,
        ui.scope_id().with(("grp", display_nr, col_nr)),
        Sense::click(),
    );
    if resp.clicked() {
        if col_nr == 0 {
            action.playlist.toggle_group_collapse = Some(group_key.clone());
        } else {
            let (ctrl, shift) =
                ui.input(|i| (i.modifiers.ctrl || i.modifiers.command, i.modifiers.shift));
            action.playlist.click_row_range = Some((track_rows.clone(), ctrl, shift));
        }
    }
    if resp.double_clicked() {
        action.playlist.play_row = Some(track_rows.start);
    }
    resp.context_menu(|ui| {
        draw_group_context_menu(app, action, ui, group_key, track_rows, *collapsed);
    });

    let last_col = app.columns.len().saturating_sub(1);
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| match col_nr {
            0 => {
                let thumb_id = app.get_track(*sample_track_id).and_then(|t| {
                    app.artwork_cache
                        .borrow_mut()
                        .get_or_request_thumb_for_track(t)
                        .map(|(id, _)| id)
                });
                let art_side = (rect.height() - 10.0).clamp(28.0, 44.0);
                let art_rect = Rect::from_center_size(rect.center(), Vec2::splat(art_side));
                if let Some(tid) = thumb_id {
                    ui.put(
                        art_rect,
                        egui::Image::new((tid, Vec2::splat(art_side))).corner_radius(4.0),
                    );
                } else {
                    let p = ui.painter_at(art_rect);
                    p.rect_filled(art_rect, 4.0, tokens.bg_canvas);
                    paint_icon(&p, art_rect.shrink(9.0), IconKind::Disc, tokens.text_muted);
                }
            }
            1 => {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.horizontal(|ui| {
                        let chev = if *collapsed {
                            IconKind::ChevronRight
                        } else {
                            IconKind::ChevronDown
                        };
                        if icon_button(
                            ui,
                            chev,
                            Vec2::splat(16.0),
                            if *collapsed {
                                "Expand Album"
                            } else {
                                "Collapse Album"
                            },
                            false,
                            tokens.accent,
                        )
                        .clicked()
                        {
                            action.playlist.toggle_group_collapse = Some(group_key.clone());
                        }
                        let year = if date.is_empty() {
                            String::new()
                        } else {
                            format!(" [{date}]")
                        };
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("{artist} — {album}{year}"))
                                    .strong()
                                    .color(accent),
                            )
                            .truncate(),
                        );
                    });
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!(
                                "{} tracks · {} · {}",
                                track_rows.len(),
                                format_duration_ms(*total_ms),
                                codec
                            ))
                            .small()
                            .color(tokens.text_muted),
                        )
                        .truncate(),
                    );
                });
            }
            c if c == last_col || (c == 3 && last_col < 3) => {
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(
                        ui,
                        IconKind::Queue,
                        Vec2::splat(22.0),
                        "Add Album to Playback Queue",
                        false,
                        tokens.accent,
                    )
                    .clicked()
                    {
                        let tids = track_rows
                            .clone()
                            .filter_map(|r| app.playlist.visible_track_ids.get(r).copied())
                            .collect();
                        action.queue.queue_add = Some((tids, false));
                    }
                    if icon_button(
                        ui,
                        IconKind::Play,
                        Vec2::splat(22.0),
                        "Play Album",
                        true,
                        tokens.accent,
                    )
                    .clicked()
                    {
                        action.playlist.play_row = Some(track_rows.start);
                    }
                });
            }
            _ => {}
        });
}

