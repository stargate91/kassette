use super::{
    allocate_card_shell, collect_selected_grid_tracks, draw_card_hover_actions,
    draw_virtual_card_grid,
};
use crate::SondeApp;
use crate::i18n::{plural_count_noun, t, tf};
use crate::slideshow::compute_cover_uv_with_focus;
use crate::panes::{
    AlbumContextAction, DragTracksPayload, PendingAction, draw_library_playlist_menu,
    draw_library_properties_menu_item, os_image_drop_state,
};
use crate::album_cards::{ArtistCard, ArtistSortMode};
use crate::shortcuts::ShortcutAction;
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
    app: &mut SondeApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    if app.catalog.cached_all_library_ids.is_empty() {
        crate::panes::library::draw_library_empty_state(app, action, tokens, ui);
        return;
    }

    let cards_arc = Arc::clone(&app.views.track_artist_cards);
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
        crate::panes::library::draw_library_filter_empty_state(
            app,
            tokens,
            ui,
            t("library.no_matching_artists"),
            !q_trimmed.is_empty(),
        );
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
                idx,
                card,
                &cards_arc,
                &indices,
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
    app: &mut SondeApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
    vis_idx: usize,
    card: &ArtistCard,
    cards_arc: &[ArtistCard],
    indices: &[usize],
    card_w: f32,
    card_h: f32,
    art_side: f32,
    img_hovered: bool,
    img_dropped: &[std::path::PathBuf],
) {
    let is_selected = if !app.browser.selected_artists.is_empty() {
        app.browser.selected_artists.contains(&card.artist_lower)
    } else {
        app.playlist.album_filter.as_ref().is_some_and(|(a, alb)| {
            alb.is_none()
                && a.eq_ignore_ascii_case(&card.artist)
                && app.playlist.album_filter_by_track_artist
        })
    };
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
            .get_or_request_image_with_focus(p, 256)
            .map(|(t, f)| (t.id(), t.resolution(), f))
    });
    let portrait_loading = portrait_path
        .as_deref()
        .is_some_and(|p| portrait_tex.is_none() && !app.artist_art.is_image_failed(p, 256));

    if let Some((tex_id, native_res, focus)) = portrait_tex {
        let uv = compute_cover_uv_with_focus(art_rect.size(), native_res, focus[0], focus[1]);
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
        if draw_card_hover_actions(
            ui,
            art_rect,
            ("artist", &card.artist),
            tokens,
            t("library.play_artist"),
        ) {
            action.library.album_context =
                Some((AlbumContextAction::Play, card.artist.clone(), None));
            action.library.album_context_by_track_artist = true;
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

    let multi_selected = is_selected && app.browser.selected_artists.len() > 1;
    let selected_payload = |app: &SondeApp| {
        if multi_selected {
            let ids = collect_selected_grid_tracks(
                indices,
                |ci| app.browser.selected_artists.contains(&cards_arc[ci].artist_lower),
                |ci| &cards_arc[ci].track_ids,
            );
            let count_s = app.browser.selected_artists.len().to_string();
            let label = tf("library.artists_count", &[("count", &count_s)]);
            (ids, label)
        } else {
            (card.track_ids.clone(), card.artist.clone())
        }
    };

    if !overlay_clicked {
        let (ctrl, shift) = ui.input(|i| (i.modifiers.ctrl || i.modifiers.command, i.modifiers.shift));
        if resp.double_clicked() {
            action.library.album_context =
                Some((AlbumContextAction::Play, card.artist.clone(), None));
            action.library.album_context_by_track_artist = true;
        } else if resp.clicked() {
            action.library.grid_artist_click = Some((vis_idx, ctrl, shift));
        }
        if resp.drag_started_by(egui::PointerButton::Primary) {
            let (track_ids, label) = selected_payload(app);
            let playlist_name = (!multi_selected).then(|| label.clone());
            resp.dnd_set_drag_payload(DragTracksPayload {
                source_playlist_idx: None,
                track_ids,
                label,
                playlist_name,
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

    resp.context_menu(|ui| {
        let (track_ids, label) = selected_payload(app);
        draw_library_playlist_menu(
            ui,
            action,
            &app.playlist.playlists,
            app.playlist.active_idx,
            &label,
            track_ids.clone(),
            None,
        );
        ui.separator();
        draw_library_properties_menu_item(
            ui,
            action,
            app.shortcuts.get(&ShortcutAction::EditTags),
            track_ids,
        );
        ui.separator();
        if ui.button(t("library.fetch_artist_image")).clicked() {
            action.tools.fetch_artist_art = Some(card.artist.clone());
            ui.close();
        }
        if ui.button(t("library.set_artist_image")).clicked() {
            action.tools.pick_artist_image = Some(card.artist.clone());
            ui.close();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::album_cards::build_track_artist_cards;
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

        let artists = build_track_artist_cards(&[t1, t2, t3]);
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

    #[test]
    fn artist_grid_renders_19k_artists_with_hover_without_stalling() {
        let tmp = std::env::temp_dir().join(format!("sonde_artist_grid_19k_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let db_path = tmp.join("library.db");
        let ctx = egui::Context::default();
        let mut app = SondeApp::new_for_test(&ctx, db_path, Vec::new(), false, None);

        let tracks: Vec<_> = (1..=19_313_i64)
            .map(|i| {
                let mut t = make_test_track(i, &format!("Artist {i:05}"), &format!("Album {}", i % 500));
                t.path = std::path::PathBuf::from(format!("/nonexistent/music/a_{i}.flac"));
                t
            })
            .collect();
        app.catalog.replace_all(tracks);
        app.views.track_artist_cards = Arc::new(build_track_artist_cards(&app.catalog.tracks));
        app.views.album_cards.finish_sync(Vec::new());
        app.browser.pane_mode = crate::library_views::LibraryBrowserPaneMode::Grid;
        app.browser.grid_mode = crate::album_cards::GridEntityMode::Artists;
        app.browser.artist_grid_sort = ArtistSortMode::MostTracks;

        let tokens = crate::theme::ThemeTokens::from_config(&app.appearance.theme, None);
        let t0 = std::time::Instant::now();
        for frame in 0..5 {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1920.0, 1080.0))),
                events: vec![egui::Event::PointerMoved(Pos2::new(220.0, 200.0))],
                time: Some(frame as f64 * 0.5),
                ..Default::default()
            };
            let mut action = PendingAction::default();
            let mut out = ctx.run_ui(raw, |ui| {
                egui::Panel::left("lib_test").default_size(500.0).show(ui, |ui| {
                    render_artist_cards_grid(&mut app, &mut action, tokens, ui);
                });
            });
            out.textures_delta.clear();
            action.apply(&mut app, &ctx);
        }
        let elapsed = t0.elapsed();
        assert!(
            elapsed < std::time::Duration::from_secs(2),
            "5 Artist Grid frames with 19,313 artists took {:?}",
            elapsed
        );

        // Even while rb-db-writer is busy, save_persisted_state() must remain non-blocking.
        let (hold_tx, hold_rx) = std::sync::mpsc::channel::<()>();
        let writer = app.db.clone_writer().unwrap();
        let _ = writer.send(crate::jobs::DbWriteMsg::Exec(Box::new(move |_| {
            let _ = hold_rx.recv_timeout(std::time::Duration::from_millis(500));
        })));
        let save_t0 = std::time::Instant::now();
        app.save_persisted_state();
        assert!(
            save_t0.elapsed() < std::time::Duration::from_millis(100),
            "save_persisted_state blocked UI thread while DB writer was busy: {:?}",
            save_t0.elapsed()
        );
        let _ = hold_tx.send(());

        drop(app);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}

