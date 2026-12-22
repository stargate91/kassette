use crate::KassetteApp;
use crate::icons::{IconKind, paint_icon};
use crate::library_tree::format_library_track_tooltip;
use crate::panes::{
    DragTracksPayload, PendingAction, block_library_os_drop, draw_library_playlist_menu,
};
use crate::state::{LibraryTreeNode, LibraryViewMode, filter_library_tree};
use crate::theme::ThemeTokens;
use crate::widgets::clear_icon_button;
use eframe::egui;
use egui::{RichText, Sense};
use rb_core::TrackId;
use std::collections::BTreeSet;
use std::sync::Arc;

#[derive(Clone)]
pub(crate) enum NodePath {
    Inline { len: u8, buf: [usize; 8] },
    Heap(Vec<usize>),
}

impl NodePath {
    fn from_slice(indices: &[usize]) -> Self {
        if indices.len() <= 8 {
            let mut buf = [0_usize; 8];
            buf[..indices.len()].copy_from_slice(indices);
            Self::Inline {
                len: indices.len() as u8,
                buf,
            }
        } else {
            Self::Heap(indices.to_vec())
        }
    }

    fn as_slice(&self) -> &[usize] {
        match self {
            Self::Inline { len, buf } => &buf[..*len as usize],
            Self::Heap(v) => v.as_slice(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct FlatLibraryRow {
    pub(crate) depth: usize,
    pub(crate) indices: NodePath,
    pub(crate) sibling_ids: Arc<Vec<TrackId>>,
}

#[derive(Default)]
pub(crate) struct LibraryTreeCache {
    pub(crate) tree_ptr: usize,
    pub(crate) tree_len: usize,
    pub(crate) query: String,
    pub(crate) nodes: Arc<Vec<LibraryTreeNode>>,
    pub(crate) expanded_keys: BTreeSet<String>,
    pub(crate) flat_tree_ptr: usize,
    pub(crate) flat_tree_len: usize,
    pub(crate) flat_force_open: bool,
    pub(crate) flat_dirty: bool,
    pub(crate) flat_rows: Vec<FlatLibraryRow>,
}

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
        if ui.button("Play").clicked() {
            action.library.play_library_tracks = Some((play_ids, start_tid));
            ui.close();
            return;
        }
        if ui.button("Add to Playback Queue").clicked() {
            action.queue.queue_add = Some((node.track_ids.as_ref().clone(), false));
            ui.close();
            return;
        }
        if ui.button("Queue Next").clicked() {
            action.queue.queue_add = Some((node.track_ids.as_ref().clone(), true));
            ui.close();
            return;
        }
        ui.separator();
        for (kind, txt) in [
            (
                crate::panes::AlbumContextAction::AddToCurrent,
                "Add to Current Playlist",
            ),
            (
                crate::panes::AlbumContextAction::SendToCurrent,
                "Send to Current Playlist",
            ),
            (
                crate::panes::AlbumContextAction::SendToNew,
                "Send to New Playlist",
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
            ui.menu_button("Send to Playlist", |ui| {
                for (p_idx, pl) in app.playlist.playlists.iter().enumerate() {
                    if pl.auto_query.is_none() {
                        let item_label = if p_idx == app.playlist.active_idx {
                            format!("{} (Current)", pl.name)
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

fn flatten_nodes_into(
    nodes: &[LibraryTreeNode],
    depth: usize,
    prefix: &mut Vec<usize>,
    sibling_ids: &Arc<Vec<TrackId>>,
    expanded: &BTreeSet<String>,
    force_open: bool,
    out: &mut Vec<FlatLibraryRow>,
) {
    for (idx, node) in nodes.iter().enumerate() {
        prefix.push(idx);
        out.push(FlatLibraryRow {
            depth,
            indices: NodePath::from_slice(prefix),
            sibling_ids: Arc::clone(sibling_ids),
        });
        if !node.children.is_empty() && (force_open || expanded.contains(&node.key)) {
            let child_siblings: Vec<TrackId> =
                node.children.iter().filter_map(|c| c.track_id).collect();
            let sibs = if child_siblings.is_empty() {
                Arc::clone(&node.track_ids)
            } else {
                Arc::new(child_siblings)
            };
            flatten_nodes_into(
                &node.children,
                depth + 1,
                prefix,
                &sibs,
                expanded,
                force_open,
                out,
            );
        }
        prefix.pop();
    }
}

fn resolve_node<'a>(mut slice: &'a [LibraryTreeNode], indices: &[usize]) -> Option<&'a LibraryTreeNode> {
    let (&last, parents) = indices.split_last()?;
    for &idx in parents {
        slice = &slice.get(idx)?.children;
    }
    slice.get(last)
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
                ui.add(
                    egui::Button::selectable(is_selected, display)
                        .truncate()
                        .sense(Sense::click_and_drag()),
                )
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
            ui.add(
                egui::Button::selectable(is_selected, &row_label)
                    .truncate()
                    .sense(Sense::click_and_drag()),
            )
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
    block_library_os_drop(ui, action, pane_rect, tokens.danger);
    ui.horizontal(|ui| {
        ui.label("View:");
        let mut selected_mode = app.browser.view_mode;
        egui::ComboBox::from_id_salt("library_view_mode")
            .selected_text(selected_mode.label())
            .width((ui.available_width() - 8.0).clamp(110.0, 200.0))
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

    ui.horizontal(|ui| {
        ui.label("Filter:");
        let resp = ui
            .add_sized(
                [(ui.available_width() - 32.0).max(60.0), 22.0],
                egui::TextEdit::singleline(&mut app.browser.search_query)
                    .id(egui::Id::unique("library_tree_filter"))
                    .hint_text("Filter library..."),
            )
            .on_hover_text("Filter by text or titleformat query (e.g. %artist% HAS ...)");
        if resp.changed() {
            if app.catalog.tracks.len() > 1500 {
                app.browser.pending_filter_at =
                    Some(std::time::Instant::now() + std::time::Duration::from_millis(100));
            } else {
                app.browser.applied_search_query = app.browser.search_query.clone();
                app.browser.pending_filter_at = None;
            }
        }
        if clear_icon_button(ui, "Clear Library Filter").clicked() {
            app.browser.search_query.clear();
            app.browser.applied_search_query.clear();
            app.browser.pending_filter_at = None;
        }
    });
    ui.separator();

    app.ensure_album_tree();
    let tree = Arc::clone(&app.catalog.cached_album_tree);
    let q_trim = app.browser.applied_search_query.trim();
    let filtering = !q_trim.is_empty();
    let nodes_arc: Arc<Vec<LibraryTreeNode>> = if filtering {
        let tree_ptr = Arc::as_ptr(&tree) as usize;
        let tree_len = tree.len();
        if app.browser.tree_cache.tree_ptr != tree_ptr
            || app.browser.tree_cache.tree_len != tree_len
            || app.browser.tree_cache.query != q_trim
        {
            let filtered =
                filter_library_tree(&tree, q_trim, &app.catalog.tracks, &app.catalog.track_index);
            app.browser.tree_cache.tree_ptr = tree_ptr;
            app.browser.tree_cache.tree_len = tree_len;
            app.browser.tree_cache.query = q_trim.to_string();
            app.browser.tree_cache.nodes = Arc::new(filtered);
            app.browser.tree_cache.flat_dirty = true;
        }
        Arc::clone(&app.browser.tree_cache.nodes)
    } else {
        tree
    };

    let all_ids = Arc::clone(&app.catalog.cached_all_library_ids);
    let nodes_ptr = Arc::as_ptr(&nodes_arc) as usize;
    let nodes_len = nodes_arc.len();
    if app.browser.tree_cache.flat_dirty
        || app.browser.tree_cache.flat_tree_ptr != nodes_ptr
        || app.browser.tree_cache.flat_tree_len != nodes_len
        || app.browser.tree_cache.flat_force_open != filtering
    {
        app.browser.tree_cache.flat_rows.clear();
        let mut prefix = Vec::with_capacity(6);
        flatten_nodes_into(
            &nodes_arc,
            0,
            &mut prefix,
            &all_ids,
            &app.browser.tree_cache.expanded_keys,
            filtering,
            &mut app.browser.tree_cache.flat_rows,
        );
        app.browser.tree_cache.flat_tree_ptr = nodes_ptr;
        app.browser.tree_cache.flat_tree_len = nodes_len;
        app.browser.tree_cache.flat_force_open = filtering;
        app.browser.tree_cache.flat_dirty = false;
    }

    let row_h = ui.spacing().interact_size.y.max(18.0);
    let total_rows = 1 + app.browser.tree_cache.flat_rows.len();
    let mut toggled_key: Option<String> = None;

    egui::ScrollArea::vertical()
        .id_salt("album_list_scroll")
        .auto_shrink([false, false])
        .show_rows(ui, row_h, total_rows, |ui, row_range| {
            for r in row_range {
                if r == 0 {
                    let all_selected = app.browser.selected_key.is_none();
                    let all_resp = ui.add(
                        egui::Button::selectable(
                            all_selected,
                            format!("All Music ({})", all_ids.len()),
                        )
                        .truncate()
                        .sense(Sense::click_and_drag()),
                    );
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
                            label: "All Music".into(),
                        });
                    }
                    all_resp.context_menu(|ui| {
                        draw_library_playlist_menu(
                            ui,
                            action,
                            &app.playlist.playlists,
                            app.playlist.active_idx,
                            "All Music",
                            all_ids.as_ref().clone(),
                            None,
                        );
                    });
                } else if let Some(flat_row) = app.browser.tree_cache.flat_rows.get(r - 1)
                    && let Some(node) = resolve_node(&nodes_arc, flat_row.indices.as_slice())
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
        if !app.browser.tree_cache.expanded_keys.remove(&key) {
            app.browser.tree_cache.expanded_keys.insert(key);
        }
        app.browser.tree_cache.flat_dirty = true;
    }
}
