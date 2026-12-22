use crate::KassetteApp;
use crate::icons::{IconKind, paint_icon};
use crate::insights::InsightRange;
use crate::panes::{
    DragTracksPayload, PaneKind, PendingAction, draw_library_playlist_menu, pane_close_icon,
    pane_count_in_tree,
};
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{RichText, Sense, Stroke, Vec2};
use rb_core::format_duration_ms;
use std::sync::Arc;

fn format_relative_played_at(played_at_unix: i64, now_unix: i64) -> String {
    let diff = now_unix.saturating_sub(played_at_unix);
    if diff < 60 {
        "just now".to_string()
    } else if diff < 3600 {
        format!("{}m ago", diff / 60)
    } else if diff < 86_400 {
        format!("{}h ago", diff / 3600)
    } else {
        format!("{}d ago", diff / 86_400)
    }
}

pub(crate) fn show_insights_pane(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    app.ensure_insights();
    let insights = Arc::clone(&app.catalog.cached_insights);
    let active_range = app.catalog.insights_range;

    ui.horizontal(|ui| {
        ui.strong("Listening Insights & History");
        if app.catalog.insights_building || insights.range != active_range {
            ui.spinner();
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if pane_count_in_tree(&app.tree) > 1 {
                pane_close_icon(ui, action, tokens, PaneKind::Insights);
            }
            for range in InsightRange::ALL.into_iter().rev() {
                if ui
                    .selectable_label(active_range == range, range.label())
                    .clicked()
                {
                    app.catalog.set_insights_range(range);
                }
            }
        });
    });
    ui.separator();

    ui.horizontal_wrapped(|ui| {
        let total_sessions = insights.completed_plays + insights.partial_plays + insights.total_skips;
        let completion_str = (insights.completed_plays * 100)
            .checked_div(total_sessions)
            .map_or_else(|| "-".to_string(), |pct| format!("{pct}%"));
        let id_str = (insights.identified_tracks * 100)
            .checked_div(insights.total_tracks)
            .map_or_else(
                || "-".to_string(),
                |pct| {
                    format!(
                        "{pct}% ({}/{})",
                        insights.identified_tracks, insights.total_tracks
                    )
                },
            );
        for (lbl, val) in [
            ("Tracks", format!("{}", insights.total_tracks)),
            ("Total Plays", format!("{}", insights.total_plays)),
            ("Listening Time", format_duration_ms(insights.total_listened_ms)),
            ("Completion", completion_str),
            ("Skips", format!("{}", insights.total_skips)),
            ("Identified", id_str),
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
    let view_w = ui.available_width();
    egui::ScrollArea::both()
        .id_salt("listening_insights_scroll")
        .auto_shrink([false, false])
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
                                let thumb = alb
                                    .sample_track_id
                                    .and_then(|sid| app.get_track(sid))
                                    .and_then(|t| {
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
                                    } else {
                                        let (r, _) =
                                            ui.allocate_exact_size(Vec2::splat(38.0), Sense::hover());
                                        ui.painter().rect_filled(r, 4.0, tokens.bg_elevated);
                                        paint_icon(
                                            ui.painter(),
                                            r.shrink(9.0),
                                            IconKind::Disc,
                                            tokens.text_muted,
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
            let col_min_w = ((view_w - 20.0) * 0.48).max(200.0);
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_min_width(col_min_w);
                    ui.strong("Top Artists");
                    if insights.top_artists.is_empty() {
                        ui.label(
                            RichText::new("No play history yet.")
                                .small()
                                .color(tokens.text_muted),
                        );
                    } else {
                        for (idx, (art, plays, cnt)) in insights.top_artists.iter().enumerate() {
                            let resp = ui.add(
                                egui::Button::selectable(
                                    false,
                                    format!("{}. {} ({plays} plays · {cnt} tracks)", idx + 1, art),
                                )
                                .wrap_mode(egui::TextWrapMode::Extend)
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
                });

                ui.add_space(16.0);

                ui.vertical(|ui| {
                    ui.set_min_width(col_min_w);
                    ui.strong("Forgotten Favorites");
                    if insights.forgotten_favorites.is_empty() {
                        ui.label(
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
                                let resp = ui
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
                                            .wrap_mode(egui::TextWrapMode::Extend)
                                            .sense(Sense::click_and_drag()),
                                        )
                                    })
                                    .inner;
                                if resp.double_clicked() {
                                    action.library.play_library_tracks =
                                        Some((vec![tid], Some(tid)));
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

            if !insights.quality_buckets.is_empty() {
                ui.add_space(8.0);
                ui.strong("Audio Quality Breakdown");
                let total_q_ms: u64 = insights.quality_buckets.iter().map(|(_, _, ms)| *ms).sum();
                ui.horizontal_wrapped(|ui| {
                    for (label, plays, ms) in &insights.quality_buckets {
                        let pct = (ms * 100).checked_div(total_q_ms).unwrap_or(0);
                        egui::Frame::new()
                            .fill(tokens.bg_surface)
                            .stroke(Stroke::new(1.0, tokens.border_subtle))
                            .corner_radius(10.0)
                            .inner_margin(egui::Margin::symmetric(8, 3))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "{label} · {} ({plays} · {pct}%)",
                                        format_duration_ms(*ms)
                                    ))
                                    .small()
                                    .color(tokens.text_primary),
                                );
                            });
                    }
                });
            }

            if !insights.most_skipped.is_empty() {
                ui.add_space(8.0);
                ui.strong("Most Skipped");
                for (artist, title, skips, track_id) in &insights.most_skipped {
                    let lbl = format!("{artist} — {title} ({skips} skip(s))");
                    let resp = ui.add(
                        egui::Button::selectable(false, lbl)
                            .wrap_mode(egui::TextWrapMode::Extend)
                            .sense(Sense::click()),
                    );
                    if let Some(tid) = track_id
                        && app.get_track(*tid).is_some()
                        && resp.double_clicked()
                    {
                        action.library.play_library_tracks = Some((vec![*tid], Some(*tid)));
                    }
                }
            }

            if !insights.top_genres.is_empty() {
                ui.add_space(8.0);
                ui.strong("Top Genres");
                ui.horizontal_wrapped(|ui| {
                    for (genre, plays) in &insights.top_genres {
                        egui::Frame::new()
                            .fill(tokens.bg_surface)
                            .stroke(Stroke::new(1.0, tokens.border_subtle))
                            .corner_radius(10.0)
                            .inner_margin(egui::Margin::symmetric(8, 3))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!("{genre} ({plays})"))
                                        .small()
                                        .color(tokens.text_primary),
                                );
                            });
                    }
                });
            }

            ui.add_space(8.0);
            ui.strong("Recently Played");
            if insights.recent_plays.is_empty() {
                ui.label(
                    RichText::new("Listen to tracks or radio streams to build timestamped history.")
                        .small()
                        .color(tokens.text_muted),
                );
            } else {
                let now_unix = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                for entry in &insights.recent_plays {
                    let when = format_relative_played_at(entry.played_at_unix, now_unix);
                    let src_badge = if entry.source == "radio" {
                        " [Radio]"
                    } else {
                        ""
                    };
                    let outcome_badge = if entry.outcome == rb_library::PLAY_OUTCOME_PARTIAL {
                        " [Partial]"
                    } else {
                        ""
                    };
                    let lbl = format!(
                        "{} — {}{}{} · {when}",
                        entry.artist, entry.title, src_badge, outcome_badge
                    );
                    let can_play = entry
                        .track_id
                        .is_some_and(|tid| app.get_track(tid).is_some());
                    let resp = ui
                        .add(
                            egui::Button::selectable(false, lbl)
                                .wrap_mode(egui::TextWrapMode::Extend)
                                .sense(Sense::click()),
                        )
                        .on_hover_text(format!(
                            "Listened: {} · Outcome: {}{}{}{}",
                            format_duration_ms(if entry.listened_ms > 0 {
                                entry.listened_ms
                            } else {
                                entry.duration_ms
                            }),
                            entry.outcome,
                            entry
                                .codec
                                .as_deref()
                                .map(|c| format!(" · {c}"))
                                .unwrap_or_default(),
                            entry
                                .recording_mbid
                                .as_deref()
                                .map(|id| format!("\nRecording MBID: {id}"))
                                .unwrap_or_default(),
                            entry
                                .isrc
                                .as_deref()
                                .map(|id| format!("\nISRC: {id}"))
                                .unwrap_or_default(),
                        ));
                    if can_play
                        && resp.double_clicked()
                        && let Some(tid) = entry.track_id
                    {
                        action.library.play_library_tracks = Some((vec![tid], Some(tid)));
                    }
                }
            }
        });
}

