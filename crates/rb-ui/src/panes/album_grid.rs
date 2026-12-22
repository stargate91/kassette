use crate::KassetteApp;
use crate::backdrop::compute_cover_uv;
use crate::icons::{IconKind, contrast_ink, paint_icon};
use crate::panes::{
    AlbumContextAction, DragTracksPayload, PendingAction, block_library_os_drop,
    draw_library_playlist_menu, os_image_drop_state,
};
use crate::state::{AlbumCard, AlbumSortMode, ArtistCard, ArtistSortMode, GridEntityMode};
use crate::theme::ThemeTokens;
use crate::widgets::clear_icon_button;
use eframe::egui;
use egui::{Align2, FontId, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use rb_core::format_duration_ms;
use std::sync::Arc;

#[derive(Default)]
pub(crate) struct AlbumGridCache {
    pub(crate) cards_ptr: usize,
    pub(crate) cards_len: usize,
    pub(crate) query: String,
    pub(crate) sort_mode: AlbumSortMode,
    pub(crate) indices: Arc<Vec<usize>>,
}

#[derive(Default)]
pub(crate) struct ArtistGridCache {
    pub(crate) cards_ptr: usize,
    pub(crate) cards_len: usize,
    pub(crate) query: String,
    pub(crate) sort_mode: ArtistSortMode,
    pub(crate) indices: Arc<Vec<usize>>,
}

pub(crate) fn show_album_grid(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    let pane_rect = ui.available_rect_before_wrap();
    let (img_hovered, img_dropped) = os_image_drop_state(ui);
    if app.browser.grid_mode == GridEntityMode::Albums || (!img_hovered && img_dropped.is_empty()) {
        block_library_os_drop(ui, action, pane_rect, tokens.danger);
    }
    app.ensure_album_cards();

    ui.horizontal_wrapped(|ui| {
        for mode in GridEntityMode::ALL {
            if ui
                .selectable_label(app.browser.grid_mode == mode, mode.label())
                .clicked()
            {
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
            GridEntityMode::Artists => {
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

        let filter_w = (ui.available_width() * 0.32).clamp(80.0, 190.0);
        let search_resp = ui.add_sized(
            [filter_w, 22.0],
            egui::TextEdit::singleline(&mut app.browser.search_query)
                .id(egui::Id::unique("album_grid_filter"))
                .hint_text("Filter albums / artists..."),
        );
        if search_resp.changed() {
            if app.catalog.tracks.len() > 1500 {
                app.browser.pending_filter_at =
                    Some(std::time::Instant::now() + std::time::Duration::from_millis(100));
            } else {
                app.browser.applied_search_query = app.browser.search_query.clone();
                app.browser.pending_filter_at = None;
            }
        }
        if !app.browser.search_query.trim().is_empty()
            && clear_icon_button(ui, "Clear Grid Filter").clicked()
        {
            app.browser.search_query.clear();
            app.browser.applied_search_query.clear();
            app.browser.pending_filter_at = None;
        }

        if app.playlist.album_filter.is_some() && ui.small_button("Show All").clicked() {
            action.library.album_filter = Some(None);
        }

        let count_lbl = match app.browser.grid_mode {
            GridEntityMode::Albums => format!("{} albums", app.catalog.cached_album_cards.len()),
            GridEntityMode::Artists => format!("{} artists", app.catalog.cached_artist_cards.len()),
        };
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(count_lbl).small().color(tokens.text_muted));
        });
    });
    ui.separator();

    match app.browser.grid_mode {
        GridEntityMode::Albums => render_album_cards_grid(app, action, tokens, ui),
        GridEntityMode::Artists => render_artist_cards_grid(app, action, tokens, ui),
    }
}

fn render_album_cards_grid(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    let cards_arc = Arc::clone(&app.catalog.cached_album_cards);
    let cards_ptr = Arc::as_ptr(&cards_arc) as usize;
    let cards_len = cards_arc.len();
    let q_trimmed = app.browser.applied_search_query.trim();
    if app.browser.album_grid_cache.cards_ptr != cards_ptr
        || app.browser.album_grid_cache.cards_len != cards_len
        || app.browser.album_grid_cache.sort_mode != app.browser.album_grid_sort
        || app.browser.album_grid_cache.query != q_trimmed
    {
        let q = q_trimmed.to_ascii_lowercase();
        let mut built: Vec<usize> = cards_arc
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                if q.is_empty() || q.starts_with('%') {
                    return true;
                }
                c.artist_lower.contains(&q)
                    || c.album_lower.contains(&q)
                    || c.year.contains(&q)
            })
            .map(|(i, _)| i)
            .collect();
        sort_album_indices(&cards_arc, &mut built, app.browser.album_grid_sort);
        app.browser.album_grid_cache.cards_ptr = cards_ptr;
        app.browser.album_grid_cache.cards_len = cards_len;
        app.browser.album_grid_cache.sort_mode = app.browser.album_grid_sort;
        app.browser.album_grid_cache.query = q_trimmed.to_string();
        app.browser.album_grid_cache.indices = Arc::new(built);
    }
    let indices = Arc::clone(&app.browser.album_grid_cache.indices);

    if indices.is_empty() {
        ui.centered_and_justified(|ui| {
            ui.label(RichText::new("No matching albums.").color(tokens.text_muted));
        });
        return;
    }

    draw_virtual_card_grid(
        ui,
        "album_grid_scroll",
        indices.len(),
        |ui, idx, card_w, card_h, art_side| {
            let card = &cards_arc[indices[idx]];
            draw_album_card(app, action, tokens, ui, card, card_w, card_h, art_side);
        },
    );
}

