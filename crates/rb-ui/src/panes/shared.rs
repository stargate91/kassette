use super::{AlbumContextAction, PaneKind, PendingAction};
use crate::i18n::{t, tf};
use crate::icons::{IconKind, icon_button};
use crate::os_drop::OsDropFrame;
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{Pos2, Rect, Vec2};
use rb_core::{Playlist, TrackId};

#[derive(Clone)]
pub(crate) struct DragTracksPayload {
    pub(crate) source_playlist_idx: Option<usize>,
    pub(crate) track_ids: Vec<TrackId>,
    pub(crate) label: String,
    /// Preferred name when dropped as a new playlist (`None` falls back to `Playlist N`).
    pub(crate) playlist_name: Option<String>,
}

pub(crate) fn rect_contains_os_pointer(
    ui: &egui::Ui,
    rect: Rect,
    os_pos: Option<Pos2>,
) -> bool {
    os_pos.is_some_and(|p| rect.contains(p)) || ui.rect_contains_pointer(rect)
}

/// Returns `(hovered_images, dropped_image_paths)` for OS file drags containing supported images.
pub(crate) fn os_image_drop_state(
    ui: &egui::Ui,
    os_drop: &OsDropFrame,
) -> (bool, Vec<std::path::PathBuf>) {
    let raw_img_hovered = ui.input(|i| {
        i.raw.hovered_files.iter().any(|f| {
            f.path
                .as_deref()
                .is_some_and(rb_library::artist_art::is_supported_image)
                || f.mime.starts_with("image/")
        })
    });
    let dropped: Vec<std::path::PathBuf> = os_drop
        .dropped_paths
        .iter()
        .filter(|p| rb_library::artist_art::is_supported_image(p))
        .cloned()
        .collect();
    let hovered = raw_img_hovered || (!dropped.is_empty() && os_drop.hovered);
    (hovered, dropped)
}

/// Rejects external OS file/folder/URL drops onto library panes.
pub(crate) fn block_library_os_drop(
    ui: &egui::Ui,
    os_drop: &OsDropFrame,
    action: &mut PendingAction,
    pane_rect: Rect,
    danger_col: egui::Color32,
) {
    if !rect_contains_os_pointer(ui, pane_rect, os_drop.cursor_pos) {
        return;
    }
    if os_drop.hovered {
        ui.painter().rect_stroke(
            pane_rect.shrink(1.0),
            4.0,
            egui::Stroke::new(2.0, danger_col),
            egui::StrokeKind::Inside,
        );
        ui.ctx().set_cursor_icon(egui::CursorIcon::NoDrop);
    }
    if !os_drop.dropped_paths.is_empty() || !os_drop.dropped_urls.is_empty() {
        action.library.reject_library_os_drop = true;
    }
}

/// Renders the shared Properties (`Alt+Enter`) context-menu item for Library selections.
pub(crate) fn draw_library_properties_menu_item(
    ui: &mut egui::Ui,
    action: &mut PendingAction,
    edit_tags_combo: Option<&crate::shortcuts::ShortcutCombo>,
    ids: Vec<TrackId>,
) {
    let lbl = if ids.len() > 1 {
        let count_s = ids.len().to_string();
        tf("ctx_menu.edit_tags_multi", &[("count", &count_s)])
    } else {
        t("ctx_menu.edit_tags_single").to_string()
    };
    let mut btn = egui::Button::new(lbl);
    if let Some(combo) = edit_tags_combo {
        btn = btn.shortcut_text(combo.display());
    }
    if ui.add_enabled(!ids.is_empty(), btn).clicked() {
        action.tools.open_properties_ids = Some(ids);
        ui.close();
    }
}

/// Shared context-menu section for playing, queueing, and sending library tracks to playlists.
pub(crate) fn draw_library_playlist_menu(
    ui: &mut egui::Ui,
    action: &mut PendingAction,
    playlists: &[Playlist],
    active_playlist_idx: usize,
    label: &str,
    ids: Vec<TrackId>,
    start_tid: Option<TrackId>,
) {
    if ui.button(t("ctx_menu.play")).clicked() {
        action.library.play_library_tracks = Some((ids.clone(), start_tid));
        ui.close();
    }
    ui.separator();
    for (kind, txt) in [
        (AlbumContextAction::AddToCurrent, t("ctx_menu.add_to_current_pl")),
        (AlbumContextAction::SendToCurrent, t("ctx_menu.send_to_current_pl")),
        (AlbumContextAction::SendToNew, t("ctx_menu.send_to_new_pl")),
    ] {
        if ui.button(txt).clicked() {
            action.library.library_node_context = Some((kind, label.to_string(), ids.clone()));
            ui.close();
        }
    }
    let has_manual_targets = playlists.iter().any(|pl| pl.auto_query.is_none());
    if has_manual_targets {
        ui.menu_button(t("ctx_menu.send_to_playlist"), |ui| {
            for (p_idx, pl) in playlists.iter().enumerate() {
                if pl.auto_query.is_none() {
                    let item_label = if p_idx == active_playlist_idx {
                        tf("ctx_menu.current_suffix", &[("name", &pl.name)])
                    } else {
                        pl.name.clone()
                    };
                    if ui.button(item_label).clicked() {
                        action.playlist.send_to_playlist = Some((p_idx, ids.clone()));
                        ui.close();
                    }
                }
            }
        });
    }
}

