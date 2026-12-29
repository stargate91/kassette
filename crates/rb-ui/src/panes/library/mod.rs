mod facets_view;
mod grid_view;
mod tree_view;

pub(crate) use grid_view::{
    AlbumGridCache, ArtistGridCache, collect_selected_grid_tracks, update_grid_selection,
};

use crate::SondeApp;
use crate::album_cards::{AlbumSortMode, ArtistSortMode, GridEntityMode};
use crate::i18n::{t, tf};
use crate::icons::{IconKind, paint_icon};
use crate::library_tree::LibraryViewMode;
use crate::library_views::{ActivePane, LibraryBrowserPaneMode};
use crate::modals::PrefTab;
use crate::panes::{
    DragTracksPayload, PendingAction, block_library_os_drop, os_image_drop_state,
    pane_header_bar, pointer_pressed_in_pane,
};
use crate::theme::ThemeTokens;
use crate::widgets::{pane_pill_button, search_filter_input};
use eframe::egui;
use egui::RichText;

pub(crate) fn show_library_pane(
    app: &mut SondeApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    let pane_rect = ui.available_rect_before_wrap();
    if pointer_pressed_in_pane(ui, pane_rect) {
        app.active_pane = ActivePane::Library;
    }
    let allow_image_drop = app.browser.pane_mode == LibraryBrowserPaneMode::Grid
        && app.browser.grid_mode != GridEntityMode::Albums;
    let (img_hovered, img_dropped) = os_image_drop_state(ui, &app.os_drop_frame);
    if !allow_image_drop || (!img_hovered && img_dropped.is_empty()) {
        block_library_os_drop(ui, &app.os_drop_frame, action, pane_rect, tokens.danger);
    }
    if app.browser.pane_mode == LibraryBrowserPaneMode::Tree
        && egui::DragAndDrop::payload::<DragTracksPayload>(ui.ctx())
            .is_some_and(|p| p.source_playlist_idx.is_some())
        && ui.rect_contains_pointer(pane_rect)
    {
        ui.painter().rect_stroke(
            pane_rect.shrink(1.0),
            4.0,
            egui::Stroke::new(2.0, tokens.danger),
            egui::StrokeKind::Inside,
        );
        ui.ctx().set_cursor_icon(egui::CursorIcon::NoDrop);
    }

    if app.browser.pane_mode == LibraryBrowserPaneMode::Grid {
        app.ensure_album_cards();
    } else if app.browser.pane_mode == LibraryBrowserPaneMode::Facets {
        app.ensure_facets();
    }

    pane_header_bar(ui, action, tokens, None, |ui, action| {
        for mode in LibraryBrowserPaneMode::ALL {
            if pane_pill_button(ui, mode.label(), app.browser.pane_mode == mode, tokens).clicked() {
                app.browser.pane_mode = mode;
            }
        }
        ui.separator();

        match app.browser.pane_mode {
            LibraryBrowserPaneMode::Tree => {
                let mut selected_mode = app.browser.view_mode;
                egui::ComboBox::from_id_salt("library_view_mode")
                    .selected_text(selected_mode.label())
                    .width((ui.available_width() - 8.0).clamp(60.0, 175.0))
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
            }
            LibraryBrowserPaneMode::Grid => {
                for mode in GridEntityMode::ALL {
                    if pane_pill_button(ui, mode.label(), app.browser.grid_mode == mode, tokens)
                        .clicked()
                    {
                        app.browser.grid_mode = mode;
                    }
                }
                match app.browser.grid_mode {
                    GridEntityMode::Albums => {
                        egui::ComboBox::from_id_salt("album_grid_sort")
                            .selected_text(app.browser.album_grid_sort.label())
                            .width(120.0)
                            .show_ui(ui, |ui| {
                                for mode in AlbumSortMode::ALL {
                                    if ui
                                        .selectable_label(
                                            app.browser.album_grid_sort == mode,
                                            mode.label(),
                                        )
                                        .clicked()
                                    {
                                        app.browser.album_grid_sort = mode;
                                    }
                                }
                            });
                    }
                    GridEntityMode::Artists => {
                        egui::ComboBox::from_id_salt("artist_grid_sort")
                            .selected_text(app.browser.artist_grid_sort.label())
                            .width(120.0)
                            .show_ui(ui, |ui| {
                                for mode in ArtistSortMode::ALL {
                                    if ui
                                        .selectable_label(
                                            app.browser.artist_grid_sort == mode,
                                            mode.label(),
                                        )
                                        .clicked()
                                    {
                                        app.browser.artist_grid_sort = mode;
                                    }
                                }
                            });
                    }
                }
            }
            LibraryBrowserPaneMode::Facets => {
                if app.facets.has_active_filter()
                    && pane_pill_button(ui, t("facets.reset_all"), true, tokens).clicked()
                {
                    action.library.facet_reset = true;
                }
                ui.label(RichText::new(t("facets.help_tip")).small().weak());
            }
        }

        if app.browser.pane_mode != LibraryBrowserPaneMode::Facets
            && app.playlist.has_browse_filter()
            && pane_pill_button(ui, t("library.show_all"), true, tokens).clicked()
        {
            action.library.album_filter = Some(None);
            action.library.library_node_filter = Some(None);
        }
    });

    if app.browser.pane_mode != LibraryBrowserPaneMode::Facets {
        ui.horizontal(|ui| {
            let is_grid = app.browser.pane_mode == LibraryBrowserPaneMode::Grid;
            let count_lbl = if is_grid {
                Some(match app.browser.grid_mode {
                    GridEntityMode::Albums => {
                        let c = app.views.album_cards.data.len().to_string();
                        tf("library.albums_count", &[("count", &c)])
                    }
                    GridEntityMode::Artists => {
                        let c = app.views.track_artist_cards.len().to_string();
                        tf("library.artists_count", &[("count", &c)])
                    }
                })
            } else {
                None
            };
            let right_reserve = if count_lbl.is_some() { 110.0 } else { 0.0 };
            let filter_w = (ui.available_width() - right_reserve).max(80.0);
            let hint = if is_grid {
                t("library.grid_filter_hint")
            } else {
                t("library.filter_hint")
            };
            let clear_tip = if is_grid {
                t("library.clear_grid_filter_tip")
            } else {
                t("library.clear_filter_tip")
            };
            let sr = search_filter_input(
                ui,
                "library_browser_filter",
                &mut app.browser.search_query,
                hint,
                filter_w,
                false,
                clear_tip,
                &tokens,
            );
            if !is_grid {
                sr.response.on_hover_text(t("library.filter_tip"));
            }
            if sr.cleared {
                app.browser.applied_search_query.clear();
                app.browser.pending_filter_at = None;
            } else if sr.changed {
                if app.catalog.tracks.len() > 1500 {
                    app.browser.pending_filter_at =
                        Some(std::time::Instant::now() + std::time::Duration::from_millis(100));
                } else {
                    app.browser.applied_search_query = app.browser.search_query.clone();
                    app.browser.pending_filter_at = None;
                }
            }
            if let Some(lbl) = count_lbl {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(lbl).small().color(tokens.text_muted));
                });
            }
        });
        ui.separator();
    }

    match app.browser.pane_mode {
        LibraryBrowserPaneMode::Tree => tree_view::render_tree_view(app, action, tokens, ui),
        LibraryBrowserPaneMode::Grid => grid_view::render_grid_view(app, action, tokens, ui),
        LibraryBrowserPaneMode::Facets => facets_view::render_facets_view(app, action, tokens, ui),
    }
}

