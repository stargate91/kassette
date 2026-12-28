use crate::KassetteApp;
use crate::i18n::t;
use crate::icons::{IconKind, contrast_ink, icon_button};
use crate::os_drop::OsDropFrame;
use crate::panes::{DragTracksPayload, PendingAction, rect_contains_os_pointer};
use crate::playlist_state::PlaylistSortField;
use crate::theme::ThemeTokens;
use crate::widgets::{pane_pill_button, search_filter_input};
use eframe::egui;
use egui::{Color32, Pos2, Rect, Sense, Stroke, Vec2};

fn draw_playlist_tab(
    ui: &mut egui::Ui,
    name: &str,
    active: bool,
    is_auto: bool,
    tokens: ThemeTokens,
) -> egui::Response {
    let name_font = egui::TextStyle::Button.resolve(ui.style());
    let name_col = if active { tokens.accent } else { tokens.text_primary };
    let name_galley = ui.fonts_mut(|f| f.layout_no_wrap(name.to_string(), name_font, name_col));

    let badge_font = egui::FontId::proportional(9.0);
    let badge_galley = is_auto.then(|| {
        let fg = if active {
            contrast_ink(tokens.accent)
        } else {
            tokens.accent
        };
        let g = ui.fonts_mut(|f| {
            f.layout_no_wrap(t("playlist.auto_badge").to_string(), badge_font, fg)
        });
        (g, fg)
    });

    let badge_w = badge_galley
        .as_ref()
        .map_or(0.0, |(g, _)| g.size().x + 8.0 + 5.0);
    let total_w = (badge_w + name_galley.size().x + 16.0).max(36.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(total_w, 22.0), Sense::click_and_drag());
    let hovered = resp.hovered();

    let fill = if active {
        tokens.accent.gamma_multiply(0.18)
    } else if hovered {
        tokens.bg_elevated
    } else {
        Color32::TRANSPARENT
    };
    let stroke = if active {
        Stroke::new(1.0, tokens.accent.gamma_multiply(0.65))
    } else if hovered {
        Stroke::new(1.0, tokens.border_subtle)
    } else {
        Stroke::NONE
    };
    let p = ui.painter();
    if fill != Color32::TRANSPARENT {
        p.rect_filled(rect, 4.0, fill);
    }
    if stroke != Stroke::NONE {
        p.rect_stroke(rect, 4.0, stroke, egui::StrokeKind::Inside);
    }

    let mut x = rect.left() + 8.0;
    if let Some((bg, fg)) = badge_galley {
        let pill_w = bg.size().x + 8.0;
        let pill_rect = Rect::from_center_size(
            Pos2::new(x + pill_w * 0.5, rect.center().y),
            Vec2::new(pill_w, 14.0),
        );
        let pill_fill = if active {
            tokens.accent
        } else {
            tokens.accent.gamma_multiply(0.20)
        };
        p.rect_filled(pill_rect, 3.0, pill_fill);
        if !active {
            p.rect_stroke(
                pill_rect,
                3.0,
                Stroke::new(0.8, tokens.accent.gamma_multiply(0.55)),
                egui::StrokeKind::Inside,
            );
        }
        p.galley(
            Pos2::new(
                pill_rect.center().x - bg.size().x * 0.5,
                pill_rect.center().y - bg.size().y * 0.5,
            ),
            bg,
            fg,
        );
        x += pill_w + 5.0;
    }

    p.galley(
        Pos2::new(x, rect.center().y - name_galley.size().y * 0.5),
        name_galley,
        name_col,
    );
    resp
}

