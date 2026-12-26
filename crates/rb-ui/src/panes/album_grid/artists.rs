use super::{allocate_card_shell, draw_card_hover_actions, draw_virtual_card_grid};
use crate::KassetteApp;
use crate::i18n::{plural_count_noun, t, tf};
use crate::slideshow::{PORTRAIT_FOCUS_Y, compute_cover_uv_with_focus};
use crate::panes::{
    AlbumContextAction, DragTracksPayload, PendingAction, draw_library_playlist_menu,
    os_image_drop_state,
};
use crate::album_cards::{ArtistCard, ArtistSortMode, GridEntityMode};
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{Align2, FontId, Pos2, Rect, RichText, Stroke, Vec2};
use rb_core::format_duration_ms;
use std::sync::Arc;

#[derive(Default)]
pub(crate) struct ArtistGridCache {
    pub(crate) cards_ptr: usize,
    pub(crate) cards_len: usize,
    pub(crate) query: String,
    pub(crate) sort_mode: ArtistSortMode,
    pub(crate) indices: Arc<Vec<usize>>,
}

pub(super) fn render_artist_cards_grid(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    let use_track_artists = app.browser.grid_mode == GridEntityMode::Artists;
    let cards_arc = if use_track_artists {
        Arc::clone(&app.views.track_artist_cards)
    } else {
        Arc::clone(&app.views.artist_cards)
    };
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
            ui.label(RichText::new(t("library.no_matching_artists")).color(tokens.text_muted));
        });
        return;
    }

    let (img_hovered, img_dropped) = os_image_drop_state(ui, &app.os_drop_frame);
    draw_virtual_card_grid(
        ui,
        "artist_grid_scroll",
        indices.len(),
        |ui, idx, card_w, card_h, art_side| {
            let card = &cards_arc[indices[idx]];
            draw_artist_card(
                app,
                action,
                tokens,
                ui,
                card,
                use_track_artists,
                card_w,
                card_h,
                art_side,
                img_hovered,
                &img_dropped,
            );
        },
    );
}

