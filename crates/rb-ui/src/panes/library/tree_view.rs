use crate::SondeApp;
use crate::i18n::{t, tf};
use crate::icons::{IconKind, paint_icon};
use crate::library_tree::{FlatLibraryRow, format_library_track_tooltip, resolve_tree_node};
use crate::panes::{
    DragTracksPayload, PendingAction, draw_library_playlist_menu, draw_library_properties_menu_item,
};
use crate::library_tree::LibraryTreeNode;
use crate::shortcuts::ShortcutAction;
use crate::theme::{SondeScrollAreaExt, ThemeTokens};
use eframe::egui;
use egui::{Pos2, Rect, RichText, Sense, Vec2};
use rb_core::TrackId;
use std::sync::Arc;

fn tree_node_playlist_name(node: &LibraryTreeNode) -> String {
    if let Some((ref art, ref alb_opt)) = node.filter_artist_album {
        match alb_opt {
            Some(alb) => format!("{art} - {alb}"),
            None => art.clone(),
        }
    } else {
        node.label.clone()
    }
}

fn node_context_menu(
    app: &SondeApp,
    action: &mut PendingAction,
    resp: &egui::Response,
    label: &str,
    node: &LibraryTreeNode,
    sibling_track_ids: &[TrackId],
) {
    resp.context_menu(|ui| {
        let (play_ids, start_tid) = if let Some(tid) = node.track_id {
            let ids = if sibling_track_ids.is_empty() {
                vec![tid]
            } else {
                sibling_track_ids.to_vec()
            };
            (ids, Some(tid))
        } else {
            (node.track_ids.as_ref().clone(), None)
        };
        if ui.button(t("ctx_menu.play")).clicked() {
            action.library.play_library_tracks = Some((play_ids, start_tid));
            ui.close();
            return;
        }
        ui.separator();
        for (kind, txt) in [
            (
                crate::panes::AlbumContextAction::AddToCurrent,
                t("ctx_menu.add_to_current_pl"),
            ),
            (
                crate::panes::AlbumContextAction::SendToCurrent,
                t("ctx_menu.send_to_current_pl"),
            ),
            (
                crate::panes::AlbumContextAction::SendToNew,
                t("ctx_menu.send_to_new_pl"),
            ),
        ] {
            if ui.button(txt).clicked() {
                if let Some((ref art, ref alb_opt)) = node.filter_artist_album {
                    action.library.album_context = Some((kind, art.clone(), alb_opt.clone()));
                } else {
                    action.library.library_node_context =
                        Some((kind, label.to_string(), node.track_ids.as_ref().clone()));
                }
                ui.close();
            }
        }
        let has_manual_targets = app.playlist.playlists.iter().any(|pl| pl.auto_query.is_none());
        if has_manual_targets {
            ui.menu_button(t("ctx_menu.send_to_playlist"), |ui| {
                for (p_idx, pl) in app.playlist.playlists.iter().enumerate() {
                    if pl.auto_query.is_none() {
                        let item_label = if p_idx == app.playlist.active_idx {
                            tf("ctx_menu.current_suffix", &[("name", &pl.name)])
                        } else {
                            pl.name.clone()
                        };
                        if ui.button(item_label).clicked() {
                            action.playlist.send_to_playlist = Some((p_idx, node.track_ids.as_ref().clone()));
                            ui.close();
                        }
                    }
                }
            });
        }
        ui.separator();
        let prop_ids = if let Some(tid) = node.track_id {
            vec![tid]
        } else {
            node.track_ids.as_ref().clone()
        };
        draw_library_properties_menu_item(
            ui,
            action,
            app.shortcuts.get(&ShortcutAction::EditTags),
            prop_ids,
        );
    });
}

fn library_row_button<'a>(
    selected: bool,
    text: impl Into<egui::WidgetText>,
) -> egui::Button<'a> {
    egui::Button::selectable(selected, text)
        .wrap_mode(egui::TextWrapMode::Extend)
        .sense(Sense::click_and_drag())
}