pub(super) fn draw_centered_empty_state(
    ui: &mut egui::Ui,
    tokens: ThemeTokens,
    icon: Option<IconKind>,
    show_spinner: bool,
    title: &str,
    subtitle: &str,
    action_label: Option<&str>,
) -> bool {
    let mut clicked = false;
    let avail = ui.available_rect_before_wrap();
    let est_h = if action_label.is_some() { 166.0 } else { 126.0 };
    let top_pad = ((avail.height() - est_h) * 0.42).max(10.0);
    let card_w = (avail.width() - 24.0).clamp(120.0, 296.0);
    let card_bg = if tokens.has_backdrop {
        egui::Color32::from_rgba_unmultiplied(
            tokens.bg_surface.r(),
            tokens.bg_surface.g(),
            tokens.bg_surface.b(),
            228,
        )
    } else {
        tokens.bg_elevated
    };
    ui.allocate_ui_with_layout(
        avail.size(),
        egui::Layout::top_down(egui::Align::Center),
        |ui| {
            ui.set_clip_rect(avail.intersect(ui.clip_rect()));
            ui.add_space(top_pad);
            egui::Frame::NONE
                .fill(card_bg)
                .stroke(egui::Stroke::new(1.0, tokens.border_subtle))
                .corner_radius(10.0)
                .inner_margin(egui::Margin::symmetric(18, 16))
                .show(ui, |ui| {
                    let inner_w = (card_w - 36.0).max(80.0);
                    ui.set_width(inner_w);
                    ui.vertical_centered(|ui| {
                        if show_spinner || icon.is_some() {
                            let (badge_rect, _) = ui.allocate_exact_size(
                                egui::vec2(36.0, 36.0),
                                egui::Sense::hover(),
                            );
                            ui.painter().circle_filled(
                                badge_rect.center(),
                                18.0,
                                tokens.accent_soft,
                            );
                            if show_spinner {
                                ui.put(
                                    badge_rect.shrink(7.0),
                                    egui::Spinner::new().size(20.0).color(tokens.accent),
                                );
                            } else if let Some(ico) = icon {
                                paint_icon(
                                    ui.painter(),
                                    badge_rect.shrink(9.0),
                                    ico,
                                    tokens.accent,
                                );
                            }
                            ui.add_space(10.0);
                        }
                        ui.add(
                            egui::Label::new(
                                RichText::new(title)
                                    .size(13.5)
                                    .strong()
                                    .color(tokens.text_primary),
                            )
                            .wrap(),
                        );
                        if !subtitle.is_empty() {
                            ui.add_space(4.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(subtitle).small().color(tokens.text_muted),
                                )
                                .wrap(),
                            );
                        }
                        if let Some(btn_lbl) = action_label {
                            ui.add_space(12.0);
                            if pane_pill_button(ui, btn_lbl, true, tokens).clicked() {
                                clicked = true;
                            }
                        }
                    });
                });
        },
    );
    clicked
}

