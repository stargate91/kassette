mod albums;
mod artists;

pub(crate) use albums::AlbumGridCache;
pub(crate) use artists::ArtistGridCache;

use crate::KassetteApp;
use crate::i18n::{t, tf};
use crate::icons::{IconKind, contrast_ink, paint_icon};
use crate::panes::{PendingAction, block_library_os_drop, os_image_drop_state};
use crate::album_cards::{AlbumSortMode, ArtistSortMode, GridEntityMode};
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
use crate::widgets::{pane_pill_button, search_filter_input};
use eframe::egui;
use egui::{Pos2, Rect, RichText, Sense, Stroke, Vec2};

pub(crate) fn show_album_grid(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    let pane_rect = ui.available_rect_before_wrap();
    let (img_hovered, img_dropped) = os_image_drop_state(ui, &app.os_drop_frame);
    if app.browser.grid_mode == GridEntityMode::Albums || (!img_hovered && img_dropped.is_empty()) {
        block_library_os_drop(ui, &app.os_drop_frame, action, pane_rect, tokens.danger);
    }
    app.ensure_album_cards();

    ui.horizontal_wrapped(|ui| {
        for mode in GridEntityMode::ALL {
            if pane_pill_button(ui, mode.label(), app.browser.grid_mode == mode, tokens).clicked() {
                app.browser.grid_mode = mode;
            }
        }

        match app.browser.grid_mode {
            GridEntityMode::Albums => {
                egui::ComboBox::from_id_salt("album_grid_sort")
                    .selected_text(app.browser.album_grid_sort.label())
                    .width(130.0)
                    .show_ui(ui, |ui| {
                        for mode in AlbumSortMode::ALL {
                            if ui
                                .selectable_label(app.browser.album_grid_sort == mode, mode.label())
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
                    .width(130.0)
                    .show_ui(ui, |ui| {
                        for mode in ArtistSortMode::ALL {
                            if ui
                                .selectable_label(app.browser.artist_grid_sort == mode, mode.label())
                                .clicked()
                            {
                                app.browser.artist_grid_sort = mode;
                            }
                        }
                    });
            }
        }

        let filter_w = (ui.available_width() * 0.34).clamp(110.0, 210.0);
        let search_sr = search_filter_input(
            ui,
            "album_grid_filter",
            &mut app.browser.search_query,
            t("library.grid_filter_hint"),
            filter_w,
            false,
            t("library.clear_grid_filter_tip"),
            &tokens,
        );
        if search_sr.cleared {
            app.browser.applied_search_query.clear();
            app.browser.pending_filter_at = None;
        } else if search_sr.changed {
            if app.catalog.tracks.len() > 1500 {
                app.browser.pending_filter_at =
                    Some(std::time::Instant::now() + std::time::Duration::from_millis(100));
            } else {
                app.browser.applied_search_query = app.browser.search_query.clone();
                app.browser.pending_filter_at = None;
            }
        }

        if app.playlist.album_filter.is_some()
            && pane_pill_button(ui, t("library.show_all"), true, tokens).clicked()
        {
            action.library.album_filter = Some(None);
        }

        let count_lbl = match app.browser.grid_mode {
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
        };
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(count_lbl).small().color(tokens.text_muted));
        });
    });
    ui.separator();

    match app.browser.grid_mode {
        GridEntityMode::Albums => albums::render_album_cards_grid(app, action, tokens, ui),
        GridEntityMode::AlbumArtists | GridEntityMode::Artists => {
            artists::render_artist_cards_grid(app, action, tokens, ui)
        }
    }
}

