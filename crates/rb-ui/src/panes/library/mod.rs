mod facets_view;
mod grid_view;
mod tree_view;

pub(crate) use grid_view::{AlbumGridCache, ArtistGridCache};

use crate::KassetteApp;
use crate::album_cards::{AlbumSortMode, ArtistSortMode, GridEntityMode};
use crate::i18n::{t, tf};
use crate::library_tree::LibraryViewMode;
use crate::library_views::LibraryBrowserPaneMode;
use crate::panes::{PendingAction, block_library_os_drop, os_image_drop_state, pane_header_bar};
use crate::theme::ThemeTokens;
use crate::widgets::{pane_pill_button, search_filter_input};
use eframe::egui;
use egui::RichText;

pub(crate) fn show_library_pane(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    let pane_rect = ui.available_rect_before_wrap();
    let allow_image_drop = app.browser.pane_mode == LibraryBrowserPaneMode::Grid
        && app.browser.grid_mode != GridEntityMode::Albums;
    let (img_hovered, img_dropped) = os_image_drop_state(ui, &app.os_drop_frame);
    if !allow_image_drop || (!img_hovered && img_dropped.is_empty()) {
        block_library_os_drop(ui, &app.os_drop_frame, action, pane_rect, tokens.danger);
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
                    GridEntityMode::AlbumArtists | GridEntityMode::Artists => {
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
            && app.playlist.album_filter.is_some()
            && pane_pill_button(ui, t("library.show_all"), true, tokens).clicked()
        {
            action.library.album_filter = Some(None);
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
                    GridEntityMode::AlbumArtists => {
                        let c = app.views.artist_cards.len().to_string();
                        tf("library.album_artists_count", &[("count", &c)])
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
        LibraryBrowserPaneMode::Facets => facets_view::render_facets_view(app, action, ui),
    }
}

