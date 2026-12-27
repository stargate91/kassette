mod album;
mod artist;
mod model;

pub(crate) use model::HeroBannerCache;

use crate::KassetteApp;
use crate::i18n::{t, tf};
use crate::panes::PendingAction;
use crate::slideshow::{PORTRAIT_FOCUS_Y, compute_cover_uv_with_focus};
use crate::theme::ThemeTokens;
use album::draw_album_hero_banner;
use artist::draw_artist_hero_banner;
use eframe::egui;
use egui::{Align, Color32, Pos2, Rect, RichText, Stroke};
use model::resolve_facet_hero_target;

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
                false,
            );
        } else if !draw_artist_hero_banner(app, action, tokens, ui, &filter_artist, false) {
            draw_album_hero_banner(app, action, tokens, ui, &filter_artist, None, false);
        }
        ui.add_space(4.0);
    } else if let Some((ref node_label, _)) = app.playlist.library_node_filter {
        let count_s = app.playlist.visible_track_ids.len().to_string();
        let text = tf(
            "playlist.library_filter_bar",
            &[("label", node_label), ("count", &count_s)],
        );
        if draw_filter_chip_bar(ui, &text, tokens.accent) {
            action.library.library_node_filter = Some(None);
        }
    } else if app.facets.has_active_filter() {
        if let Some((facet_artist, facet_album_opt)) = resolve_facet_hero_target(&app.facets)
            && !app.playlist.visible_track_ids.is_empty()
        {
            if let Some(ref album_name) = facet_album_opt {
                let effective_artist = if facet_artist.is_empty() {
                    app.playlist
                        .visible_track_ids
                        .first()
                        .and_then(|id| app.get_track(*id))
                        .and_then(|t| {
                            t.tags
                                .get_first("ALBUM ARTIST")
                                .or_else(|| t.tags.get_first("ARTIST"))
                        })
                        .unwrap_or("")
                        .to_string()
                } else {
                    facet_artist
                };
                draw_album_hero_banner(
                    app,
                    action,
                    tokens,
                    ui,
                    &effective_artist,
                    Some(album_name.as_str()),
                    true,
                );
                ui.add_space(4.0);
                return;
            }
            if draw_artist_hero_banner(app, action, tokens, ui, &facet_artist, true) {
                ui.add_space(4.0);
                return;
            }
        }
        let active_parts: Vec<&str> = app
            .facets
            .selected
            .iter()
            .filter_map(|s| s.as_deref())
            .collect();
        let parts_s = active_parts.join(" · ");
        let count_s = app.playlist.visible_track_ids.len().to_string();
        let text = tf(
            "playlist.facets_filter_bar",
            &[("parts", &parts_s), ("count", &count_s)],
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
            if ui.small_button(t("library.show_all")).clicked() {
                reset_clicked = true;
            }
            ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                ui.add(egui::Label::new(RichText::new(label).small().color(accent)).truncate());
            });
        },
    );
    reset_clicked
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
pub(super) fn draw_hero_card_frame(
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
        .stroke(Stroke::new(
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
        let uv = compute_cover_uv_with_focus(bg_rect.size(), bg_size, 0.5, PORTRAIT_FOCUS_Y);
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
}

