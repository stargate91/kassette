use super::draw_hero_card_frame;
use super::model::ensure_hero_banner_cache;
use crate::KassetteApp;
use crate::i18n::{plural_count_noun, t, tf};
use crate::icons::{IconKind, icon_button};
use crate::panes::{PendingAction, os_image_drop_state};
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{Color32, RichText, Sense, Vec2};
use rb_core::format_duration_ms;

pub(super) fn draw_artist_hero_banner(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
    artist: &str,
    clear_is_facet: bool,
) -> bool {
    let Some(cached) = ensure_hero_banner_cache(app, artist, None).cloned() else {
        return false;
    };
    let Some(first) = app.get_track(cached.sample_track_id).cloned() else {
        return false;
    };

    let bundle = app.artist_art.resolve_bundle_cached(artist, Some(&first));
    let portrait_path = bundle.primary_portrait().map(std::path::Path::to_path_buf);
    let backdrop_path = bundle
        .backdrop_paths()
        .first()
        .cloned()
        .filter(|bp| Some(bp) != portrait_path.as_ref());

    let portrait_tex = portrait_path.as_deref().and_then(|p| {
        app.artist_art
            .get_or_request_image(p, 256)
            .map(|t| t.id())
    });
    let backdrop_tex = backdrop_path
        .as_deref()
        .or(portrait_path.as_deref())
        .and_then(|p| {
            app.artist_art
                .get_or_request_image(p, 1280)
                .map(|t| (t.id(), t.resolution()))
        });

    let album_fallback_art = if portrait_tex.is_none() {
        app.artwork_cache
            .borrow_mut()
            .get_or_request_thumb_for_track(&first)
    } else {
        None
    };
    let portrait_id = portrait_tex.or_else(|| album_fallback_art.map(|(id, _)| id));
    let hero_accent = album_fallback_art
        .and_then(|(_, rgb)| rgb.map(|c| Color32::from_rgb(c[0], c[1], c[2])))
        .unwrap_or(tokens.accent);

    let albums_s = plural_count_noun(
        cached.album_count,
        "common.album_singular",
        "common.album_plural",
    );
    let tracks_s = cached.track_count.to_string();
    let dur_s = format_duration_ms(cached.total_ms);
    let plays_s = plural_count_noun(
        cached.total_plays as usize,
        "common.play_singular",
        "common.play_plural",
    );
    let stats_line = tf(
        "playlist.artist_stats",
        &[
            ("albums", &albums_s),
            ("tracks", &tracks_s),
            ("duration", &dur_s),
            ("plays", &plays_s),
        ],
    );

    let fetching_photo = app.artist_art.is_fetching(artist);
    let (frame_rect, _) = draw_hero_card_frame(
        ui,
        tokens.bg_surface,
        hero_accent,
        8.0,
        12,
        10,
        backdrop_tex,
        |ui| {
            ui.horizontal(|ui| {
                let side = 82.0;
                if let Some(pid) = portrait_id {
                    let img_resp =
                        ui.add(egui::Image::new((pid, Vec2::splat(side))).corner_radius(10.0));
                    ui.painter().rect_stroke(
                        img_resp.rect,
                        10.0,
                        egui::Stroke::new(
                            1.5,
                            Color32::from_rgba_unmultiplied(
                                hero_accent.r(),
                                hero_accent.g(),
                                hero_accent.b(),
                                150,
                            ),
                        ),
                        egui::StrokeKind::Outside,
                    );
                } else {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
                    ui.painter().rect_filled(r, 10.0, tokens.bg_elevated);
                    crate::icons::paint_icon(
                        ui.painter(),
                        r.shrink(22.0),
                        IconKind::Disc,
                        tokens.text_muted,
                    );
                }
                ui.add_space(10.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.label(
                        RichText::new(t("playlist.artist_badge"))
                            .small()
                            .strong()
                            .color(tokens.accent),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(artist)
                                .size(20.0)
                                .strong()
                                .color(tokens.text_primary),
                        )
                        .truncate(),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(&stats_line).small().color(tokens.text_muted),
                        )
                        .truncate(),
                    );
                    ui.add_space(2.0);
                    ui.horizontal_wrapped(|ui| {
                        if icon_button(
                            ui,
                            IconKind::Play,
                            Vec2::splat(22.0),
                            t("library.play_artist"),
                            true,
                            tokens.accent,
                        )
                        .clicked()
                        {
                            action.queue.play_tracks_ids =
                                Some((app.playlist.visible_track_ids.clone(), false));
                        }
                        if ui.small_button(t("library.play_artist")).clicked() {
                            action.queue.play_tracks_ids =
                                Some((app.playlist.visible_track_ids.clone(), false));
                        }
                        if ui.small_button(t("common.shuffle")).clicked() {
                            action.queue.play_tracks_ids =
                                Some((app.playlist.visible_track_ids.clone(), true));
                        }
                        if ui.small_button(t("playlist.add_queue_short")).clicked() {
                            action.queue.queue_add =
                                Some((app.playlist.visible_track_ids.clone(), false));
                        }
                        if ui
                            .small_button(t("playlist.set_image"))
                            .on_hover_text(t("playlist.set_image_tip"))
                            .clicked()
                        {
                            action.tools.pick_artist_image = Some(artist.to_string());
                        }
                        let fetch_lbl = if fetching_photo {
                            t("playlist.fetching")
                        } else {
                            t("playlist.fetch_photo")
                        };
                        if ui
                            .add_enabled(
                                !fetching_photo,
                                egui::Button::new(RichText::new(fetch_lbl).small()),
                            )
                            .on_hover_text(t("playlist.fetch_photo_tip"))
                            .clicked()
                        {
                            action.tools.fetch_artist_art = Some(artist.to_string());
                        }
                        if ui.small_button(t("library.show_all")).clicked() {
                            if clear_is_facet {
                                action.library.facet_reset = true;
                            } else {
                                action.library.album_filter = Some(None);
                            }
                        }
                    });
                });
            });
        },
    );
    let (img_hovered, img_dropped) = os_image_drop_state(ui, &app.os_drop_frame);
    if crate::panes::rect_contains_os_pointer(ui, frame_rect, app.os_drop_frame.cursor_pos) {
        if img_hovered {
            ui.painter().rect_stroke(
                frame_rect.shrink(1.0),
                8.0,
                egui::Stroke::new(2.0, tokens.accent),
                egui::StrokeKind::Inside,
            );
        }
        if !img_dropped.is_empty() {
            action.tools.drop_artist_image = Some((artist.to_string(), img_dropped));
        }
    }
    true
}

