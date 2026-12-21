use crate::RustbarApp;
use crate::icons::{IconKind, paint_icon};
use crate::panes::{
    DragTracksPayload, PendingAction, block_library_os_drop, draw_library_playlist_menu,
};
use crate::state::{LibraryTreeNode, LibraryViewMode, filter_library_tree};
use crate::theme::ThemeTokens;
use crate::widgets::clear_icon_button;
use eframe::egui;
use egui::{RichText, Sense};
use rb_core::TrackId;
use std::sync::Arc;

fn node_context_menu(
    app: &RustbarApp,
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
            (node.track_ids.clone(), None)
        };
        if ui.button("Play").clicked() {
            action.play_library_tracks = Some((play_ids, start_tid));
            ui.close();
            return;
        }
        if ui.button("Add to Playback Queue").clicked() {
            action.queue_add = Some((node.track_ids.clone(), false));
            ui.close();
            return;
        }
        if ui.button("Queue Next").clicked() {
            action.queue_add = Some((node.track_ids.clone(), true));
            ui.close();
            return;
        }
        ui.separator();
        for (kind, txt) in [
            (crate::panes::AlbumContextAction::AddToCurrent, "Add to Current Playlist"),
            (crate::panes::AlbumContextAction::SendToCurrent, "Send to Current Playlist"),
            (crate::panes::AlbumContextAction::SendToNew, "Send to New Playlist"),
        ] {
            if ui.button(txt).clicked() {
                if let Some((ref art, ref alb_opt)) = node.filter_artist_album {
                    action.album_context = Some((kind, art.clone(), alb_opt.clone()));
                } else {
                    action.library_node_context =
                        Some((kind, label.to_string(), node.track_ids.clone()));
                }
                ui.close();
            }
        }
        let has_manual_targets = app.playlists.iter().any(|pl| pl.auto_query.is_none());
        if has_manual_targets {
            ui.menu_button("Send to Playlist", |ui| {
                for (p_idx, pl) in app.playlists.iter().enumerate() {
                    if pl.auto_query.is_none() {
                        let item_label = if p_idx == app.active_playlist_idx {
                            format!("{} (Current)", pl.name)
                        } else {
                            pl.name.clone()
                        };
                        if ui.button(item_label).clicked() {
                            action.send_to_playlist = Some((p_idx, node.track_ids.clone()));
                            ui.close();
                        }
                    }
                }
            });
        }
    });
}

fn draw_library_node(
    app: &RustbarApp,
    action: &mut PendingAction,
    ui: &mut egui::Ui,
    tokens: ThemeTokens,
    node: &LibraryTreeNode,
    sibling_track_ids: &[TrackId],
    force_open: bool,
) {
    if let Some(tid) = node.track_id {
        let is_selected = app.selected_library_key.as_deref() == Some(&node.key)
            || app.selected_library_track_id == Some(tid);
        let is_playing = app.playback.playing_track_id == Some(tid);
        let display = RichText::new(&node.label).color(if is_playing {
            tokens.accent
        } else {
            tokens.text_primary
        });
        let mut resp = ui
            .horizontal(|ui| {
                ui.add_space(14.0);
                let (ico_r, _) = ui.allocate_exact_size(egui::vec2(12.0, 14.0), Sense::hover());
                paint_icon(
                    ui.painter(),
                    ico_r.shrink(1.0),
                    if is_playing { IconKind::Play } else { IconKind::Note },
                    if is_playing { tokens.accent } else { tokens.text_muted },
                );
                ui.add(egui::Button::selectable(is_selected, display).sense(Sense::click_and_drag()))
            })
            .inner;
        if let Some(ref tip) = node.tooltip {
            resp = resp.on_hover_text(tip);
        }
        if resp.clicked() {
            action.select_library_node = Some((Some(node.key.clone()), Some(tid)));
        }
        if resp.double_clicked() {
            let ids = if sibling_track_ids.is_empty() {
                vec![tid]
            } else {
                sibling_track_ids.to_vec()
            };
            action.play_library_tracks = Some((ids, Some(tid)));
        }
        if resp.drag_started() {
            resp.dnd_set_drag_payload(DragTracksPayload {
                source_playlist_idx: None,
                track_ids: vec![tid],
                label: node.label.clone(),
            });
        }
        node_context_menu(app, action, &resp, &node.label, node, sibling_track_ids);
        return;
    }

    let is_selected = app.selected_library_key.as_deref() == Some(&node.key);
    let row_label = format!("{} ({})", node.label, node.track_ids.len());
    if node.children.is_empty() {
        let resp = ui
            .horizontal(|ui| {
                ui.add_space(16.0);
                ui.add(egui::Button::selectable(is_selected, &row_label).sense(Sense::click_and_drag()))
            })
            .inner;
        if resp.clicked() {
            action.select_library_node =
                Some((Some(node.key.clone()), node.track_ids.first().copied()));
        }
        if resp.double_clicked() {
            action.play_library_tracks = Some((node.track_ids.clone(), None));
        }
        if resp.drag_started() {
            resp.dnd_set_drag_payload(DragTracksPayload {
                source_playlist_idx: None,
                track_ids: node.track_ids.clone(),
                label: node.label.clone(),
            });
        }
        node_context_menu(app, action, &resp, &node.label, node, sibling_track_ids);
    } else {
        let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
            ui.ctx(),
            ui.make_persistent_id(&node.key),
            false,
        );
        if force_open {
            state.set_open(true);
        }
        let header_res = state.show_header(ui, |ui| {
            let resp = ui.add(
                egui::Button::selectable(is_selected, &row_label).sense(Sense::click_and_drag()),
            );
            if resp.clicked() {
                action.select_library_node =
                    Some((Some(node.key.clone()), node.track_ids.first().copied()));
            }
            if resp.double_clicked() {
                action.play_library_tracks = Some((node.track_ids.clone(), None));
            }
            if resp.drag_started() {
                resp.dnd_set_drag_payload(DragTracksPayload {
                    source_playlist_idx: None,
                    track_ids: node.track_ids.clone(),
                    label: node.label.clone(),
                });
            }
            node_context_menu(app, action, &resp, &node.label, node, sibling_track_ids);
        });
        header_res.body(|ui| {
            let child_siblings: Vec<TrackId> = node
                .children
                .iter()
                .filter_map(|c| c.track_id)
                .collect();
            let sibs = if child_siblings.is_empty() {
                &node.track_ids
            } else {
                &child_siblings
            };
            for child in &node.children {
                draw_library_node(app, action, ui, tokens, child, sibs, force_open);
            }
        });
    }
}

