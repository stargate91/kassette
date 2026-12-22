use crate::KassetteApp;
use crate::icons::{IconKind, icon_button};
use crate::panes::PendingAction;
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{Align, Color32, RichText, Sense, Vec2};
use rb_core::{TrackId, format_duration_ms};

#[derive(Clone)]
pub(crate) struct HeroBannerCache {
    artist: String,
    album: Option<String>,
    metadata_rev: u64,
    visible_len: usize,
    track_count: usize,
    total_ms: u64,
    sample_track_id: TrackId,
    meta_summary: String,
}

pub(super) fn draw_active_filter_banner(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    if let Some((filter_artist, filter_album_opt)) = app.playlist.album_filter.clone()
        && !app.playlist.visible_track_ids.is_empty()
    {
        draw_album_hero_banner(
            app,
            action,
            tokens,
            ui,
            &filter_artist,
            filter_album_opt.as_deref(),
        );
        ui.add_space(4.0);
    } else if let Some((ref node_label, _)) = app.playlist.library_node_filter {
        let text = format!(
            "Library Filter: {node_label} ({} tracks)",
            app.playlist.visible_track_ids.len()
        );
        if draw_filter_chip_bar(ui, &text, tokens.accent) {
            action.library.library_node_filter = Some(None);
        }
    } else if app.facets.has_active_filter() {
        let active_parts: Vec<&str> = app
            .facets
            .selected
            .iter()
            .filter_map(|s| s.as_deref())
            .collect();
        let text = format!(
            "Facets Filter: {} ({} tracks)",
            active_parts.join(" · "),
            app.playlist.visible_track_ids.len()
        );
        if draw_filter_chip_bar(ui, &text, tokens.accent) {
            action.library.facet_reset = true;
        }
    }
}

/// Renders a single-row filter status bar bounded in height so the playlist table below retains its space.
fn draw_filter_chip_bar(ui: &mut egui::Ui, label: &str, accent: Color32) -> bool {
    let mut reset_clicked = false;
    let w = ui.available_width().max(60.0);
    ui.allocate_ui_with_layout(
        egui::vec2(w, 22.0),
        egui::Layout::right_to_left(Align::Center),
        |ui| {
            if ui.small_button("Show All").clicked() {
                reset_clicked = true;
            }
            ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                ui.add(egui::Label::new(RichText::new(label).small().color(accent)).truncate());
            });
        },
    );
    reset_clicked
}

fn ensure_hero_banner_cache<'a>(
    app: &'a mut KassetteApp,
    filter_artist: &str,
    filter_album: Option<&str>,
) -> Option<&'a HeroBannerCache> {
    let rev = app.catalog.metadata_rev();
    let vis_len = app.playlist.visible_track_ids.len();
    let hit = app.caches.hero_banner.as_ref().is_some_and(|c| {
        c.metadata_rev == rev
            && c.visible_len == vis_len
            && c.artist == filter_artist
            && c.album.as_deref() == filter_album
    });
    if !hit {
        let mut track_count = 0_usize;
        let mut total_ms = 0_u64;
        let mut first_opt = None;
        for &id in &app.playlist.visible_track_ids {
            if let Some(t) = app.get_track(id) {
                if first_opt.is_none() {
                    first_opt = Some(t);
                }
                track_count += 1;
                total_ms = total_ms.saturating_add(t.effective_duration_ms());
            }
        }
        let first = first_opt?;
        let year = first.tags.get_first("DATE").unwrap_or("").trim();
        let genre = first.tags.get_first("GENRE").unwrap_or("").trim();
        let sample_rate = first.audio.sample_rate;
        let codec = if first.audio.codec.trim().is_empty() {
            "PCM".to_string()
        } else {
            first.audio.codec.to_ascii_uppercase()
        };
        let mut meta_parts = Vec::new();
        if filter_album.is_some() && !filter_artist.trim().is_empty() {
            meta_parts.push(filter_artist.to_string());
        }
        if !year.is_empty() {
            meta_parts.push(year.to_string());
        }
        if !genre.is_empty() {
            meta_parts.push(genre.to_string());
        }
        meta_parts.push(format!("{codec} {sample_rate} Hz"));
        meta_parts.push(format!(
            "{track_count} tracks · {}",
            format_duration_ms(total_ms)
        ));
        app.caches.hero_banner = Some(HeroBannerCache {
            artist: filter_artist.to_string(),
            album: filter_album.map(str::to_string),
            metadata_rev: rev,
            visible_len: vis_len,
            track_count,
            total_ms,
            sample_track_id: first.id,
            meta_summary: meta_parts.join(" · "),
        });
    }
    app.caches.hero_banner.as_ref()
}

fn draw_album_hero_banner(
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
    let _ = (cached.track_count, cached.total_ms);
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

    let bg = Color32::from_rgba_unmultiplied(
        hero_accent.r(),
        hero_accent.g(),
        hero_accent.b(),
        22,
    );
    egui::Frame::new()
        .fill(tokens.bg_surface)
        .stroke(egui::Stroke::new(
            1.0,
            Color32::from_rgba_unmultiplied(hero_accent.r(), hero_accent.g(), hero_accent.b(), 110),
        ))
        .corner_radius(6.0)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.painter().rect_filled(ui.max_rect(), 6.0, bg);
            ui.horizontal(|ui| {
                if let Some(tid) = thumb_id {
                    ui.add(egui::Image::new((tid, Vec2::splat(62.0))).corner_radius(5.0));
                } else {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(62.0), Sense::hover());
                    ui.painter().rect_filled(r, 5.0, tokens.bg_elevated);
                }
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(title)
                            .size(16.0)
                            .strong()
                            .color(tokens.text_primary),
                    );
                    ui.label(
                        RichText::new(&cached.meta_summary)
                            .small()
                            .color(tokens.text_muted),
                    );
                    ui.horizontal(|ui| {
                        if icon_button(
                            ui,
                            IconKind::Play,
                            Vec2::splat(20.0),
                            "Play Album",
                            true,
                            tokens.accent,
                        )
                        .clicked()
                        {
                            action.queue.play_tracks_ids =
                                Some((app.playlist.visible_track_ids.clone(), false));
                        }
                        if ui.small_button("Shuffle").clicked() {
                            action.queue.play_tracks_ids =
                                Some((app.playlist.visible_track_ids.clone(), true));
                        }
                        if ui.small_button("+ Queue").clicked() {
                            action.queue.queue_add =
                                Some((app.playlist.visible_track_ids.clone(), false));
                        }
                        if ui
                            .small_button("DR")
                            .on_hover_text("Analyze Dynamic Range")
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
                        if ui.small_button("Show All").clicked() {
                            action.library.album_filter = Some(None);
                        }
                    });
                });
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_chip_bar_consumes_single_row_leaving_room_for_table() {
        let ctx = egui::Context::default();
        let mut remaining_h = 0.0_f32;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600.0, 400.0),
                )),
                ..Default::default()
            },
            |ui| {
                ui.allocate_ui(egui::vec2(500.0, 400.0), |ui| {
                    let _ = draw_filter_chip_bar(
                        ui,
                        "Facets Filter: Acid Arab · Musique De France (2 tracks)",
                        Color32::LIGHT_GREEN,
                    );
                    remaining_h = ui.available_height();
                });
            },
        );
        out.textures_delta.clear();
        assert!(
            remaining_h > 300.0,
            "filter chip bar swallowed vertical space: remaining_h={remaining_h}"
        );
    }
}