/// Renders the inline close icon button inside an existing header strip layout.
fn pane_close_icon(
    ui: &mut egui::Ui,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    kind: PaneKind,
) {
    let tooltip = tf("panes.close_pane_tip", &[("name", kind.label())]);
    if icon_button(
        ui,
        IconKind::Close,
        Vec2::splat(18.0),
        &tooltip,
        false,
        tokens.text_muted,
    )
    .clicked()
    {
        action.tools.close_pane = Some(kind);
    }
}

/// Renders a uniform pane header strip with wrapping left controls, an optional pinned
/// right-side close button, and a bottom divider.
pub(crate) fn pane_header_bar(
    ui: &mut egui::Ui,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    close_kind: Option<PaneKind>,
    add_contents: impl FnOnce(&mut egui::Ui, &mut PendingAction),
) {
    ui.horizontal(|ui| {
        ui.set_min_height(22.0);
        let close_reserve = if close_kind.is_some() { 22.0 } else { 0.0 };
        ui.allocate_ui_with_layout(
            Vec2::new((ui.available_width() - close_reserve).max(40.0), 22.0),
            egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true),
            |ui| {
                ui.set_min_height(22.0);
                // Keep ComboBoxes and compact header controls at the exact 22 px row height
                // of the adjacent playlist tab bar so divider lines stay horizontally aligned.
                let prev_pad_y = ui.spacing().button_padding.y;
                let prev_interact_y = ui.spacing().interact_size.y;
                ui.spacing_mut().button_padding.y = 2.0;
                ui.spacing_mut().interact_size.y = 22.0;
                add_contents(ui, action);
                ui.spacing_mut().button_padding.y = prev_pad_y;
                ui.spacing_mut().interact_size.y = prev_interact_y;
            },
        );
        if let Some(kind) = close_kind {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                pane_close_icon(ui, action, tokens, kind);
            });
        }
    });
    ui.separator();
}

/// Returns `true` when the primary or secondary mouse button was pressed inside `rect` on `ui`'s layer.
pub(crate) fn pointer_pressed_in_pane(ui: &egui::Ui, rect: egui::Rect) -> bool {
    let pressed_pos = ui.input(|i| {
        if i.pointer.primary_pressed() || i.pointer.secondary_pressed() {
            i.pointer.press_origin().or_else(|| i.pointer.latest_pos())
        } else {
            None
        }
    });
    pressed_pos.is_some_and(|p| rect.contains(p) && ui.ctx().layer_id_at(p) == Some(ui.layer_id()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{ThemeConfig, apply_theme};
    use crate::widgets::{pane_pill_button, search_filter_input};

    #[test]
    fn pane_header_bar_divider_aligns_with_playlist_tab_bar_divider() {
        let ctx = egui::Context::default();
        let tokens = apply_theme(&ctx, &ThemeConfig::default(), None);
        let mut left_sep_y = 0.0_f32;
        let mut right_sep_y = 0.0_f32;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 400.0),
                )),
                ..Default::default()
            },
            |ui| {
                let mut act = PendingAction::default();
                let mut q = String::new();
                ui.columns(2, |cols| {
                    pane_header_bar(&mut cols[0], &mut act, tokens, None, |ui, _| {
                        let _ = pane_pill_button(ui, "Tree", true, tokens);
                        let _ = pane_pill_button(ui, "Grid", false, tokens);
                        let _ = pane_pill_button(ui, "Facets", false, tokens);
                        ui.separator();
                        egui::ComboBox::from_id_salt("hdr_test_combo")
                            .selected_text("Folder Structure")
                            .width(150.0)
                            .show_ui(ui, |_| {});
                    });
                    left_sep_y = cols[0].cursor().top();

                    cols[1].horizontal_wrapped(|ui| {
                        let _ = ui.allocate_exact_size(Vec2::new(72.0, 22.0), egui::Sense::click());
                        let _ = ui.allocate_exact_size(Vec2::splat(22.0), egui::Sense::click());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let _ = pane_pill_button(ui, "Group Albums", false, tokens);
                            let _ = search_filter_input(
                                ui,
                                "hdr_test_search",
                                &mut q,
                                "Filter...",
                                150.0,
                                false,
                                "Clear",
                                &tokens,
                            );
                        });
                    });
                    cols[1].separator();
                    right_sep_y = cols[1].cursor().top();
                });
            },
        );
        out.textures_delta.clear();
        assert!(
            (left_sep_y - right_sep_y).abs() < 0.1,
            "left_sep_y={left_sep_y} != right_sep_y={right_sep_y}"
        );
    }
}

