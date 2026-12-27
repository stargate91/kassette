use crate::KassetteApp;
use crate::i18n::{insight_range_label, t, tf};
use crate::icons::{IconKind, paint_icon};
use crate::panes::{
    DragTracksPayload, PaneKind, PendingAction, draw_library_playlist_menu, pane_count_in_tree,
    pane_header_bar,
};
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
use crate::widgets::pane_pill_button;
use eframe::egui;
use egui::{RichText, Sense, Stroke, Vec2};
use rb_core::format_duration_ms;
use rb_services::insights::{InsightRange, ListeningInsights};
use std::sync::Arc;

fn format_relative_played_at(played_at_unix: i64, now_unix: i64) -> String {
    let diff = now_unix.saturating_sub(played_at_unix);
    if diff < 60 {
        t("insights.just_now").to_string()
    } else if diff < 3600 {
        let m = (diff / 60).to_string();
        tf("insights.mins_ago", &[("m", &m)])
    } else if diff < 86_400 {
        let h = (diff / 3600).to_string();
        tf("insights.hours_ago", &[("h", &h)])
    } else {
        let d = (diff / 86_400).to_string();
        tf("insights.days_ago", &[("d", &d)])
    }
}

pub(crate) fn show_insights_pane(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    app.ensure_insights();
    let insights = Arc::clone(&app.views.insights.data);
    let active_range = app.views.insights_range;

    let close_kind = (pane_count_in_tree(&app.tree) > 1).then_some(PaneKind::Insights);
    pane_header_bar(ui, action, tokens, close_kind, |ui, _action| {
        ui.strong(t("insights.title"));
        if app.views.insights.building || insights.range != active_range {
            ui.spinner();
        }
        for range in InsightRange::ALL {
            if pane_pill_button(
                ui,
                insight_range_label(range),
                active_range == range,
                tokens,
            )
            .clicked()
            {
                app.views.set_insights_range(range);
            }
        }
    });

    draw_kpi_cards(ui, &insights, tokens);
    ui.add_space(6.0);
    let view_w = ui.available_width();
    egui::ScrollArea::both()
        .id_salt("listening_insights_scroll")
        .auto_shrink([false, false])
        .show_kassette(ui, |ui| {
            draw_top_albums(app, action, tokens, ui, &insights);
            ui.add_space(8.0);
            let col_min_w = ((view_w - 20.0) * 0.48).max(200.0);
            ui.horizontal_top(|ui| {
                draw_top_artists(app, action, tokens, ui, &insights, col_min_w);
                ui.add_space(16.0);
                draw_forgotten_favorites(app, action, tokens, ui, &insights, col_min_w);
            });
            draw_quality_and_tags(app, action, tokens, ui, &insights);
            ui.add_space(8.0);
            draw_recent_plays(app, action, tokens, ui, &insights);
        });
}

