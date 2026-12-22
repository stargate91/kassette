use crate::KassetteApp;
use crate::icons::{IconKind, icon_button, paint_icon};
use crate::panes::{DragTracksPayload, PendingAction};
use crate::state::PlaylistSortField;
use crate::theme::ThemeTokens;
use crate::widgets::clear_icon_button;
use eframe::egui;
use egui::{Pos2, Sense, Vec2};
use std::path::PathBuf;

pub(super) fn draw_playlist_tab_bar(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
    os_hovered: bool,
    os_dropped: &[PathBuf],
) {
    ui.horizontal_wrapped(|ui| {
        let pl_count = app.playlist.playlists.len();
        for (idx, pl) in app.playlist.playlists.iter().enumerate() {
            let is_auto = pl.auto_query.is_some();
            let label = if is_auto {
                format!("* {}", pl.name)
            } else {
                pl.name.clone()
            };
            let tab_btn = egui::Button::selectable(idx == app.playlist.active_idx, label)
                .sense(Sense::click_and_drag());
            let resp = ui.add(tab_btn);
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

            // Internal DragTracksPayload drop onto manual playlist tabs (or OS file drop onto any tab)
            if !is_auto {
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
            }
            if ui.rect_contains_pointer(resp.rect) {
                if os_hovered {
                    ui.painter().rect_stroke(
                        resp.rect,
                        4.0,
                        egui::Stroke::new(2.0, tokens.accent),
                        egui::StrokeKind::Outside,
                    );
                }
                if !os_dropped.is_empty() {
                    let target = (!is_auto).then_some(idx);
                    action.playlist.drop_os_paths_to_playlist = Some((target, os_dropped.to_vec()));
                }
            }
            resp.context_menu(|ui| {
                if !is_auto && ui.button("Rename Playlist...").clicked() {
                    action.playlist.rename_playlist = Some(idx);
                    ui.close();
                }
                if is_auto && ui.button("Edit Autoplaylist...").clicked() {
                    action.playlist.edit_autoplaylist = Some(idx);
                    ui.close();
                }
                if ui.button("Duplicate Playlist").clicked() {
                    action.playlist.duplicate_playlist = Some(idx);
                    ui.close();
                }
                if !is_auto && pl.tracks.len() >= 2 {
                    ui.menu_button("Sort Playlist", |ui| {
                        for (field, lbl) in [
                            (PlaylistSortField::Artist, "By Artist"),
                            (PlaylistSortField::Album, "By Album"),
                            (PlaylistSortField::Title, "By Title"),
                            (PlaylistSortField::Randomize, "Randomize (Shuffle)"),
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
                    if ui.button("Close Playlist").clicked() {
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
            "New Playlist (Ctrl+N) — or drop tracks/files here",
            false,
            tokens.accent,
        );
        if plus_resp.clicked() {
            action.playlist.new_playlist = true;
        }
        if plus_resp.dnd_hover_payload::<DragTracksPayload>().is_some()
            || (os_hovered && ui.rect_contains_pointer(plus_resp.rect))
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
        } else if !os_dropped.is_empty() && ui.rect_contains_pointer(plus_resp.rect) {
            action.playlist.drop_os_paths_to_playlist = Some((None, os_dropped.to_vec()));
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let grp_resp = ui
                .selectable_label(app.playlist.group_by_album, "Group Albums")
                .on_hover_text("Show visual album group headers inside the playlist");
            if grp_resp.clicked() {
                action.playlist.toggle_group_albums = true;
            }

            // Inline Quick Filter (works in all layouts, even when AlbumList is closed)
            if !app.playlist.search_query.trim().is_empty() {
                if ui
                    .small_button("+ Auto")
                    .on_hover_text("Save current filter as Autoplaylist")
                    .clicked()
                {
                    action.playlist.save_filter_as_autoplaylist =
                        Some(app.playlist.search_query.clone());
                }
                if clear_icon_button(ui, "Clear Filter (Esc)").clicked() {
                    app.playlist.search_query.clear();
                    action.playlist.rebuild_filter = true;
                }
            }
            let filter_w = (ui.available_width() * 0.42).clamp(110.0, 230.0);
            let search_resp = ui.add_sized(
                [filter_w, 22.0],
                egui::TextEdit::singleline(&mut app.playlist.search_query)
                    .hint_text("Filter playlist (Ctrl+F)..."),
            );
            if app.browser.focus_search_requested {
                search_resp.request_focus();
                app.browser.focus_search_requested = false;
            }
            if search_resp.changed() {
                if app.catalog.tracks.len() > 1500 {
                    action.playlist.schedule_filter_debounce = true;
                } else {
                    action.playlist.rebuild_filter = true;
                }
            }
            let (ico_r, _) = ui.allocate_exact_size(Vec2::new(14.0, 14.0), Sense::hover());
            paint_icon(ui.painter(), ico_r, IconKind::Search, tokens.text_muted);
        });
    });
}