pub(super) fn draw_library_empty_state(
    app: &SondeApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    if app.scanning {
        draw_centered_empty_state(
            ui,
            tokens,
            None,
            true,
            t("library.empty_scanning_title"),
            t("library.empty_scanning_sub"),
            None,
        );
        return;
    }
    let (title, subtitle) = if app.catalog.roots.is_empty() {
        (
            t("library.empty_no_folders_title"),
            t("library.empty_no_folders_sub"),
        )
    } else {
        (
            t("library.empty_no_tracks_title"),
            t("library.empty_no_tracks_sub"),
        )
    };
    if draw_centered_empty_state(
        ui,
        tokens,
        Some(IconKind::Disc),
        false,
        title,
        subtitle,
        Some(t("library.empty_open_prefs_btn")),
    ) {
        action.tools.open_prefs_tab = Some(PrefTab::Library);
    }
}

pub(super) fn draw_library_filter_empty_state(
    app: &mut SondeApp,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
    title: &str,
    can_clear_filter: bool,
) {
    let sub = if can_clear_filter {
        t("library.no_matching_filter_sub")
    } else {
        ""
    };
    let btn = can_clear_filter.then(|| t("library.clear_filter_btn"));
    if draw_centered_empty_state(
        ui,
        tokens,
        Some(IconKind::Search),
        false,
        title,
        sub,
        btn,
    ) {
        app.browser.search_query.clear();
        app.browser.applied_search_query.clear();
        app.browser.pending_filter_at = None;
    }
}

