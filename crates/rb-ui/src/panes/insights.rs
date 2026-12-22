use crate::KassetteApp;
use crate::icons::{IconKind, paint_icon};
use crate::panes::{DragTracksPayload, PendingAction, draw_library_playlist_menu};
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{RichText, Sense, Stroke, Vec2};
use rb_core::format_duration_ms;
use std::sync::Arc;

pub(crate) fn show_insights_pane(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    app.ensure_insights();
    let insights = Arc::clone(&app.catalog.cached_insights);

    ui.strong("Listening Insights & Library Stats");
    ui.separator();

    ui.horizontal_wrapped(|ui| {
        for (lbl, val) in [
            ("Tracks", format!("{}", insights.total_tracks)),
            ("Total Plays", format!("{}", insights.total_plays)),
            ("Listening Time", format_duration_ms(insights.total_listened_ms)),
            ("Rated", format!("{}", insights.rated_tracks)),
        ] {
            egui::Frame::new()
                .fill(tokens.bg_surface)
                .stroke(Stroke::new(1.0, tokens.border_subtle))
                .corner_radius(6.0)
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(lbl).small().color(tokens.text_muted));
                        ui.label(RichText::new(val).strong().color(tokens.accent));
                    });
                });
        }
    });

    ui.add_space(6.0);
    egui::ScrollArea::vertical()
        .id_salt("listening_insights_scroll")
        .show(ui, |ui| {
            ui.strong("Top Played Albums");
            if insights.top_albums.is_empty() {
                ui.label(
                    RichText::new("Play tracks to build your album statistics.")
                        .small()
                        .color(tokens.text_muted),
                );
            } else {
                let card_w = (ui.available_width() - 12.0).clamp(132.0, 172.0);
                ui.horizontal_wrapped(|ui| {
                    for alb in &insights.top_albums {
                        egui::Frame::new()
                            .fill(tokens.bg_surface)
                            .stroke(Stroke::new(1.0, tokens.border_subtle))
                            .corner_radius(6.0)
                            .inner_margin(egui::Margin::same(6))
                            .show(ui, |ui| {
                                ui.set_width(card_w);
                                let thumb = app.get_track(alb.sample_track_id).and_then(|t| {
                                    app.artwork_cache
                                        .borrow_mut()
                                        .get_or_request_thumb_for_track(t)
                                        .map(|(id, _)| id)
                                });
                                ui.horizontal(|ui| {
                                    if let Some(tid) = thumb {
                                        ui.add(
                                            egui::Image::new((tid, Vec2::splat(38.0)))
                                                .corner_radius(4.0),
                                        );
                                    }
                                    ui.vertical(|ui| {
                                        let resp = ui.add(
                                            egui::Button::new(
                                                RichText::new(&alb.album).strong().small(),
                                            )
                                            .frame(false)
                                            .truncate()
                                            .sense(Sense::click_and_drag()),
                                        );
                                        if resp.clicked() {
                                            action.library.album_filter = Some(Some((
                                                alb.artist.clone(),
                                                Some(alb.album.clone()),
                                            )));
                                        }
                                        if resp.double_clicked() {
                                            let ids = app.catalog.tracks_for_album_filter(
                                                &alb.artist,
                                                Some(&alb.album),
                                            );
                                            action.library.play_library_tracks = Some((ids, None));
                                        }
                                        if resp.drag_started() {
                                            let ids = app.catalog.tracks_for_album_filter(
                                                &alb.artist,
                                                Some(&alb.album),
                                            );
                                            if !ids.is_empty() {
                                                resp.dnd_set_drag_payload(DragTracksPayload {
                                                    source_playlist_idx: None,
                                                    track_ids: ids,
                                                    label: format!("{} - {}", alb.artist, alb.album),
                                                });
                                            }
                                        }
                                        resp.context_menu(|ui| {
                                            let ids = app.catalog.tracks_for_album_filter(
                                                &alb.artist,
                                                Some(&alb.album),
                                            );
                                            draw_library_playlist_menu(
                                                ui,
                                                action,
                                                &app.playlist.playlists,
                                                app.playlist.active_idx,
                                                &format!("{} - {}", alb.artist, alb.album),
                                                ids,
                                                None,
                                            );
                                        });
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(format!(
                                                    "{} · {} plays ({} tracks)",
                                                    alb.artist, alb.total_plays, alb.track_count
                                                ))
                                                .small()
                                                .color(tokens.text_muted),
                                            )
                                            .truncate(),
                                        );
                                    });
                                });
                            });
                    }
                });
            }

            ui.add_space(8.0);
            ui.columns(2, |cols| {
                cols[0].strong("Top Artists");
                if insights.top_artists.is_empty() {
                    cols[0].label(RichText::new("No play history yet.").small().color(tokens.text_muted));
                } else {
                    for (idx, (art, plays, cnt)) in insights.top_artists.iter().enumerate() {
                        let resp = cols[0].add(
                            egui::Button::selectable(
                                false,
                                format!("{}. {} ({plays} plays · {cnt} tracks)", idx + 1, art),
                            )
                            .truncate()
                            .sense(Sense::click_and_drag()),
                        );
                        if resp.clicked() {
                            action.library.album_filter = Some(Some((art.clone(), None)));
                        }
                        if resp.double_clicked() {
                            let ids = app.catalog.tracks_for_album_filter(art, None);
                            action.library.play_library_tracks = Some((ids, None));
                        }
                        if resp.drag_started() {
                            let ids = app.catalog.tracks_for_album_filter(art, None);
                            if !ids.is_empty() {
                                resp.dnd_set_drag_payload(DragTracksPayload {
                                    source_playlist_idx: None,
                                    track_ids: ids,
                                    label: art.clone(),
                                });
                            }
                        }
                        resp.context_menu(|ui| {
                            let ids = app.catalog.tracks_for_album_filter(art, None);
                            draw_library_playlist_menu(
                                ui,
                                action,
                                &app.playlist.playlists,
                                app.playlist.active_idx,
                                art,
                                ids,
                                None,
                            );
                        });
                    }
                }

                cols[1].strong("Forgotten Favorites");
                if insights.forgotten_favorites.is_empty() {
                    cols[1].label(
                        RichText::new("Rate tracks 4-5 stars or play favorites to populate.")
                            .small()
                            .color(tokens.text_muted),
                    );
                } else {
                    for &tid in &insights.forgotten_favorites {
                        if let Some(t) = app.get_track(tid) {
                            let artist = rb_titlefmt::resolve_field("artist", t).text;
                            let title = rb_titlefmt::resolve_field("title", t).text;
                            let lbl = if artist.is_empty() {
                                title
                            } else {
                                format!("{artist} - {title}")
                            };
                            let resp = cols[1]
                                .horizontal(|ui| {
                                    let (ico_r, _) =
                                        ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                                    paint_icon(
                                        ui.painter(),
                                        ico_r.shrink(1.5),
                                        IconKind::Play,
                                        tokens.accent,
                                    );
                                    ui.add(
                                        egui::Button::selectable(
                                            false,
                                            format!("{lbl} ({}x)", t.play_count),
                                        )
                                        .truncate()
                                        .sense(Sense::click_and_drag()),
                                    )
                                })
                                .inner;
                            if resp.double_clicked() {
                                action.library.play_library_tracks = Some((vec![tid], Some(tid)));
                            }
                            if resp.drag_started() {
                                resp.dnd_set_drag_payload(DragTracksPayload {
                                    source_playlist_idx: None,
                                    track_ids: vec![tid],
                                    label: lbl.clone(),
                                });
                            }
                            resp.context_menu(|ui| {
                                draw_library_playlist_menu(
                                    ui,
                                    action,
                                    &app.playlist.playlists,
                                    app.playlist.active_idx,
                                    &lbl,
                                    vec![tid],
                                    Some(tid),
                                );
                            });
                        }
                    }
                }
            });
        });
}

