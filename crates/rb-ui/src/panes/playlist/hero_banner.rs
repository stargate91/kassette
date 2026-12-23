use crate::KassetteApp;
use crate::slideshow::compute_cover_uv;
use crate::icons::{IconKind, icon_button};
use crate::panes::{PendingAction, os_image_drop_state};
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{Align, Color32, Pos2, Rect, RichText, Sense, Vec2};
use rb_core::{TrackId, format_duration_ms};
use std::collections::HashSet;

#[derive(Clone)]
pub(crate) struct HeroBannerCache {
    artist: String,
    album: Option<String>,
    metadata_rev: u64,
    visible_len: usize,
    album_count: usize,
    track_count: usize,
    total_ms: u64,
    total_plays: u64,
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
        if let Some(ref album_name) = filter_album_opt
            && !album_name.trim().is_empty()
        {
            draw_album_hero_banner(
                app,
                action,
                tokens,
                ui,
                &filter_artist,
                Some(album_name.as_str()),
            );
        } else if draw_artist_hero_banner(app, action, tokens, ui, &filter_artist, false) {
            // Rendered full Roon-style Artist Hero Header
        } else {
            draw_album_hero_banner(app, action, tokens, ui, &filter_artist, None);
        }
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
        if let Some(facet_artist) = single_selected_artist_facet(app)
            && !app.playlist.visible_track_ids.is_empty()
            && draw_artist_hero_banner(app, action, tokens, ui, &facet_artist, true)
        {
            ui.add_space(4.0);
            return;
        }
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

fn single_selected_artist_facet(app: &KassetteApp) -> Option<String> {
    let mut selected_col: Option<(usize, &str)> = None;
    for (idx, val_opt) in app.facets.selected.iter().enumerate() {
        if let Some(val) = val_opt.as_deref() {
            if selected_col.is_some() {
                return None;
            }
            selected_col = Some((idx, val));
        }
    }
    let (idx, val) = selected_col?;
    let pat = app.facets.patterns.get(idx)?.trim().to_ascii_lowercase();
    if (pat == "%artist%" || pat == "%album artist%") && !val.starts_with('[') {
        Some(val.to_string())
    } else {
        None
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
        let mut total_plays = 0_u64;
        let mut albums: HashSet<String> = HashSet::new();
        let mut first_opt = None;
        for &id in &app.playlist.visible_track_ids {
            if let Some(t) = app.get_track(id) {
                if first_opt.is_none() {
                    first_opt = Some(t);
                }
                track_count += 1;
                total_ms = total_ms.saturating_add(t.effective_duration_ms());
                total_plays = total_plays.saturating_add(t.play_count as u64);
                let alb = t.tags.get_first("ALBUM").unwrap_or("").trim();
                if !alb.is_empty() {
                    albums.insert(alb.to_ascii_lowercase());
                }
            }
        }
        let first = first_opt?;
        let album_count = albums.len().max(usize::from(track_count > 0));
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
            album_count,
            track_count,
            total_ms,
            total_plays,
            sample_track_id: first.id,
            meta_summary: meta_parts.join(" · "),
        });
    }
    app.caches.hero_banner.as_ref()
}

fn draw_artist_hero_banner(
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

    let bundle = app.artist_art.resolve(artist, Some(&first));
    let portrait_path = bundle.primary_portrait().map(std::path::Path::to_path_buf);
    let backdrop_path = bundle
        .backdrop_paths()
        .first()
        .cloned()
        .filter(|bp| Some(bp) != portrait_path.as_ref());

    let portrait_tex = portrait_path.as_deref().and_then(|p| {
        app.artist_art
            .get_or_request_image(&app.bg_tx, p, 256)
            .map(|t| t.id())
    });
    let backdrop_tex = backdrop_path
        .as_deref()
        .or(portrait_path.as_deref())
        .and_then(|p| {
            app.artist_art
                .get_or_request_image(&app.bg_tx, p, 1280)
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

    let stats_line = format!(
        "{} album{} · {} tracks · {} · {} play{}",
        cached.album_count,
        if cached.album_count == 1 { "" } else { "s" },
        cached.track_count,
        format_duration_ms(cached.total_ms),
        cached.total_plays,
        if cached.total_plays == 1 { "" } else { "s" },
    );

    let fetching_photo = app.artist_art.is_fetching(artist);
    let (frame_rect, bg_rect) = draw_hero_card_frame(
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
                        RichText::new("ARTIST")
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
                            "Play Artist",
                            true,
                            tokens.accent,
                        )
                        .clicked()
                        {
                            action.queue.play_tracks_ids =
                                Some((app.playlist.visible_track_ids.clone(), false));
                        }
                        if ui.small_button("Play Artist").clicked() {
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
                            .small_button("Set Image...")
                            .on_hover_text("Pick or drop an image file onto this banner")
                            .clicked()
                        {
                            action.tools.pick_artist_image = Some(artist.to_string());
                        }
                        let fetch_lbl = if fetching_photo {
                            "Fetching..."
                        } else {
                            "Fetch Photo"
                        };
                        if ui
                            .add_enabled(!fetching_photo, egui::Button::new(RichText::new(fetch_lbl).small()))
                            .on_hover_text("Fetch artist portrait online and save locally")
                            .clicked()
                        {
                            action.tools.fetch_artist_art = Some(artist.to_string());
                        }
                        if ui.small_button("Show All").clicked() {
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
    let (img_hovered, img_dropped) = os_image_drop_state(ui);
    if ui.rect_contains_pointer(frame_rect) {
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
    let _ = bg_rect;
    true
}

fn build_horizontal_hero_scrim_mesh(rect: Rect, base: Color32) -> egui::Mesh {
    let mut mesh = egui::Mesh::default();
    let left = Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), 238);
    let mid = Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), 196);
    let right = Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), 72);
    let mid_x = rect.left() + rect.width() * 0.56;
    let v = |x: f32, y: f32, color: Color32| egui::epaint::Vertex {
        pos: Pos2::new(x, y),
        uv: egui::epaint::WHITE_UV,
        color,
    };
    mesh.vertices = vec![
        v(rect.left(), rect.top(), left),
        v(mid_x, rect.top(), mid),
        v(rect.right(), rect.top(), right),
        v(rect.left(), rect.bottom(), left),
        v(mid_x, rect.bottom(), mid),
        v(rect.right(), rect.bottom(), right),
    ];
    mesh.indices = vec![0, 1, 3, 1, 4, 3, 1, 2, 4, 2, 5, 4];
    mesh
}