#[allow(clippy::too_many_arguments)]
fn draw_flat_library_row(
    app: &SondeApp,
    action: &mut PendingAction,
    ui: &mut egui::Ui,
    tokens: ThemeTokens,
    flat_idx: usize,
    row: &FlatLibraryRow,
    node: &LibraryTreeNode,
    is_open: bool,
    toggled_key: &mut Option<String>,
) {
    let indent = row.depth as f32 * 14.0;
    let is_in_multi = app.browser.selected_keys.contains(&node.key);
    let multi_selected = is_in_multi && app.browser.selected_keys.len() > 1;
    let (ctrl, shift) = ui.input(|i| (i.modifiers.ctrl || i.modifiers.command, i.modifiers.shift));
    if let Some(tid) = node.track_id {
        let is_selected = is_in_multi
            || (app.browser.selected_keys.is_empty()
                && (app.browser.selected_key.as_deref() == Some(&node.key)
                    || app.browser.selected_track_id == Some(tid)));
        let is_playing = app.playback.playing_track_id == Some(tid);
        let display = RichText::new(&node.label).color(if is_playing {
            tokens.accent
        } else {
            tokens.text_primary
        });
        let resp = ui
            .horizontal(|ui| {
                ui.add_space(indent + 14.0);
                let (ico_r, _) = ui.allocate_exact_size(egui::vec2(12.0, 14.0), Sense::hover());
                paint_icon(
                    ui.painter(),
                    ico_r.shrink(1.0),
                    if is_playing {
                        IconKind::Play
                    } else {
                        IconKind::Note
                    },
                    if is_playing {
                        tokens.accent
                    } else {
                        tokens.text_muted
                    },
                );
                ui.add(library_row_button(is_selected, display))
            })
            .inner;
        let resp = resp.on_hover_ui(|ui| {
            if let Some(t) = app.get_track(tid) {
                ui.label(format_library_track_tooltip(t));
            }
        });
        if resp.clicked() {
            action.library.tree_row_click = Some((flat_idx, ctrl, shift));
        }
        if resp.secondary_clicked() && !is_selected {
            action.library.tree_row_click = Some((flat_idx, false, false));
        }
        if resp.drag_started() {
            let (track_ids, label, playlist_name) = if multi_selected {
                let c = app.browser.selected_tree_track_ids.len().to_string();
                (
                    app.browser.selected_tree_track_ids.clone(),
                    tf("common.tracks_count", &[("count", &c)]),
                    None,
                )
            } else {
                (vec![tid], node.label.clone(), Some(tree_node_playlist_name(node)))
            };
            resp.dnd_set_drag_payload(DragTracksPayload {
                source_playlist_idx: None,
                track_ids,
                label,
                playlist_name,
            });
        }
        if multi_selected {
            let count_s = app.browser.selected_tree_track_ids.len().to_string();
            let lbl = tf("common.tracks_count", &[("count", &count_s)]);
            let ids = app.browser.selected_tree_track_ids.clone();
            resp.context_menu(|ui| {
                draw_library_playlist_menu(
                    ui,
                    action,
                    &app.playlist.playlists,
                    app.playlist.active_idx,
                    &lbl,
                    ids.clone(),
                    None,
                );
                ui.separator();
                draw_library_properties_menu_item(
                    ui,
                    action,
                    app.shortcuts.get(&ShortcutAction::EditTags),
                    ids,
                );
            });
        } else {
            node_context_menu(app, action, &resp, &node.label, node, &row.sibling_ids);
        }
        return;
    }

    let is_selected = is_in_multi
        || (app.browser.selected_keys.is_empty()
            && app.browser.selected_key.as_deref() == Some(&node.key));
    let row_label = format!("{} ({})", node.label, node.track_ids.len());
    let has_children = !node.children.is_empty();
    let resp = ui
        .horizontal(|ui| {
            if indent > 0.0 {
                ui.add_space(indent);
            }
            if has_children {
                let (chev_r, chev_resp) =
                    ui.allocate_exact_size(egui::vec2(14.0, 14.0), Sense::click());
                paint_icon(
                    ui.painter(),
                    chev_r.shrink(1.5),
                    if is_open {
                        IconKind::ChevronDown
                    } else {
                        IconKind::ChevronRight
                    },
                    tokens.text_muted,
                );
                if chev_resp.clicked() {
                    *toggled_key = Some(node.key.clone());
                }
            } else {
                ui.add_space(16.0);
            }
            ui.add(library_row_button(is_selected, &row_label))
        })
        .inner;
    if resp.clicked() {
        action.library.tree_row_click = Some((flat_idx, ctrl, shift));
    }
    if resp.secondary_clicked() && !is_selected {
        action.library.tree_row_click = Some((flat_idx, false, false));
    }
    if resp.double_clicked() && has_children {
        *toggled_key = Some(node.key.clone());
    }
    if resp.drag_started() {
        let (track_ids, label, playlist_name) = if multi_selected {
            let c = app.browser.selected_tree_track_ids.len().to_string();
            (
                app.browser.selected_tree_track_ids.clone(),
                tf("common.tracks_count", &[("count", &c)]),
                None,
            )
        } else {
            (
                node.track_ids.as_ref().clone(),
                node.label.clone(),
                Some(tree_node_playlist_name(node)),
            )
        };
        resp.dnd_set_drag_payload(DragTracksPayload {
            source_playlist_idx: None,
            track_ids,
            label,
            playlist_name,
        });
    }
    if multi_selected {
        let count_s = app.browser.selected_tree_track_ids.len().to_string();
        let lbl = tf("common.tracks_count", &[("count", &count_s)]);
        let ids = app.browser.selected_tree_track_ids.clone();
        resp.context_menu(|ui| {
            draw_library_playlist_menu(
                ui,
                action,
                &app.playlist.playlists,
                app.playlist.active_idx,
                &lbl,
                ids.clone(),
                None,
            );
            ui.separator();
            draw_library_properties_menu_item(
                ui,
                action,
                app.shortcuts.get(&ShortcutAction::EditTags),
                ids,
            );
        });
    } else {
        node_context_menu(app, action, &resp, &node.label, node, &row.sibling_ids);
    }
}

