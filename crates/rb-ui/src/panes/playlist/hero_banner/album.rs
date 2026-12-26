use super::draw_hero_card_frame;
use super::model::ensure_hero_banner_cache;
use crate::KassetteApp;
use crate::i18n::t;
use crate::icons::{IconKind, icon_button};
use crate::panes::PendingAction;
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{Color32, RichText, Sense, Vec2};

pub(super) fn draw_album_hero_banner(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
    filter_artist: &str,
    filter_album: Option<&str>,
) {
    let Some(cached) = ensure_hero_banner_cache(app, filter_artist, filter_album).cloned() else {
        return;
    };
    let Some(first) = app.get_track(cached.sample_track_id) else {
        return;
    };

    let art_res = app
        .artwork_cache
        .borrow_mut()
        .get_or_request_thumb_for_track(first);
    let thumb_id = art_res.map(|(id, _)| id);
    let hero_accent = art_res
        .and_then(|(_, rgb)| rgb.map(|c| Color32::from_rgb(c[0], c[1], c[2])))
        .unwrap_or(tokens.accent);

    let title = filter_album
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(filter_artist);

    draw_hero_card_frame(
        ui,
        tokens.bg_surface,
        hero_accent,
        6.0,
        10,
        8,
        None,
        |ui| {
            ui.horizontal(|ui| {
                if let Some(tid) = thumb_id {
                    ui.add(egui::Image::new((tid, Vec2::splat(62.0))).corner_radius(5.0));
                } else {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(62.0), Sense::hover());
                    ui.painter().rect_filled(r, 5.0, tokens.bg_elevated);
                }
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(title)
                                .size(16.0)
                                .strong()
                                .color(tokens.text_primary),
                        )
                        .truncate(),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(&cached.meta_summary)
                                .small()
                                .color(tokens.text_muted),
                        )
                        .truncate(),
                    );
                    ui.horizontal_wrapped(|ui| {
                        if icon_button(
                            ui,
                            IconKind::Play,
                            Vec2::splat(20.0),
                            t("library.play_album"),
                            true,
                            tokens.accent,
                        )
                        .clicked()
                        {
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
                            .small_button(t("playlist.dr_short"))
                            .on_hover_text(t("playlist.analyze_dr_tip"))
                            .clicked()
                        {
                            let tracks: Vec<_> = app
                                .playlist
                                .visible_track_ids
                                .iter()
                                .filter_map(|id| app.get_track(*id).cloned())
                                .collect();
                            action.tools.analyze_dr_tracks = Some((title.to_string(), tracks));
                        }
                        if ui.small_button(t("library.show_all")).clicked() {
                            action.library.album_filter = Some(None);
                        }
                    });
                });
            });
        },
    );
}