#[allow(clippy::too_many_arguments)]
fn draw_hero_card_frame(
    ui: &mut egui::Ui,
    bg_surface: Color32,
    hero_accent: Color32,
    corner_radius: f32,
    pad_x: i8,
    pad_y: i8,
    backdrop_tex: Option<(egui::TextureId, [usize; 2])>,
    add_contents: impl FnOnce(&mut egui::Ui),
) -> (Rect, Rect) {
    let avail_w = ui.available_width().max(120.0);
    let stroke_w = 1.0_f32;
    let inner_w = (avail_w - pad_x as f32 * 2.0 - stroke_w * 2.0).max(60.0);
    let mut prepared = egui::Frame::new()
        .fill(bg_surface)
        .stroke(egui::Stroke::new(
            stroke_w,
            Color32::from_rgba_unmultiplied(hero_accent.r(), hero_accent.g(), hero_accent.b(), 110),
        ))
        .corner_radius(corner_radius)
        .inner_margin(egui::Margin::symmetric(pad_x, pad_y))
        .begin(ui);

    prepared.content_ui.set_min_width(inner_w);
    prepared.content_ui.set_max_width(inner_w);
    let bg_slot = prepared.content_ui.painter().add(egui::Shape::Noop);
    add_contents(&mut prepared.content_ui);

    let bg_rect = prepared
        .content_ui
        .min_rect()
        .expand2(egui::vec2(pad_x as f32, pad_y as f32));
    let bg_shape = if let Some((bg_id, bg_size)) = backdrop_tex {
        let uv = compute_cover_uv(bg_rect.size(), bg_size);
        let mut img_mesh = egui::Mesh::with_texture(bg_id);
        img_mesh.add_rect_with_uv(
            bg_rect,
            uv,
            Color32::from_rgba_unmultiplied(255, 255, 255, 115),
        );
        egui::Shape::Vec(vec![
            egui::Shape::mesh(img_mesh),
            egui::Shape::mesh(build_horizontal_hero_scrim_mesh(bg_rect, bg_surface)),
        ])
    } else {
        let tint = Color32::from_rgba_unmultiplied(
            hero_accent.r(),
            hero_accent.g(),
            hero_accent.b(),
            22,
        );
        egui::Shape::rect_filled(bg_rect, (corner_radius - 1.0).max(0.0), tint)
    };
    prepared.content_ui.painter().set(bg_slot, bg_shape);

    let resp = prepared.end(ui);
    (resp.rect, bg_rect)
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
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hero_card_frame_spans_width_and_keeps_inner_tint_contained() {
        let ctx = egui::Context::default();
        let mut rects = None;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(700.0, 300.0),
                )),
                ..Default::default()
            },
            |ui| {
                ui.allocate_ui(egui::vec2(620.0, 200.0), |ui| {
                    rects = Some(draw_hero_card_frame(
                        ui,
                        Color32::from_rgb(20, 24, 30),
                        Color32::GOLD,
                        6.0,
                        10,
                        8,
                        None,
                        |ui| {
                            ui.label("Short Title");
                        },
                    ));
                });
            },
        );
        out.textures_delta.clear();
        let (frame_rect, bg_rect) = rects.unwrap();
        assert!(
            frame_rect.width() >= 619.0 && frame_rect.width() <= 621.0,
            "expected full width frame around 620px, got {}",
            frame_rect.width()
        );
        assert!(bg_rect.left() >= frame_rect.left() && bg_rect.right() <= frame_rect.right());
        assert!(bg_rect.top() >= frame_rect.top() && bg_rect.bottom() <= frame_rect.bottom());
    }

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

