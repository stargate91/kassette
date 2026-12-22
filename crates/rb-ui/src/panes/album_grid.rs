use crate::RustbarApp;
use crate::icons::{IconKind, contrast_ink, paint_icon};
use crate::panes::{
    AlbumContextAction, DragTracksPayload, PendingAction, block_library_os_drop,
    draw_library_playlist_menu,
};
use crate::state::{AlbumCard, AlbumSortMode};
use crate::theme::ThemeTokens;
use crate::widgets::clear_icon_button;
use eframe::egui;
use egui::{Pos2, Rect, RichText, Sense, Stroke, Vec2};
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

pub(crate) fn show_album_grid(
    app: &mut RustbarApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    let pane_rect = ui.available_rect_before_wrap();
    block_library_os_drop(ui, action, pane_rect, tokens.danger);
    ui.horizontal_wrapped(|ui| {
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

        let filter_w = (ui.available_width() * 0.35).clamp(90.0, 200.0);
        let search_resp = ui.add_sized(
            [filter_w, 22.0],
            egui::TextEdit::singleline(&mut app.browser.search_query)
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
            && clear_icon_button(ui, "Clear Album Filter").clicked()
        {
            app.browser.search_query.clear();
            app.browser.applied_search_query.clear();
            app.browser.pending_filter_at = None;
        }

        if app.playlist.album_filter.is_some() && ui.small_button("Show All").clicked() {
            action.library.album_filter = Some(None);
        }

        app.ensure_album_cards();
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(format!("{} albums", app.catalog.cached_album_cards.len()))
                    .small()
                    .color(tokens.text_muted),
            );
        });
    });
    ui.separator();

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

    let avail_w = ui.available_width().max(110.0);
    let gap = 10.0;
    let cols = ((avail_w + gap) / (156.0 + gap)).floor().max(1.0) as usize;
    let card_w = ((avail_w - gap * (cols as f32 - 1.0) - 10.0) / cols as f32).max(96.0);
    let art_side = card_w - 12.0;
    let small_h = ui.text_style_height(&egui::TextStyle::Small);
    let card_h = art_side + (small_h * 2.0 + 14.0).max(50.0);
    let num_rows = indices.len().div_ceil(cols);

    egui::ScrollArea::vertical()
        .id_salt("album_grid_scroll")
        .auto_shrink([false, false])
        .show_rows(ui, card_h + gap, num_rows, |ui, row_range| {
            for r in row_range {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    let start = r * cols;
                    let end = (start + cols).min(indices.len());
                    for &card_idx in &indices[start..end] {
                        let card = &cards_arc[card_idx];
                        draw_album_card(app, action, tokens, ui, card, card_w, card_h, art_side);
                    }
                });
                ui.add_space(gap);
            }
        });
}

fn sort_album_indices(cards: &[AlbumCard], indices: &mut [usize], mode: AlbumSortMode) {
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

#[allow(clippy::too_many_arguments)]
fn draw_album_card(
    app: &RustbarApp,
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
            && alb.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(&card.album))
    });

    let (card_rect, resp) = ui.allocate_exact_size(Vec2::new(card_w, card_h), Sense::click_and_drag());
    let hovered = resp.hovered()
        || ui.rect_contains_pointer(card_rect);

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

    let art_rect = Rect::from_min_size(
        card_rect.min + Vec2::splat(6.0),
        Vec2::splat(art_side),
    );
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
        p.rect_filled(art_rect, 5.0, tokens.bg_canvas);
        paint_icon(&p, art_rect.shrink(art_side * 0.28), IconKind::Disc, tokens.text_muted);
    }

    // Hover action overlay buttons (Play + Queue)
    let mut overlay_clicked = false;
    if hovered {
        let op = ui.painter_at(art_rect);
        let play_r = Rect::from_min_size(
            Pos2::new(art_rect.right() - 32.0, art_rect.bottom() - 32.0),
            Vec2::splat(26.0),
        );
        let q_r = Rect::from_min_size(
            Pos2::new(play_r.left() - 28.0, art_rect.bottom() - 32.0),
            Vec2::splat(24.0),
        );

        let play_resp = ui.interact(
            play_r,
            ui.scope_id().with(("ag_play", &card.artist, &card.album)),
            Sense::click(),
        );
        let q_resp = ui.interact(
            q_r,
            ui.scope_id().with(("ag_q", &card.artist, &card.album)),
            Sense::click(),
        );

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

        op.rect_filled(
            q_r,
            12.0,
            tokens.bg_elevated.gamma_multiply(0.92),
        );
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
            if q_resp.hovered() { tokens.accent } else { tokens.text_primary },
        );

        if play_resp.on_hover_text("Play Album").clicked() {
            action.library.album_context = Some((
                AlbumContextAction::Play,
                card.artist.clone(),
                Some(card.album.clone()),
            ));
            overlay_clicked = true;
        } else if q_resp.on_hover_text("Add Album to Queue").clicked() {
            action.queue.queue_add = Some((card.track_ids.clone(), false));
            overlay_clicked = true;
        }
    }

    // Album & Artist labels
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
                .color(if is_selected { tokens.accent } else { tokens.text_primary }),
        )
        .truncate(),
    );
    let sub = if card.year.is_empty() {
        format!("{} · {}", card.artist, format_duration_ms(card.total_ms))
    } else {
        format!("{} · {}", card.artist, card.year)
    };
    text_ui.add(
        egui::Label::new(RichText::new(sub).small().color(tokens.text_muted)).truncate(),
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
                action.library.album_filter = Some(Some((card.artist.clone(), Some(card.album.clone()))));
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
                action.tools.analyze_dr_tracks = Some((format!("{} - {}", card.artist, card.album), tracks));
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
