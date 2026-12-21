use crate::RustbarApp;
use crate::panes::{AlbumContextAction, DragTracksPayload, PendingAction};
use crate::state::{LibraryTreeNode, LibraryViewMode};
use crate::widgets::clear_icon_button;
use eframe::egui;
use egui::Sense;
use std::sync::Arc;

fn node_context_menu(
    action: &mut PendingAction,
    resp: &egui::Response,
    label: &str,
    node: &LibraryTreeNode,
) {
    resp.context_menu(|ui| {
        for (kind, txt) in [
            (AlbumContextAction::Play, "Play"),
            (AlbumContextAction::SendToCurrent, "Send to Current Playlist"),
            (AlbumContextAction::AddToCurrent, "Add to Current Playlist"),
            (AlbumContextAction::SendToNew, "Send to New Playlist"),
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
    });
}

fn draw_library_node(
    app: &RustbarApp,
    action: &mut PendingAction,
    ui: &mut egui::Ui,
    node: &LibraryTreeNode,
) {
    let is_selected = if let Some((ref art, ref alb_opt)) = node.filter_artist_album {
        app.album_filter.as_ref().is_some_and(|(a, b)| {
            a.eq_ignore_ascii_case(art) && b.as_deref() == alb_opt.as_deref()
        })
    } else {
        app.library_node_filter
            .as_ref()
            .is_some_and(|(lbl, ids)| lbl == &node.label && ids.len() == node.track_ids.len())
    };

    let row_label = format!("{} ({})", node.label, node.track_ids.len());
    if node.children.is_empty() {
        let resp = ui.horizontal(|ui| {
            ui.add_space(16.0);
            ui.add(egui::Button::selectable(is_selected, &row_label).sense(Sense::click_and_drag()))
        }).inner;
        if resp.clicked() {
            if let Some((ref art, ref alb_opt)) = node.filter_artist_album {
                action.album_filter = Some(Some((art.clone(), alb_opt.clone())));
            } else {
                action.library_node_filter =
                    Some(Some((node.label.clone(), node.track_ids.clone())));
            }
        }
        if resp.drag_started() {
            resp.dnd_set_drag_payload(DragTracksPayload {
                source_playlist_idx: None,
                track_ids: node.track_ids.clone(),
                label: node.label.clone(),
            });
        }
        node_context_menu(action, &resp, &node.label, node);
    } else {
        let state = egui::collapsing_header::CollapsingState::load_with_default_open(
            ui.ctx(),
            ui.make_persistent_id(&node.key),
            false,
        );
        let header_res = state.show_header(ui, |ui| {
            let resp = ui.add(
                egui::Button::selectable(is_selected, &row_label).sense(Sense::click_and_drag()),
            );
            if resp.clicked() {
                if let Some((ref art, ref alb_opt)) = node.filter_artist_album {
                    action.album_filter = Some(Some((art.clone(), alb_opt.clone())));
                } else {
                    action.library_node_filter =
                        Some(Some((node.label.clone(), node.track_ids.clone())));
                }
            }
            if resp.drag_started() {
                resp.dnd_set_drag_payload(DragTracksPayload {
                    source_playlist_idx: None,
                    track_ids: node.track_ids.clone(),
                    label: node.label.clone(),
                });
            }
            node_context_menu(action, &resp, &node.label, node);
        });
        header_res.body(|ui| {
            for child in &node.children {
                draw_library_node(app, action, ui, child);
            }
        });
    }
}

pub(crate) fn show_album_list(
    app: &mut RustbarApp,
    action: &mut PendingAction,
    ui: &mut egui::Ui,
) {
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
        let resp = ui.add_sized(
            [(ui.available_width() - 32.0).max(60.0), 22.0],
            egui::TextEdit::singleline(&mut app.search_query)
                .hint_text("Query (%artist% HAS ... or text)"),
        );
        if app.focus_search_requested {
            resp.request_focus();
            app.focus_search_requested = false;
        }
        if resp.changed() {
            action.rebuild_filter = true;
        }
        if clear_icon_button(ui, "Clear Filter (Esc)").clicked() {
            app.search_query.clear();
            action.album_filter = Some(None);
            action.library_node_filter = Some(None);
        }
    });
    ui.separator();

    let tree = Arc::clone(&app.cached_album_tree);
    egui::ScrollArea::vertical().show(ui, |ui| {
        let all_selected = app.album_filter.is_none() && app.library_node_filter.is_none();
        let all_resp = ui.add(
            egui::Button::selectable(all_selected, format!("All Music ({})", app.tracks.len()))
                .sense(Sense::click_and_drag()),
        );
        if all_resp.clicked() {
            action.album_filter = Some(None);
            action.library_node_filter = Some(None);
        }
        if all_resp.drag_started() {
            let ids: Vec<_> = app.tracks.iter().map(|t| t.id).collect();
            all_resp.dnd_set_drag_payload(DragTracksPayload {
                source_playlist_idx: None,
                track_ids: ids,
                label: "All Music".into(),
            });
        }

        for node in tree.iter() {
            draw_library_node(app, action, ui, node);
        }
    });
}

