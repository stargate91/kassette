mod albums;
mod artists;

pub(crate) use albums::AlbumGridCache;
pub(crate) use artists::ArtistGridCache;

use crate::KassetteApp;
use crate::icons::{IconKind, contrast_ink, paint_icon};
use crate::panes::PendingAction;
use crate::album_cards::GridEntityMode;
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
use eframe::egui;
use egui::{Pos2, Rect, Sense, Stroke, Vec2};

pub(super) fn render_grid_view(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    match app.browser.grid_mode {
        GridEntityMode::Albums => albums::render_album_cards_grid(app, action, tokens, ui),
        GridEntityMode::AlbumArtists | GridEntityMode::Artists => {
            artists::render_artist_cards_grid(app, action, tokens, ui)
        }
    }
}

pub(super) fn draw_virtual_card_grid(
    ui: &mut egui::Ui,
    id_salt: &str,
    item_count: usize,
    mut draw_item: impl FnMut(&mut egui::Ui, usize, f32, f32, f32),
) {
    let avail_w = ui.available_width().max(110.0);
    let gap = 10.0;
    let cols = ((avail_w + gap) / (156.0 + gap)).floor().max(1.0) as usize;
    let card_w = ((avail_w - gap * (cols as f32 - 1.0) - 10.0) / cols as f32).max(96.0);
    let art_side = card_w - 12.0;
    let small_h = ui.text_style_height(&egui::TextStyle::Small);
    let card_h = art_side + (small_h * 2.0 + 14.0).max(50.0);
    let num_rows = item_count.div_ceil(cols);

    egui::ScrollArea::vertical()
        .id_salt(id_salt)
        .auto_shrink([false, false])
        .show_rows_kassette(ui, card_h + gap, num_rows, |ui, row_range| {
            for r in row_range {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    let start = r * cols;
                    let end = (start + cols).min(item_count);
                    for idx in start..end {
                        draw_item(ui, idx, card_w, card_h, art_side);
                    }
                });
                ui.add_space(gap);
            }
        });
}

pub(super) fn allocate_card_shell(
    ui: &mut egui::Ui,
    tokens: ThemeTokens,
    card_w: f32,
    card_h: f32,
    art_side: f32,
    is_selected: bool,
) -> (Rect, Rect, egui::Response, bool) {
    let (card_rect, resp) =
        ui.allocate_exact_size(Vec2::new(card_w, card_h), Sense::click_and_drag());
    let hovered = resp.hovered() || ui.rect_contains_pointer(card_rect);

    let bg = if is_selected {
        tokens.accent_soft
    } else if hovered {
        tokens.bg_elevated
    } else {
        tokens.bg_surface
    };
    let border = if is_selected {
        Stroke::new(1.5, tokens.accent)
    } else if hovered {
        Stroke::new(1.0, tokens.accent.gamma_multiply(0.45))
    } else {
        Stroke::new(1.0, tokens.border_subtle)
    };

    let p = ui.painter_at(card_rect);
    p.rect_filled(card_rect, 7.0, bg);
    p.rect_stroke(card_rect, 7.0, border, egui::StrokeKind::Inside);

    let art_rect = Rect::from_min_size(card_rect.min + Vec2::splat(6.0), Vec2::splat(art_side));
    (card_rect, art_rect, resp, hovered)
}

pub(super) fn draw_card_hover_actions(
    ui: &mut egui::Ui,
    art_rect: Rect,
    id_salt: (&str, &str),
    tokens: ThemeTokens,
    play_tip: &str,
) -> bool {
    let op = ui.painter_at(art_rect);
    let play_r = Rect::from_min_size(
        Pos2::new(art_rect.right() - 32.0, art_rect.bottom() - 32.0),
        Vec2::splat(26.0),
    );

    let play_resp = ui.interact(play_r, ui.scope_id().with(("play", id_salt)), Sense::click());

    op.rect_filled(
        play_r,
        13.0,
        if play_resp.hovered() {
            tokens.accent.gamma_multiply(1.15)
        } else {
            tokens.accent
        },
    );
    paint_icon(
        &op,
        play_r.shrink(5.0),
        IconKind::Play,
        contrast_ink(tokens.accent),
    );

    play_resp.on_hover_text(play_tip).clicked()
}