fn draw_kpi_cards(ui: &mut egui::Ui, insights: &ListeningInsights, tokens: ThemeTokens) {
    ui.horizontal_wrapped(|ui| {
        let total_sessions =
            insights.completed_plays + insights.partial_plays + insights.total_skips;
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
            (t("insights.kpi_tracks"), format!("{}", insights.total_tracks)),
            (
                t("insights.kpi_total_plays"),
                format!("{}", insights.total_plays),
            ),
            (
                t("insights.kpi_listening_time"),
                format_duration_ms(insights.total_listened_ms),
            ),
            (t("insights.kpi_completion"), completion_str),
            (t("insights.kpi_skips"), format!("{}", insights.total_skips)),
            (t("insights.kpi_identified"), id_str),
            (t("insights.kpi_rated"), format!("{}", insights.rated_tracks)),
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
}

fn draw_top_albums(
    app: &KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
    insights: &ListeningInsights,
) {
    ui.strong(t("insights.top_albums"));
    if insights.top_albums.is_empty() {
        ui.label(
            RichText::new(t("insights.top_albums_empty"))
                .small()
                .color(tokens.text_muted),
        );
        return;
    }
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
                            ui.add(egui::Image::new((tid, Vec2::splat(38.0))).corner_radius(4.0));
                        } else {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(38.0), Sense::hover());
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
                                egui::Button::new(RichText::new(&alb.album).strong().small())
                                    .frame(false)
                                    .truncate()
                                    .sense(Sense::click_and_drag()),
                            );
                            if resp.clicked() {
                                action.library.album_filter =
                                    Some(Some((alb.artist.clone(), Some(alb.album.clone()))));
                            }
                            if resp.double_clicked() {
                                let ids = app
                                    .catalog
                                    .tracks_for_album_filter(&alb.artist, Some(&alb.album));
                                action.library.play_library_tracks = Some((ids, None));
                            }
                            if resp.drag_started() {
                                let ids = app
                                    .catalog
                                    .tracks_for_album_filter(&alb.artist, Some(&alb.album));
                                if !ids.is_empty() {
                                    resp.dnd_set_drag_payload(DragTracksPayload {
                                        source_playlist_idx: None,
                                        track_ids: ids,
                                        label: format!("{} - {}", alb.artist, alb.album),
                                    });
                                }
                            }
                            resp.context_menu(|ui| {
                                let ids = app
                                    .catalog
                                    .tracks_for_album_filter(&alb.artist, Some(&alb.album));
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
                            let plays_s = alb.total_plays.to_string();
                            let tracks_s = alb.track_count.to_string();
                            ui.add(
                                egui::Label::new(
                                    RichText::new(tf(
                                        "insights.album_line",
                                        &[
                                            ("artist", &alb.artist),
                                            ("plays", &plays_s),
                                            ("tracks", &tracks_s),
                                        ],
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

fn draw_top_artists(
    app: &KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
    insights: &ListeningInsights,
    col_min_w: f32,
) {
    ui.vertical(|ui| {
        ui.set_min_width(col_min_w);
        ui.strong(t("insights.top_artists"));
        if insights.top_artists.is_empty() {
            ui.label(
                RichText::new(t("insights.top_artists_empty"))
                    .small()
                    .color(tokens.text_muted),
            );
            return;
        }
        for (idx, (art, plays, cnt)) in insights.top_artists.iter().enumerate() {
            let rank_s = (idx + 1).to_string();
            let plays_s = plays.to_string();
            let tracks_s = cnt.to_string();
            let resp = ui.add(
                egui::Button::selectable(
                    false,
                    tf(
                        "insights.artist_line",
                        &[
                            ("rank", &rank_s),
                            ("artist", art),
                            ("plays", &plays_s),
                            ("tracks", &tracks_s),
                        ],
                    ),
                )
                .wrap_mode(egui::TextWrapMode::Extend)
                .sense(Sense::click_and_drag()),
            );
            if resp.clicked() {
                action.library.album_filter = Some(Some((art.clone(), None)));
                action.library.album_filter_by_track_artist = true;
            }
            if resp.double_clicked() {
                let ids = app.catalog.tracks_for_track_artist(art);
                action.library.play_library_tracks = Some((ids, None));
            }
            if resp.drag_started() {
                let ids = app.catalog.tracks_for_track_artist(art);
                if !ids.is_empty() {
                    resp.dnd_set_drag_payload(DragTracksPayload {
                        source_playlist_idx: None,
                        track_ids: ids,
                        label: art.clone(),
                    });
                }
            }
            resp.context_menu(|ui| {
                let ids = app.catalog.tracks_for_track_artist(art);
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
    });
}

fn draw_forgotten_favorites(
    app: &KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
    insights: &ListeningInsights,
    col_min_w: f32,
) {
    ui.vertical(|ui| {
        ui.set_min_width(col_min_w);
        ui.strong(t("insights.forgotten_favorites"));
        if insights.forgotten_favorites.is_empty() {
            ui.label(
                RichText::new(t("insights.forgotten_empty"))
                    .small()
                    .color(tokens.text_muted),
            );
            return;
        }
        for &tid in &insights.forgotten_favorites {
            let Some(t) = app.get_track(tid) else {
                continue;
            };
            let artist = rb_titlefmt::resolve_field("artist", t).text;
            let title = rb_titlefmt::resolve_field("title", t).text;
            let lbl = if artist.is_empty() {
                title
            } else {
                format!("{artist} - {title}")
            };
            let resp = ui
                .horizontal(|ui| {
                    let (ico_r, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                    paint_icon(
                        ui.painter(),
                        ico_r.shrink(1.5),
                        IconKind::Play,
                        tokens.accent,
                    );
                    ui.add(
                        egui::Button::selectable(false, format!("{lbl} ({}x)", t.play_count))
                            .wrap_mode(egui::TextWrapMode::Extend)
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
    });
}

fn draw_quality_and_tags(
    app: &KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
    insights: &ListeningInsights,
) {
    if !insights.quality_buckets.is_empty() {
        ui.add_space(8.0);
        ui.strong(t("insights.quality_breakdown"));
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
        ui.strong(t("insights.most_skipped"));
        for (artist, title, skips, track_id) in &insights.most_skipped {
            let skips_s = skips.to_string();
            let lbl = tf(
                "insights.skipped_line",
                &[("artist", artist), ("title", title), ("skips", &skips_s)],
            );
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
        ui.strong(t("insights.top_genres"));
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
}

fn draw_recent_plays(
    app: &KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
    insights: &ListeningInsights,
) {
    ui.strong(t("insights.recently_played"));
    if insights.recent_plays.is_empty() {
        ui.label(
            RichText::new(t("insights.recent_empty"))
                .small()
                .color(tokens.text_muted),
        );
        return;
    }
    let now_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    for entry in &insights.recent_plays {
        let when = format_relative_played_at(entry.played_at_unix, now_unix);
        let src_badge = if entry.source == "radio" {
            t("insights.badge_radio")
        } else {
            ""
        };
        let outcome_badge = if entry.outcome == rb_library::PLAY_OUTCOME_PARTIAL {
            t("insights.badge_partial")
        } else {
            ""
        };
        let display_artist = rb_core::TagMap::split_multi_value_iter(&entry.artist)
            .collect::<Vec<_>>()
            .join(", ");
        let lbl = format!(
            "{} - {}{}{} · {when}",
            if display_artist.is_empty() {
                entry.artist.as_str()
            } else {
                display_artist.as_str()
            },
            entry.title,
            src_badge,
            outcome_badge
        );
        let can_play = entry
            .track_id
            .is_some_and(|tid| app.get_track(tid).is_some());
        let dur_s = format_duration_ms(if entry.listened_ms > 0 {
            entry.listened_ms
        } else {
            entry.duration_ms
        });
        let tip_base = tf(
            "insights.recent_tooltip",
            &[("duration", &dur_s), ("outcome", &entry.outcome)],
        );
        let resp = ui
            .add(
                egui::Button::selectable(false, lbl)
                    .wrap_mode(egui::TextWrapMode::Extend)
                    .sense(Sense::click()),
            )
            .on_hover_text(format!(
                "{tip_base}{}{}{}",
                entry
                    .codec
                    .as_deref()
                    .map(|c| format!(" · {c}"))
                    .unwrap_or_default(),
                entry
                    .recording_mbid
                    .as_deref()
                    .map(|id| format!("\n{}", tf("insights.recording_mbid", &[("id", id)])))
                    .unwrap_or_default(),
                entry
                    .isrc
                    .as_deref()
                    .map(|id| format!("\n{}", tf("insights.isrc", &[("id", id)])))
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