pub(crate) fn show_album_list(
    app: &mut RustbarApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    let pane_rect = ui.available_rect_before_wrap();
    block_library_os_drop(ui, action, pane_rect, tokens.danger);
    ui.horizontal(|ui| {
        ui.label("View:");
        let mut selected_mode = app.library_view_mode;
        egui::ComboBox::from_id_salt("library_view_mode")
            .selected_text(selected_mode.label())
            .width((ui.available_width() - 8.0).clamp(110.0, 200.0))
            .show_ui(ui, |ui| {
                for mode in LibraryViewMode::ALL {
                    if ui
                        .selectable_value(&mut selected_mode, mode, mode.label())
                        .changed()
                    {
                        action.library_view_mode = Some(mode);
                    }
                }
            });
    });

    ui.horizontal(|ui| {
        ui.label("Filter:");
        ui.add_sized(
            [(ui.available_width() - 32.0).max(60.0), 22.0],
            egui::TextEdit::singleline(&mut app.library_search_query)
                .hint_text("Filter files/folders (%artist% HAS ... or text)"),
        );
        if clear_icon_button(ui, "Clear Library Filter").clicked() {
            app.library_search_query.clear();
        }
    });
    ui.separator();

    let tree = Arc::clone(&app.cached_album_tree);
    let q_trim = app.library_search_query.trim();
    let filtering = !q_trim.is_empty();
    let nodes_arc: Arc<Vec<LibraryTreeNode>> = if filtering {
        let tree_ptr = Arc::as_ptr(&tree) as usize;
        let tree_len = tree.len();
        if app.library_tree_cache.tree_ptr != tree_ptr
            || app.library_tree_cache.tree_len != tree_len
            || app.library_tree_cache.query != q_trim
        {
            let filtered = filter_library_tree(&tree, q_trim, &app.tracks, &app.track_index);
            app.library_tree_cache.tree_ptr = tree_ptr;
            app.library_tree_cache.tree_len = tree_len;
            app.library_tree_cache.query = q_trim.to_string();
            app.library_tree_cache.nodes = Arc::new(filtered);
        }
        Arc::clone(&app.library_tree_cache.nodes)
    } else {
        tree
    };
    let nodes: &[LibraryTreeNode] = &nodes_arc;

    let all_ids = Arc::clone(&app.cached_all_library_ids);
    egui::ScrollArea::vertical().show(ui, |ui| {
        let all_selected = app.selected_library_key.is_none();
        let all_resp = ui.add(
            egui::Button::selectable(all_selected, format!("All Music ({})", all_ids.len()))
                .sense(Sense::click_and_drag()),
        );
        if all_resp.clicked() {
            action.select_library_node = Some((None, None));
        }
        if all_resp.double_clicked() && !all_ids.is_empty() {
            action.play_library_tracks = Some((all_ids.as_ref().clone(), None));
        }
        if all_resp.drag_started() {
            all_resp.dnd_set_drag_payload(DragTracksPayload {
                source_playlist_idx: None,
                track_ids: all_ids.as_ref().clone(),
                label: "All Music".into(),
            });
        }
        all_resp.context_menu(|ui| {
            draw_library_playlist_menu(
                ui,
                action,
                &app.playlists,
                app.active_playlist_idx,
                "All Music",
                all_ids.as_ref().clone(),
                None,
            );
        });

        for node in nodes {
            draw_library_node(app, action, ui, tokens, node, &all_ids, filtering);
        }
    });
}

