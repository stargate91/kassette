use super::{allocate_card_shell, draw_card_hover_actions, draw_virtual_card_grid};
use crate::KassetteApp;
use crate::i18n::{t, tf};
use crate::icons::{IconKind, paint_icon};
use crate::panes::{
    AlbumContextAction, DragTracksPayload, PendingAction, draw_library_playlist_menu,
};
use crate::album_cards::{AlbumCard, AlbumSortMode};
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{Pos2, Rect, RichText};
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

pub(super) fn render_album_cards_grid(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    let cards_arc = Arc::clone(&app.views.album_cards.data);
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
            ui.label(RichText::new(t("library.no_matching_albums")).color(tokens.text_muted));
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
        paint_icon(
            &p,
            art_rect.shrink(art_side * 0.28),
            IconKind::Disc,
            tokens.text_muted,
        );
    }

    let mut overlay_clicked = false;
    if hovered {
        let (play_clicked, queue_clicked) = draw_card_hover_actions(
            ui,
            art_rect,
            (&card.artist, &card.album),
            tokens,
            t("library.play_album"),
            t("library.add_album_queue"),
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
        let count_s = card.track_ids.len().to_string();
        let dur_s = format_duration_ms(card.total_ms);
        ui.label(tf(
            "library.album_tooltip",
            &[
                ("artist", &card.artist),
                ("album", &card.album),
                ("count", &count_s),
                ("duration", &dur_s),
                ("codec", &card.codec),
            ],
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
        if ui.button(t("library.scan_rg_album")).clicked() {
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
        if ui.button(t("library.analyze_dr")).clicked() {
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
        if ui.button(t("library.mb_lookup")).clicked() {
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