fn sort_artist_indices(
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
fn draw_artist_card(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
    card: &ArtistCard,
    is_track_artist_mode: bool,
    card_w: f32,
    card_h: f32,
    art_side: f32,
    img_hovered: bool,
    img_dropped: &[std::path::PathBuf],
) {
    let is_selected = app.playlist.album_filter.as_ref().is_some_and(|(a, alb)| {
        alb.is_none()
            && a.eq_ignore_ascii_case(&card.artist)
            && app.playlist.album_filter_by_track_artist == is_track_artist_mode
    });
    let (card_rect, art_rect, resp, hovered) =
        allocate_card_shell(ui, tokens, card_w, card_h, art_side, is_selected);

    if crate::panes::rect_contains_os_pointer(ui, card_rect, app.os_drop_frame.cursor_pos) {
        if img_hovered {
            ui.painter().rect_stroke(
                card_rect.shrink(1.0),
                7.0,
                Stroke::new(2.0, tokens.accent),
                egui::StrokeKind::Inside,
            );
        }
        if !img_dropped.is_empty() {
            action.tools.drop_artist_image = Some((card.artist.clone(), img_dropped.to_vec()));
        }
    }

    let radius = art_side * 0.5;
    let portrait_path = {
        let sample = app.catalog.get(card.sample_track_id);
        app.artist_art.resolve_portrait_cached(&card.artist, sample)
    };
    let portrait_tex = portrait_path.as_deref().and_then(|p| {
        app.artist_art
            .get_or_request_image(p, 256)
            .map(|t| (t.id(), t.resolution()))
    });
    let portrait_loading = portrait_path
        .as_deref()
        .is_some_and(|p| portrait_tex.is_none() && !app.artist_art.is_image_failed(p, 256));

    if let Some((tex_id, native_res)) = portrait_tex {
        let uv = compute_cover_uv_with_focus(art_rect.size(), native_res, 0.5, PORTRAIT_FOCUS_Y);
        egui::Image::new((tex_id, art_rect.size()))
            .uv(uv)
            .corner_radius(radius)
            .paint_at(ui, art_rect);
        let ring = if is_selected {
            Stroke::new(2.0, tokens.accent)
        } else {
            Stroke::new(1.0, tokens.border_subtle)
        };
        ui.painter()
            .circle_stroke(art_rect.center(), radius, ring);
    } else {
        // Fallback: 2x2 album cover collage if >= 2 album thumbs, else single cover, else monogram circle.
        // Skip spawning album-thumb lookups while an artist portrait is already queued/decoding.
        let mut album_thumbs: Vec<egui::TextureId> = Vec::with_capacity(4);
        if !portrait_loading {
            let mut art_cache = app.artwork_cache.borrow_mut();
            for &tid in &card.sample_album_track_ids {
                if let Some(t) = app.catalog.get(tid)
                    && let Some((tex_id, _)) = art_cache.get_or_request_thumb_for_track(t)
                {
                    album_thumbs.push(tex_id);
                }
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
                egui::Image::new((tex_id, r.size()))
                    .corner_radius(4.0)
                    .paint_at(ui, r);
            }
        } else if let Some(tex_id) = album_thumbs.into_iter().next() {
            egui::Image::new((tex_id, art_rect.size()))
                .corner_radius(radius)
                .paint_at(ui, art_rect);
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
            t("library.play_artist"),
            t("library.add_artist_queue"),
        );
        if play_clicked {
            action.library.album_context =
                Some((AlbumContextAction::Play, card.artist.clone(), None));
            action.library.album_context_by_track_artist = is_track_artist_mode;
            overlay_clicked = true;
        } else if queue_clicked {
            action.queue.queue_add = Some((card.track_ids.clone(), false));
            overlay_clicked = true;
        }
    }

    let sub_text = if app.browser.artist_grid_sort == ArtistSortMode::MostPlayed {
        format!(
            "{} · {}",
            plural_count_noun(
                card.play_count_sum as usize,
                "common.play_singular",
                "common.play_plural",
            ),
            plural_count_noun(
                card.album_count,
                "common.album_singular",
                "common.album_plural",
            ),
        )
    } else {
        format!(
            "{} · {}",
            plural_count_noun(
                card.album_count,
                "common.album_singular",
                "common.album_plural",
            ),
            plural_count_noun(
                card.track_ids.len(),
                "common.track_singular",
                "common.track_plural",
            ),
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
        ui.add(
            egui::Label::new(RichText::new(sub_text).small().color(tokens.text_muted)).truncate(),
        );
    });

    if !overlay_clicked {
        if resp.double_clicked() {
            action.library.album_context =
                Some((AlbumContextAction::Play, card.artist.clone(), None));
            action.library.album_context_by_track_artist = is_track_artist_mode;
        } else if resp.clicked() {
            if is_selected {
                action.library.album_filter = Some(None);
            } else {
                action.library.album_filter = Some(Some((card.artist.clone(), None)));
                action.library.album_filter_by_track_artist = is_track_artist_mode;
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
        let albums_s = card.album_count.to_string();
        let tracks_s = card.track_ids.len().to_string();
        let dur_s = format_duration_ms(card.total_ms);
        let plays_s = card.play_count_sum.to_string();
        ui.label(tf(
            "library.artist_tooltip",
            &[
                ("artist", &card.artist),
                ("albums", &albums_s),
                ("tracks", &tracks_s),
                ("duration", &dur_s),
                ("plays", &plays_s),
            ],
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
        if ui.button(t("library.set_artist_image")).clicked() {
            action.tools.pick_artist_image = Some(card.artist.clone());
            ui.close();
        }
        let fetch_lbl = if fetching_photo {
            t("library.fetching_artist_photo")
        } else {
            t("library.fetch_artist_photo")
        };
        if ui
            .add_enabled(!fetching_photo, egui::Button::new(fetch_lbl))
            .clicked()
        {
            action.tools.fetch_artist_art = Some(card.artist.clone());
            ui.close();
        }
        ui.separator();
        if ui.button(t("library.analyze_dr")).clicked() {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::album_cards::{build_album_cards, build_artist_cards};
    use crate::library_tree::tests::make_test_track;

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