fn render_artist_cards_grid(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    let cards_arc = Arc::clone(&app.catalog.cached_artist_cards);
    let cards_ptr = Arc::as_ptr(&cards_arc) as usize;
    let cards_len = cards_arc.len();
    let q_trimmed = app.browser.applied_search_query.trim();
    if app.browser.artist_grid_cache.cards_ptr != cards_ptr
        || app.browser.artist_grid_cache.cards_len != cards_len
        || app.browser.artist_grid_cache.sort_mode != app.browser.artist_grid_sort
        || app.browser.artist_grid_cache.query != q_trimmed
    {
        let q = q_trimmed.to_ascii_lowercase();
        let mut built: Vec<usize> = cards_arc
            .iter()
            .enumerate()
            .filter(|(_, c)| q.is_empty() || q.starts_with('%') || c.artist_lower.contains(&q))
            .map(|(i, _)| i)
            .collect();
        sort_artist_indices(&cards_arc, &mut built, app.browser.artist_grid_sort);
        app.browser.artist_grid_cache.cards_ptr = cards_ptr;
        app.browser.artist_grid_cache.cards_len = cards_len;
        app.browser.artist_grid_cache.sort_mode = app.browser.artist_grid_sort;
        app.browser.artist_grid_cache.query = q_trimmed.to_string();
        app.browser.artist_grid_cache.indices = Arc::new(built);
    }
    let indices = Arc::clone(&app.browser.artist_grid_cache.indices);

    if indices.is_empty() {
        ui.centered_and_justified(|ui| {
            ui.label(RichText::new("No matching artists.").color(tokens.text_muted));
        });
        return;
    }

    draw_virtual_card_grid(
        ui,
        "artist_grid_scroll",
        indices.len(),
        |ui, idx, card_w, card_h, art_side| {
            let card = &cards_arc[indices[idx]];
            draw_artist_card(app, action, tokens, ui, card, card_w, card_h, art_side);
        },
    );
}