pub(super) fn render_tree_view(
    app: &mut SondeApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    let all_ids = Arc::clone(&app.catalog.cached_all_library_ids);
    if all_ids.is_empty() {
        super::draw_library_empty_state(app, action, tokens, ui);
        return;
    }

    app.ensure_album_tree();
    let tree = Arc::clone(&app.views.album_tree.data);
    let q_trim = app.browser.applied_search_query.trim();
    let filtering = !q_trim.is_empty();
    let nodes_arc = app.browser.tree_cache.resolve_nodes(
        &tree,
        q_trim,
        &app.catalog.tracks,
        &app.catalog.track_index,
    );

    if !filtering && nodes_arc.is_empty() && app.views.album_tree.building {
        super::draw_centered_empty_state(
            ui,
            tokens,
            None,
            true,
            t("library.building_tree"),
            "",
            None,
        );
        return;
    }

    app.browser.tree_cache.ensure_flat(&nodes_arc, &all_ids, filtering);

    if filtering && app.browser.tree_cache.flat_rows.is_empty() {
        super::draw_library_filter_empty_state(
            app,
            tokens,
            ui,
            t("library.no_matching_tracks"),
            true,
        );
        return;
    }

    let row_h = ui.spacing().interact_size.y.max(18.0);
    let total_rows = 1 + app.browser.tree_cache.flat_rows.len();
    let mut toggled_key: Option<String> = None;
    let scroll_target = app.browser.scroll_to_tree_row.take();

    egui::ScrollArea::both()
        .id_salt("album_list_scroll")
        .auto_shrink([false, false])
        .show_rows_sonde(ui, row_h, total_rows, |ui, row_range| {
            if let Some(target_idx) = scroll_target {
                let stride = row_h + ui.spacing().item_spacing.y;
                let content_top = ui.min_rect().top() - row_range.start as f32 * stride;
                let y = content_top + target_idx as f32 * stride;
                ui.scroll_to_rect(
                    Rect::from_min_size(Pos2::new(ui.min_rect().left(), y), Vec2::new(10.0, row_h)),
                    None,
                );
            }
            for r in row_range {
                if r == 0 {
                    let all_selected = app.browser.selected_keys.is_empty()
                        && app.browser.selected_key.is_none();
                    let count_s = all_ids.len().to_string();
                    let all_resp = ui.add(library_row_button(
                        all_selected,
                        tf("library.all_music_count", &[("count", &count_s)]),
                    ));
                    if all_resp.clicked() {
                        action.library.select_library_node = Some((None, None));
                    }
                    if all_resp.drag_started() {
                        let lbl: String = t("library.all_music").into();
                        all_resp.dnd_set_drag_payload(DragTracksPayload {
                            source_playlist_idx: None,
                            track_ids: all_ids.as_ref().clone(),
                            playlist_name: Some(lbl.clone()),
                            label: lbl,
                        });
                    }
                    all_resp.context_menu(|ui| {
                        let ids = all_ids.as_ref().clone();
                        draw_library_playlist_menu(
                            ui,
                            action,
                            &app.playlist.playlists,
                            app.playlist.active_idx,
                            t("library.all_music"),
                            ids.clone(),
                            None,
                        );
                        ui.separator();
                        draw_library_properties_menu_item(
                            ui,
                            action,
                            app.shortcuts.get(&ShortcutAction::EditTags),
                            ids,
                        );
                    });
                } else if let Some(flat_row) = app.browser.tree_cache.flat_rows.get(r - 1)
                    && let Some(node) = resolve_tree_node(&nodes_arc, flat_row.indices.as_slice())
                {
                    let is_open = app.browser.tree_cache.is_expanded(&node.key, filtering);
                    draw_flat_library_row(
                        app,
                        action,
                        ui,
                        tokens,
                        r - 1,
                        flat_row,
                        node,
                        is_open,
                        &mut toggled_key,
                    );
                }
            }
        });

    if let Some(key) = toggled_key {
        app.browser.tree_cache.toggle_expanded(key, filtering);
    }
}
