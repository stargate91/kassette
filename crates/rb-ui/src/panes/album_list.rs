use crate::KassetteApp;
use crate::i18n::{t, tf};
use crate::icons::{IconKind, paint_icon};
use crate::library_tree::{FlatLibraryRow, format_library_track_tooltip, resolve_tree_node};
use crate::panes::{
    DragTracksPayload, PendingAction, block_library_os_drop, draw_library_playlist_menu,
};
use crate::library_tree::{LibraryTreeNode, LibraryViewMode};
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
use crate::widgets::search_filter_input;
use eframe::egui;
use egui::{RichText, Sense};
use rb_core::TrackId;
use std::sync::Arc;

fn node_context_menu(
    app: &KassetteApp,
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
        if ui.button(t("ctx_menu.add_to_queue")).clicked() {
            action.queue.queue_add = Some((node.track_ids.as_ref().clone(), false));
            ui.close();
            return;
        }
        if ui.button(t("ctx_menu.queue_next")).clicked() {
            action.queue.queue_add = Some((node.track_ids.as_ref().clone(), true));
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
    app: &KassetteApp,
    action: &mut PendingAction,
    ui: &mut egui::Ui,
    tokens: ThemeTokens,
    row: &FlatLibraryRow,
    node: &LibraryTreeNode,
    force_open: bool,
    is_open: bool,
    toggled_key: &mut Option<String>,
) {
    let indent = row.depth as f32 * 14.0;
    if let Some(tid) = node.track_id {
        let is_selected = app.browser.selected_key.as_deref() == Some(&node.key)
            || app.browser.selected_track_id == Some(tid);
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
            action.library.select_library_node = Some((Some(node.key.clone()), Some(tid)));
        }
        if resp.double_clicked() {
            let ids = if row.sibling_ids.is_empty() {
                vec![tid]
            } else {
                row.sibling_ids.as_ref().clone()
            };
            action.library.play_library_tracks = Some((ids, Some(tid)));
        }
        if resp.drag_started() {
            resp.dnd_set_drag_payload(DragTracksPayload {
                source_playlist_idx: None,
                track_ids: vec![tid],
                label: node.label.clone(),
            });
        }
        node_context_menu(app, action, &resp, &node.label, node, &row.sibling_ids);
        return;
    }

    let is_selected = app.browser.selected_key.as_deref() == Some(&node.key);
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
                if chev_resp.clicked() && !force_open {
                    *toggled_key = Some(node.key.clone());
                }
            } else {
                ui.add_space(16.0);
            }
            ui.add(library_row_button(is_selected, &row_label))
        })
        .inner;
    if resp.clicked() {
        action.library.select_library_node =
            Some((Some(node.key.clone()), node.track_ids.first().copied()));
    }
    if resp.double_clicked() {
        action.library.play_library_tracks = Some((node.track_ids.as_ref().clone(), None));
    }
    if resp.drag_started() {
        resp.dnd_set_drag_payload(DragTracksPayload {
            source_playlist_idx: None,
            track_ids: node.track_ids.as_ref().clone(),
            label: node.label.clone(),
        });
    }
    node_context_menu(app, action, &resp, &node.label, node, &row.sibling_ids);
}

pub(crate) fn show_album_list(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    let pane_rect = ui.available_rect_before_wrap();
    block_library_os_drop(ui, &app.os_drop_frame, action, pane_rect, tokens.danger);
    ui.horizontal(|ui| {
        ui.label(t("library.view_label"));
        let mut selected_mode = app.browser.view_mode;
        egui::ComboBox::from_id_salt("library_view_mode")
            .selected_text(selected_mode.label())
            .width((ui.available_width() - 8.0).clamp(40.0, 200.0))
            .show_ui(ui, |ui| {
                for mode in LibraryViewMode::ALL {
                    if ui
                        .selectable_value(&mut selected_mode, mode, mode.label())
                        .changed()
                    {
                        action.library.library_view_mode = Some(mode);
                    }
                }
            });
    });

    let filter_sr = search_filter_input(
        ui,
        "library_tree_filter",
        &mut app.browser.search_query,
        t("library.filter_hint"),
        ui.available_width().max(80.0),
        false,
        t("library.clear_filter_tip"),
        &tokens,
    );
    filter_sr.response.on_hover_text(t("library.filter_tip"));
    if filter_sr.cleared {
        app.browser.applied_search_query.clear();
        app.browser.pending_filter_at = None;
    } else if filter_sr.changed {
        if app.catalog.tracks.len() > 1500 {
            app.browser.pending_filter_at =
                Some(std::time::Instant::now() + std::time::Duration::from_millis(100));
        } else {
            app.browser.applied_search_query = app.browser.search_query.clone();
            app.browser.pending_filter_at = None;
        }
    }
    ui.separator();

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

    let all_ids = Arc::clone(&app.catalog.cached_all_library_ids);
    app.browser.tree_cache.ensure_flat(&nodes_arc, &all_ids, filtering);

    let row_h = ui.spacing().interact_size.y.max(18.0);
    let total_rows = 1 + app.browser.tree_cache.flat_rows.len();
    let mut toggled_key: Option<String> = None;

    egui::ScrollArea::both()
        .id_salt("album_list_scroll")
        .auto_shrink([false, false])
        .show_rows_kassette(ui, row_h, total_rows, |ui, row_range| {
            for r in row_range {
                if r == 0 {
                    let all_selected = app.browser.selected_key.is_none();
                    let count_s = all_ids.len().to_string();
                    let all_resp = ui.add(library_row_button(
                        all_selected,
                        tf("library.all_music_count", &[("count", &count_s)]),
                    ));
                    if all_resp.clicked() {
                        action.library.select_library_node = Some((None, None));
                    }
                    if all_resp.double_clicked() && !all_ids.is_empty() {
                        action.library.play_library_tracks = Some((all_ids.as_ref().clone(), None));
                    }
                    if all_resp.drag_started() {
                        all_resp.dnd_set_drag_payload(DragTracksPayload {
                            source_playlist_idx: None,
                            track_ids: all_ids.as_ref().clone(),
                            label: t("library.all_music").into(),
                        });
                    }
                    all_resp.context_menu(|ui| {
                        draw_library_playlist_menu(
                            ui,
                            action,
                            &app.playlist.playlists,
                            app.playlist.active_idx,
                            t("library.all_music"),
                            all_ids.as_ref().clone(),
                            None,
                        );
                    });
                } else if let Some(flat_row) = app.browser.tree_cache.flat_rows.get(r - 1)
                    && let Some(node) = resolve_tree_node(&nodes_arc, flat_row.indices.as_slice())
                {
                    let is_open =
                        filtering || app.browser.tree_cache.expanded_keys.contains(&node.key);
                    draw_flat_library_row(
                        app,
                        action,
                        ui,
                        tokens,
                        flat_row,
                        node,
                        filtering,
                        is_open,
                        &mut toggled_key,
                    );
                }
            }
        });

    if let Some(key) = toggled_key {
        app.browser.tree_cache.toggle_expanded(key);
    }
}