pub(super) fn draw_playlist_tab_bar(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
    os_drop: &OsDropFrame,
) {
    let bar_full_left = ui.cursor().left();
    let bar_full_right = ui.max_rect().right();
    let mut manual_tab_hit = false;
    let mut plus_hovered = false;
    let bar_resp = ui.horizontal_wrapped(|ui| {
        let pl_count = app.playlist.playlists.len();
        for (idx, pl) in app.playlist.playlists.iter().enumerate() {
            let is_auto = pl.auto_query.is_some();
            if !is_auto
                && let Some((r_idx, ref mut draft, ref mut needs_focus)) = app.playlist.renaming_tab
                && r_idx == idx
            {
                let font = egui::TextStyle::Button.resolve(ui.style());
                let measured = ui.fonts_mut(|f| {
                    f.layout_no_wrap(draft.clone(), font, tokens.text_primary)
                        .size()
                        .x
                });
                let edit_w = (measured + 18.0).clamp(64.0, 220.0);
                let frame = egui::Frame::NONE
                    .fill(tokens.bg_input)
                    .stroke(Stroke::new(1.0, tokens.accent))
                    .corner_radius(4.0)
                    .inner_margin(egui::Margin::symmetric(6, 2));
                let out = egui::TextEdit::singleline(draft)
                    .id(egui::Id::unique(("playlist_inline_rename", idx)))
                    .frame(frame)
                    .desired_width(edit_w)
                    .text_color(tokens.text_primary)
                    .show(ui);
                if *needs_focus {
                    out.response.request_focus();
                    let mut state = out.state;
                    let len = draft.chars().count();
                    state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        egui::text::CCursor::new(len),
                    )));
                    state.store(ui.ctx(), out.response.id);
                    *needs_focus = false;
                } else {
                    let (esc, enter) = ui.input(|i| {
                        (i.key_pressed(egui::Key::Escape), i.key_pressed(egui::Key::Enter))
                    });
                    if esc {
                        action.playlist.cancel_rename_playlist = true;
                    } else if enter || out.response.lost_focus() {
                        action.playlist.commit_rename_playlist = Some((idx, draft.clone()));
                    }
                }
                continue;
            }

            let resp = draw_playlist_tab(
                ui,
                &pl.name,
                idx == app.playlist.active_idx,
                is_auto,
                tokens,
            );
            if resp.clicked() {
                action.playlist.switch_playlist = Some(idx);
            }
            if resp.middle_clicked() && pl_count > 1 {
                action.playlist.delete_playlist = Some(idx);
            }
            if resp.double_clicked() && !is_auto {
                action.playlist.rename_playlist = Some(idx);
            }
            if resp.drag_started() {
                action.playlist.set_dragging_tab = Some(Some(idx));
            }
            if let Some(src_tab) = app.playlist.dragging_tab
                && src_tab != idx
                && ui.rect_contains_pointer(resp.rect)
            {
                let x = if idx < src_tab {
                    resp.rect.left()
                } else {
                    resp.rect.right()
                };
                ui.painter().line_segment(
                    [Pos2::new(x, resp.rect.top()), Pos2::new(x, resp.rect.bottom())],
                    egui::Stroke::new(2.0, tokens.accent),
                );
                if ui.input(|i| i.pointer.any_released()) {
                    action.playlist.reorder_playlist_tab = Some((src_tab, idx));
                }
            }

            // Internal DragTracksPayload drop onto manual playlist tabs (or OS file/URL drop)
            let over_tab = rect_contains_os_pointer(ui, resp.rect, os_drop.cursor_pos);
            if !is_auto {
                if over_tab {
                    manual_tab_hit = true;
                }
                if let Some(payload) = resp.dnd_hover_payload::<DragTracksPayload>()
                    && payload.source_playlist_idx != Some(idx)
                {
                    ui.painter().rect_stroke(
                        resp.rect,
                        4.0,
                        egui::Stroke::new(2.0, tokens.accent),
                        egui::StrokeKind::Outside,
                    );
                }
                if let Some(payload) = resp.dnd_release_payload::<DragTracksPayload>()
                    && payload.source_playlist_idx != Some(idx)
                {
                    action.playlist.drop_tracks_to_playlist =
                        Some((Some(idx), payload.track_ids.clone()));
                }
                if over_tab {
                    if os_drop.hovered {
                        ui.painter().rect_stroke(
                            resp.rect,
                            4.0,
                            egui::Stroke::new(2.0, tokens.accent),
                            egui::StrokeKind::Outside,
                        );
                    }
                    if !os_drop.dropped_paths.is_empty() {
                        action.playlist.drop_os_paths_to_playlist =
                            Some((Some(idx), os_drop.dropped_paths.clone()));
                    }
                    if !os_drop.dropped_urls.is_empty() {
                        action.playlist.drop_os_urls_to_playlist =
                            Some((Some(idx), os_drop.dropped_urls.clone()));
                    }
                }
            }
            resp.context_menu(|ui| {
                if !is_auto && ui.button(t("playlist.rename_playlist")).clicked() {
                    action.playlist.rename_playlist = Some(idx);
                    ui.close();
                }
                if is_auto && ui.button(t("playlist.edit_autoplaylist")).clicked() {
                    action.playlist.edit_autoplaylist = Some(idx);
                    ui.close();
                }
                if ui.button(t("playlist.duplicate_playlist")).clicked() {
                    action.playlist.duplicate_playlist = Some(idx);
                    ui.close();
                }
                if !is_auto && pl.tracks.len() >= 2 {
                    ui.menu_button(t("playlist.sort_playlist"), |ui| {
                        for (field, lbl) in [
                            (PlaylistSortField::Artist, t("playlist.sort_by_artist")),
                            (PlaylistSortField::Album, t("playlist.sort_by_album")),
                            (PlaylistSortField::Title, t("playlist.sort_by_title")),
                            (PlaylistSortField::Randomize, t("playlist.sort_randomize")),
                        ] {
                            if ui.button(lbl).clicked() {
                                action.playlist.sort_playlist = Some((idx, field));
                                ui.close();
                            }
                        }
                    });
                }
                if pl_count > 1 {
                    ui.separator();
                    if ui.button(t("playlist.close_playlist")).clicked() {
                        action.playlist.delete_playlist = Some(idx);
                        ui.close();
                    }
                }
            });
        }
        if app.playlist.dragging_tab.is_some()
            && ui.input(|i| i.pointer.any_released())
            && action.playlist.reorder_playlist_tab.is_none()
        {
            action.playlist.set_dragging_tab = Some(None);
        }
        let plus_resp = icon_button(
            ui,
            IconKind::Plus,
            Vec2::new(22.0, 22.0),
            t("playlist.new_playlist_tip"),
            false,
            tokens.accent,
        );
        if plus_resp.clicked() {
            action.playlist.new_playlist = true;
        }
        plus_hovered = rect_contains_os_pointer(ui, plus_resp.rect, os_drop.cursor_pos);
        if plus_resp.dnd_hover_payload::<DragTracksPayload>().is_some()
            || (os_drop.hovered && plus_hovered)
        {
            ui.painter().rect_stroke(
                plus_resp.rect,
                4.0,
                egui::Stroke::new(2.0, tokens.accent),
                egui::StrokeKind::Outside,
            );
        }
        if let Some(payload) = plus_resp.dnd_release_payload::<DragTracksPayload>() {
            action.playlist.drop_tracks_to_playlist = Some((None, payload.track_ids.clone()));
        } else if plus_hovered {
            if !os_drop.dropped_paths.is_empty() {
                action.playlist.drop_os_paths_to_playlist =
                    Some((None, os_drop.dropped_paths.clone()));
            }
            if !os_drop.dropped_urls.is_empty() {
                action.playlist.drop_os_urls_to_playlist =
                    Some((None, os_drop.dropped_urls.clone()));
            }
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let grp_resp = pane_pill_button(
                ui,
                t("playlist.group_albums"),
                app.playlist.group_by_album,
                tokens,
            )
            .on_hover_text(t("playlist.group_albums_tip"));
            if grp_resp.clicked() {
                action.playlist.toggle_group_albums = true;
            }

            if !app.playlist.search_query.trim().is_empty()
                && pane_pill_button(ui, t("playlist.save_auto"), false, tokens)
                    .on_hover_text(t("playlist.save_auto_tip"))
                    .clicked()
            {
                action.playlist.save_filter_as_autoplaylist =
                    Some(app.playlist.search_query.clone());
            }

            let req_focus = app.browser.focus_search_requested;
            app.browser.focus_search_requested = false;
            if let Some(ref qerr) = app.playlist.search_query_error {
                ui.label(egui::RichText::new("!").small().color(tokens.danger))
                    .on_hover_text(qerr);
            }
            let filter_w = (ui.available_width() * 0.48).clamp(130.0, 250.0);
            let filter_sr = search_filter_input(
                ui,
                "playlist_quick_filter",
                &mut app.playlist.search_query,
                t("playlist.filter_hint"),
                filter_w,
                req_focus,
                t("playlist.clear_filter_tip"),
                &tokens,
            );
            if filter_sr.cleared {
                action.playlist.rebuild_filter = true;
            } else if filter_sr.changed {
                if app.catalog.tracks.len() > 1500 {
                    action.playlist.schedule_filter_debounce = true;
                } else {
                    action.playlist.rebuild_filter = true;
                }
            }
        });
    });

    // Dropping tracks/files anywhere on the playlist tab row outside a manual playlist tab
    // automatically creates a new playlist for them.
    let bar_rect = egui::Rect::from_min_max(
        Pos2::new(bar_full_left, bar_resp.response.rect.top()),
        Pos2::new(bar_full_right, bar_resp.response.rect.bottom()),
    );
    if !manual_tab_hit && rect_contains_os_pointer(ui, bar_rect, os_drop.cursor_pos) {
        let drag_active = egui::DragAndDrop::payload::<DragTracksPayload>(ui.ctx()).is_some();
        if !plus_hovered && (drag_active || os_drop.hovered) {
            ui.painter().rect_stroke(
                bar_rect.shrink(1.0),
                4.0,
                egui::Stroke::new(2.0, tokens.accent),
                egui::StrokeKind::Inside,
            );
        }
        if action.playlist.drop_tracks_to_playlist.is_none()
            && drag_active
            && ui.input(|i| i.pointer.any_released())
            && let Some(taken) = egui::DragAndDrop::take_payload::<DragTracksPayload>(ui.ctx())
        {
            action.playlist.drop_tracks_to_playlist = Some((None, taken.track_ids.clone()));
        }
        if action.playlist.drop_os_paths_to_playlist.is_none() && !os_drop.dropped_paths.is_empty()
        {
            action.playlist.drop_os_paths_to_playlist =
                Some((None, os_drop.dropped_paths.clone()));
        }
        if action.playlist.drop_os_urls_to_playlist.is_none() && !os_drop.dropped_urls.is_empty()
        {
            action.playlist.drop_os_urls_to_playlist =
                Some((None, os_drop.dropped_urls.clone()));
        }
    }
}