pub(super) fn draw_virtual_card_grid(
    ui: &mut egui::Ui,
    id_salt: &str,
    item_count: usize,
    mut draw_item: impl FnMut(&mut egui::Ui, usize, f32, f32, f32),
) {
    let avail_w = ui.available_width().max(110.0);
    let gap = 10.0;
    let cols = ((avail_w + gap) / (156.0 + gap)).floor().max(1.0) as usize;
    let card_w = ((avail_w - gap * (cols as f32 - 1.0) - 10.0) / cols as f32).max(96.0);
    let art_side = card_w - 12.0;
    let small_h = ui.text_style_height(&egui::TextStyle::Small);
    let card_h = art_side + (small_h * 2.0 + 14.0).max(50.0);
    let num_rows = item_count.div_ceil(cols);

    egui::ScrollArea::vertical()
        .id_salt(id_salt)
        .auto_shrink([false, false])
        .show_rows_kassette(ui, card_h + gap, num_rows, |ui, row_range| {
            for r in row_range {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    let start = r * cols;
                    let end = (start + cols).min(item_count);
                    for idx in start..end {
                        draw_item(ui, idx, card_w, card_h, art_side);
                    }
                });
                ui.add_space(gap);
            }
        });
}

pub(super) fn allocate_card_shell(
    ui: &mut egui::Ui,
    tokens: ThemeTokens,
    card_w: f32,
    card_h: f32,
    art_side: f32,
    is_selected: bool,
) -> (Rect, Rect, egui::Response, bool) {
    let (card_rect, resp) =
        ui.allocate_exact_size(Vec2::new(card_w, card_h), Sense::click_and_drag());
    let hovered = resp.hovered() || ui.rect_contains_pointer(card_rect);

    let bg = if is_selected {
        tokens.accent_soft
    } else if hovered {
        tokens.bg_elevated
    } else {
        tokens.bg_surface
    };
    let border = if is_selected {
        Stroke::new(1.5, tokens.accent)
    } else if hovered {
        Stroke::new(1.0, tokens.accent.gamma_multiply(0.45))
    } else {
        Stroke::new(1.0, tokens.border_subtle)
    };

    let p = ui.painter_at(card_rect);
    p.rect_filled(card_rect, 7.0, bg);
    p.rect_stroke(card_rect, 7.0, border, egui::StrokeKind::Inside);

    let art_rect = Rect::from_min_size(card_rect.min + Vec2::splat(6.0), Vec2::splat(art_side));
    (card_rect, art_rect, resp, hovered)
}

pub(super) fn draw_card_hover_actions(
    ui: &mut egui::Ui,
    art_rect: Rect,
    id_salt: (&str, &str),
    tokens: ThemeTokens,
    play_tip: &str,
    queue_tip: &str,
) -> (bool, bool) {
    let op = ui.painter_at(art_rect);
    let play_r = Rect::from_min_size(
        Pos2::new(art_rect.right() - 32.0, art_rect.bottom() - 32.0),
        Vec2::splat(26.0),
    );
    let q_r = Rect::from_min_size(
        Pos2::new(play_r.left() - 28.0, art_rect.bottom() - 32.0),
        Vec2::splat(24.0),
    );

    let play_resp = ui.interact(play_r, ui.scope_id().with(("play", id_salt)), Sense::click());
    let q_resp = ui.interact(q_r, ui.scope_id().with(("queue", id_salt)), Sense::click());

    op.rect_filled(
        play_r,
        13.0,
        if play_resp.hovered() {
            tokens.accent.gamma_multiply(1.15)
        } else {
            tokens.accent
        },
    );
    paint_icon(
        &op,
        play_r.shrink(5.0),
        IconKind::Play,
        contrast_ink(tokens.accent),
    );

    op.rect_filled(q_r, 12.0, tokens.bg_elevated.gamma_multiply(0.92));
    op.rect_stroke(
        q_r,
        12.0,
        Stroke::new(1.0, tokens.border_subtle),
        egui::StrokeKind::Inside,
    );
    paint_icon(
        &op,
        q_r.shrink(5.0),
        IconKind::Queue,
        if q_resp.hovered() {
            tokens.accent
        } else {
            tokens.text_primary
        },
    );

    let play_clicked = play_resp.on_hover_text(play_tip).clicked();
    let queue_clicked = q_resp.on_hover_text(queue_tip).clicked();
    (play_clicked, queue_clicked)
}