fn draw_virtual_card_grid(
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
        .show_rows(ui, card_h + gap, num_rows, |ui, row_range| {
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

fn allocate_card_shell(
    ui: &mut egui::Ui,
    tokens: ThemeTokens,
    card_w: f32,
    card_h: f32,
    art_side: f32,
    is_selected: bool,
) -> (Rect, Rect, egui::Response, bool) {
    let (card_rect, resp) = ui.allocate_exact_size(Vec2::new(card_w, card_h), Sense::click_and_drag());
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

fn draw_card_hover_actions(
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
    paint_icon(&op, play_r.shrink(5.0), IconKind::Play, contrast_ink(tokens.accent));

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

pub(crate) fn sort_album_indices(cards: &[AlbumCard], indices: &mut [usize], mode: AlbumSortMode) {
    indices.sort_by(|&a, &b| {
        let ca = &cards[a];
        let cb = &cards[b];
        match mode {
            AlbumSortMode::Artist => ca
                .artist_lower
                .cmp(&cb.artist_lower)
                .then_with(|| ca.year.cmp(&cb.year))
                .then_with(|| ca.album_lower.cmp(&cb.album_lower)),
            AlbumSortMode::Album => ca
                .album_lower
                .cmp(&cb.album_lower)
                .then_with(|| ca.artist_lower.cmp(&cb.artist_lower)),
            AlbumSortMode::YearDesc => cb
                .year
                .cmp(&ca.year)
                .then_with(|| ca.artist_lower.cmp(&cb.artist_lower)),
            AlbumSortMode::RecentlyAdded => cb
                .added_max
                .cmp(&ca.added_max)
                .then_with(|| ca.album_lower.cmp(&cb.album_lower)),
            AlbumSortMode::MostPlayed => cb
                .play_count_sum
                .cmp(&ca.play_count_sum)
                .then_with(|| ca.album_lower.cmp(&cb.album_lower)),
        }
    });
}

pub(crate) fn sort_artist_indices(
    cards: &[ArtistCard],
    indices: &mut [usize],
    mode: ArtistSortMode,
) {
    indices.sort_by(|&a, &b| {
        let ca = &cards[a];
        let cb = &cards[b];
        match mode {
            ArtistSortMode::Name => ca.artist_lower.cmp(&cb.artist_lower),
            ArtistSortMode::MostPlayed => cb
                .play_count_sum
                .cmp(&ca.play_count_sum)
                .then_with(|| ca.artist_lower.cmp(&cb.artist_lower)),
            ArtistSortMode::MostAlbums => cb
                .album_count
                .cmp(&ca.album_count)
                .then_with(|| cb.track_ids.len().cmp(&ca.track_ids.len()))
                .then_with(|| ca.artist_lower.cmp(&cb.artist_lower)),
            ArtistSortMode::MostTracks => cb
                .track_ids
                .len()
                .cmp(&ca.track_ids.len())
                .then_with(|| ca.artist_lower.cmp(&cb.artist_lower)),
            ArtistSortMode::RecentlyAdded => cb
                .added_max
                .cmp(&ca.added_max)
                .then_with(|| ca.artist_lower.cmp(&cb.artist_lower)),
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_album_card(
    app: &KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
    card: &AlbumCard,
    card_w: f32,
    card_h: f32,
    art_side: f32,
) {
    let is_selected = app.playlist.album_filter.as_ref().is_some_and(|(a, alb)| {
        a.eq_ignore_ascii_case(&card.artist)
            && alb
                .as_deref()
                .is_some_and(|x| x.eq_ignore_ascii_case(&card.album))
    });
    let (card_rect, art_rect, resp, hovered) =
        allocate_card_shell(ui, tokens, card_w, card_h, art_side, is_selected);

    let thumb_id = app.get_track(card.sample_track_id).and_then(|t| {
        app.artwork_cache
            .borrow_mut()
            .get_or_request_thumb_for_track(t)
            .map(|(id, _)| id)
    });

    if let Some(tex_id) = thumb_id {
        ui.put(
            art_rect,
            egui::Image::new((tex_id, art_rect.size())).corner_radius(5.0),
        );
    } else {
        let p = ui.painter_at(art_rect);
        p.rect_filled(art_rect, 5.0, tokens.bg_canvas);
        paint_icon(&p, art_rect.shrink(art_side * 0.28), IconKind::Disc, tokens.text_muted);
    }

    let mut overlay_clicked = false;
    if hovered {
        let (play_clicked, queue_clicked) = draw_card_hover_actions(
            ui,
            art_rect,
            (&card.artist, &card.album),
            tokens,
            "Play Album",
            "Add Album to Queue",
        );
        if play_clicked {
            action.library.album_context = Some((
                AlbumContextAction::Play,
                card.artist.clone(),
                Some(card.album.clone()),
            ));
            overlay_clicked = true;
        } else if queue_clicked {
            action.queue.queue_add = Some((card.track_ids.clone(), false));
            overlay_clicked = true;
        }
    }

    let text_rect = Rect::from_min_max(
        Pos2::new(card_rect.left() + 7.0, art_rect.bottom() + 5.0),
        Pos2::new(card_rect.right() - 7.0, card_rect.bottom() - 4.0),
    );
    let mut text_ui = ui.new_child(egui::UiBuilder::new().max_rect(text_rect));
    text_ui.spacing_mut().item_spacing.y = 1.0;
    text_ui.add(
        egui::Label::new(
            RichText::new(&card.album)
                .strong()
                .small()
                .color(if is_selected {
                    tokens.accent
                } else {
                    tokens.text_primary
                }),
        )
        .truncate(),
    );
    text_ui.add(
        egui::Label::new(RichText::new(&card.sub_label).small().color(tokens.text_muted))
            .truncate(),
    );

    if !overlay_clicked {
        if resp.double_clicked() {
            action.library.album_context = Some((
                AlbumContextAction::Play,
                card.artist.clone(),
                Some(card.album.clone()),
            ));
        } else if resp.clicked() {
            if is_selected {
                action.library.album_filter = Some(None);
            } else {
                action.library.album_filter =
                    Some(Some((card.artist.clone(), Some(card.album.clone()))));
            }
        }
        if resp.drag_started() {
            resp.dnd_set_drag_payload(DragTracksPayload {
                source_playlist_idx: None,
                track_ids: card.track_ids.clone(),
                label: format!("{} - {}", card.artist, card.album),
            });
        }
    }

    let resp = resp.on_hover_ui(|ui| {
        ui.label(format!(
            "{} — {}\n{} tracks · {} · {}",
            card.artist,
            card.album,
            card.track_ids.len(),
            format_duration_ms(card.total_ms),
            card.codec,
        ));
    });

    resp.context_menu(|ui| {
        let label = format!("{} - {}", card.artist, card.album);
        draw_library_playlist_menu(
            ui,
            action,
            &app.playlist.playlists,
            app.playlist.active_idx,
            &label,
            card.track_ids.clone(),
            None,
        );
        ui.separator();
        if ui.button("Scan ReplayGain (as Album)").clicked() {
            let tracks: Vec<_> = card
                .track_ids
                .iter()
                .filter_map(|id| app.get_track(*id).cloned())
                .collect();
            if tracks.len() >= 2 {
                action.tools.scan_album_rg_tracks = Some(tracks);
            } else if let Some(t) = tracks.into_iter().next() {
                action.tools.scan_rg_tracks.push(t);
            }
            ui.close();
        }
        if ui.button("Analyze Dynamic Range...").clicked() {
            let tracks: Vec<_> = card
                .track_ids
                .iter()
                .filter_map(|id| app.get_track(*id).cloned())
                .collect();
            if !tracks.is_empty() {
                action.tools.analyze_dr_tracks =
                    Some((format!("{} - {}", card.artist, card.album), tracks));
            }
            ui.close();
        }
        if ui.button("Lookup on MusicBrainz...").clicked() {
            let tracks: Vec<_> = card
                .track_ids
                .iter()
                .filter_map(|id| app.get_track(*id).cloned())
                .collect();
            if !tracks.is_empty() {
                action.tools.open_musicbrainz = Some(tracks);
            }
            ui.close();
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_artist_card(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
    card: &ArtistCard,
    card_w: f32,
    card_h: f32,
    art_side: f32,
) {
    let is_selected = app.playlist.album_filter.as_ref().is_some_and(|(a, alb)| {
        alb.is_none() && a.eq_ignore_ascii_case(&card.artist)
    });
    let (card_rect, art_rect, resp, hovered) =
        allocate_card_shell(ui, tokens, card_w, card_h, art_side, is_selected);

    let (img_hovered, img_dropped) = os_image_drop_state(ui);
    if ui.rect_contains_pointer(card_rect) {
        if img_hovered {
            ui.painter().rect_stroke(
                card_rect.shrink(1.0),
                7.0,
                Stroke::new(2.0, tokens.accent),
                egui::StrokeKind::Inside,
            );
        }
        if !img_dropped.is_empty() {
            action.tools.drop_artist_image = Some((card.artist.clone(), img_dropped));
        }
    }

    let radius = art_side * 0.5;
    let portrait_path = {
        let sample = app.get_track(card.sample_track_id);
        app.artist_art
            .resolve(&card.artist, sample)
            .primary_portrait()
            .map(std::path::Path::to_path_buf)
    };
    let portrait_tex = portrait_path.as_deref().and_then(|p| {
        app.artist_art
            .get_or_request_image(&app.bg_tx, p, 256)
            .map(|t| (t.id(), t.resolution()))
    });

    if let Some((tex_id, native_res)) = portrait_tex {
        let uv = compute_cover_uv(art_rect.size(), native_res);
        ui.put(
            art_rect,
            egui::Image::new((tex_id, art_rect.size()))
                .uv(uv)
                .corner_radius(radius),
        );
        let ring = if is_selected {
            Stroke::new(2.0, tokens.accent)
        } else {
            Stroke::new(1.0, tokens.border_subtle)
        };
        ui.painter()
            .circle_stroke(art_rect.center(), radius, ring);
    } else {
        // Fallback: 2x2 album cover collage if >= 2 album thumbs, else single cover, else monogram circle.
        let mut album_thumbs: Vec<egui::TextureId> = Vec::with_capacity(4);
        for &tid in &card.sample_album_track_ids {
            if let Some(t) = app.get_track(tid)
                && let Some((tex_id, _)) = app
                    .artwork_cache
                    .borrow_mut()
                    .get_or_request_thumb_for_track(t)
            {
                album_thumbs.push(tex_id);
            }
        }
        if album_thumbs.len() >= 2 {
            let cell_gap = 2.0;
            let cell_side = ((art_side - cell_gap) * 0.5).max(12.0);
            for (i, tex_id) in album_thumbs.into_iter().take(4).enumerate() {
                let col = (i % 2) as f32;
                let row = (i / 2) as f32;
                let r = Rect::from_min_size(
                    Pos2::new(
                        art_rect.left() + col * (cell_side + cell_gap),
                        art_rect.top() + row * (cell_side + cell_gap),
                    ),
                    Vec2::splat(cell_side),
                );
                ui.put(
                    r,
                    egui::Image::new((tex_id, r.size())).corner_radius(4.0),
                );
            }
        } else if let Some(tex_id) = album_thumbs.into_iter().next() {
            ui.put(
                art_rect,
                egui::Image::new((tex_id, art_rect.size())).corner_radius(radius),
            );
            ui.painter()
                .circle_stroke(art_rect.center(), radius, Stroke::new(1.0, tokens.border_subtle));
        } else {
            let p = ui.painter_at(art_rect);
            p.circle_filled(art_rect.center(), radius, tokens.bg_canvas);
            p.circle_stroke(
                art_rect.center(),
                radius,
                Stroke::new(
                    1.2,
                    if is_selected {
                        tokens.accent
                    } else {
                        tokens.border_subtle
                    },
                ),
            );
            p.text(
                art_rect.center(),
                Align2::CENTER_CENTER,
                &card.initials,
                FontId::proportional((art_side * 0.28).clamp(16.0, 32.0)),
                if is_selected {
                    tokens.accent
                } else {
                    tokens.text_muted
                },
            );
        }
    }

    let mut overlay_clicked = false;
    if hovered {
        let (play_clicked, queue_clicked) = draw_card_hover_actions(
            ui,
            art_rect,
            ("artist", &card.artist),
            tokens,
            "Play Artist",
            "Add Artist to Queue",
        );
        if play_clicked {
            action.library.album_context =
                Some((AlbumContextAction::Play, card.artist.clone(), None));
            overlay_clicked = true;
        } else if queue_clicked {
            action.queue.queue_add = Some((card.track_ids.clone(), false));
            overlay_clicked = true;
        }
    }

    let sub_text = if app.browser.artist_grid_sort == ArtistSortMode::MostPlayed {
        format!(
            "{} play{} · {} album{}",
            card.play_count_sum,
            if card.play_count_sum == 1 { "" } else { "s" },
            card.album_count,
            if card.album_count == 1 { "" } else { "s" },
        )
    } else {
        format!(
            "{} album{} · {} track{}",
            card.album_count,
            if card.album_count == 1 { "" } else { "s" },
            card.track_ids.len(),
            if card.track_ids.len() == 1 { "" } else { "s" },
        )
    };

    let text_rect = Rect::from_min_max(
        Pos2::new(card_rect.left() + 7.0, art_rect.bottom() + 5.0),
        Pos2::new(card_rect.right() - 7.0, card_rect.bottom() - 4.0),
    );
    let mut text_ui = ui.new_child(egui::UiBuilder::new().max_rect(text_rect));
    text_ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.add(
            egui::Label::new(
                RichText::new(&card.artist)
                    .strong()
                    .small()
                    .color(if is_selected {
                        tokens.accent
                    } else {
                        tokens.text_primary
                    }),
            )
            .truncate(),
        );
        ui.add(egui::Label::new(RichText::new(sub_text).small().color(tokens.text_muted)).truncate());
    });

    if !overlay_clicked {
        if resp.double_clicked() {
            action.library.album_context =
                Some((AlbumContextAction::Play, card.artist.clone(), None));
        } else if resp.clicked() {
            if is_selected {
                action.library.album_filter = Some(None);
            } else {
                action.library.album_filter = Some(Some((card.artist.clone(), None)));
            }
        }
        if resp.drag_started() {
            resp.dnd_set_drag_payload(DragTracksPayload {
                source_playlist_idx: None,
                track_ids: card.track_ids.clone(),
                label: card.artist.clone(),
            });
        }
    }

    let resp = resp.on_hover_ui(|ui| {
        ui.label(format!(
            "{}\n{} albums · {} tracks · {} · {} plays",
            card.artist,
            card.album_count,
            card.track_ids.len(),
            format_duration_ms(card.total_ms),
            card.play_count_sum,
        ));
    });

    let fetching_photo = app.artist_art.is_fetching(&card.artist);
    resp.context_menu(|ui| {
        draw_library_playlist_menu(
            ui,
            action,
            &app.playlist.playlists,
            app.playlist.active_idx,
            &card.artist,
            card.track_ids.clone(),
            None,
        );
        ui.separator();
        if ui.button("Set Artist Image...").clicked() {
            action.tools.pick_artist_image = Some(card.artist.clone());
            ui.close();
        }
        let fetch_lbl = if fetching_photo {
            "Fetching Artist Photo..."
        } else {
            "Fetch Artist Photo Online"
        };
        if ui
            .add_enabled(!fetching_photo, egui::Button::new(fetch_lbl))
            .clicked()
        {
            action.tools.fetch_artist_art = Some(card.artist.clone());
            ui.close();
        }
        ui.separator();
        if ui.button("Analyze Dynamic Range...").clicked() {
            let tracks: Vec<_> = card
                .track_ids
                .iter()
                .filter_map(|id| app.get_track(*id).cloned())
                .collect();
            if !tracks.is_empty() {
                action.tools.analyze_dr_tracks = Some((card.artist.clone(), tracks));
            }
            ui.close();
        }
        if ui.button("Lookup on MusicBrainz...").clicked() {
            let tracks: Vec<_> = card
                .track_ids
                .iter()
                .filter_map(|id| app.get_track(*id).cloned())
                .collect();
            if !tracks.is_empty() {
                action.tools.open_musicbrainz = Some(tracks);
            }
            ui.close();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library_tree::tests::make_test_track;
    use crate::album_cards::{build_album_cards, build_artist_cards};

    #[test]
    fn sort_artist_indices_supports_all_sort_modes() {
        let mut t1 = make_test_track(1, "Zed", "A1");
        t1.play_count = 10;
        t1.added_unix_secs = 100;
        let mut t2 = make_test_track(2, "Alpha", "A2");
        t2.play_count = 2;
        t2.added_unix_secs = 500;
        let mut t3 = make_test_track(3, "Alpha", "A3");
        t3.play_count = 1;
        t3.added_unix_secs = 200;

        let albums = build_album_cards(&[t1, t2, t3]);
        let artists = build_artist_cards(&albums);
        let mut idx: Vec<usize> = (0..artists.len()).collect();

        sort_artist_indices(&artists, &mut idx, ArtistSortMode::Name);
        assert_eq!(artists[idx[0]].artist, "Alpha");

        sort_artist_indices(&artists, &mut idx, ArtistSortMode::MostPlayed);
        assert_eq!(artists[idx[0]].artist, "Zed");

        sort_artist_indices(&artists, &mut idx, ArtistSortMode::MostAlbums);
        assert_eq!(artists[idx[0]].artist, "Alpha");

        sort_artist_indices(&artists, &mut idx, ArtistSortMode::RecentlyAdded);
        assert_eq!(artists[idx[0]].artist, "Alpha");
    }
}
