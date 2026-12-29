mod albums;
mod artists;

pub(crate) use albums::AlbumGridCache;
pub(crate) use artists::ArtistGridCache;

use crate::SondeApp;
use crate::icons::{IconKind, contrast_ink, paint_icon};
use crate::panes::PendingAction;
use crate::album_cards::GridEntityMode;
use crate::theme::{SondeScrollAreaExt, ThemeTokens};
use eframe::egui;
use egui::{Pos2, Rect, Sense, Stroke, Vec2};
use rb_core::TrackId;
use std::collections::HashSet;

pub(super) fn render_grid_view(
    app: &mut SondeApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    match app.browser.grid_mode {
        GridEntityMode::Albums => albums::render_album_cards_grid(app, action, tokens, ui),
        GridEntityMode::Artists => artists::render_artist_cards_grid(app, action, tokens, ui),
    }
}

/// Applies single, Ctrl-toggle, or Shift-range selection over a filtered/sorted grid `indices` slice.
pub(crate) fn update_grid_selection<K: Eq + std::hash::Hash + Clone>(
    selected: &mut HashSet<K>,
    anchor: &mut Option<K>,
    indices: &[usize],
    clicked_vis_idx: usize,
    key_at: impl Fn(usize) -> K,
    ctrl: bool,
    shift: bool,
) {
    let Some(&clicked_card_idx) = indices.get(clicked_vis_idx) else {
        return;
    };
    let clicked_key = key_at(clicked_card_idx);
    if shift {
        let anchor_pos = anchor
            .as_ref()
            .and_then(|a| indices.iter().position(|&ci| &key_at(ci) == a));
        if let Some(a_pos) = anchor_pos {
            if !ctrl {
                selected.clear();
            }
            let (lo, hi) = if a_pos <= clicked_vis_idx {
                (a_pos, clicked_vis_idx)
            } else {
                (clicked_vis_idx, a_pos)
            };
            for &ci in &indices[lo..=hi] {
                selected.insert(key_at(ci));
            }
        } else {
            if !ctrl {
                selected.clear();
            }
            selected.insert(clicked_key.clone());
            *anchor = Some(clicked_key);
        }
    } else if ctrl {
        if !selected.remove(&clicked_key) {
            selected.insert(clicked_key.clone());
        }
        *anchor = Some(clicked_key);
    } else if selected.len() == 1 && selected.contains(&clicked_key) {
        selected.clear();
        *anchor = None;
    } else {
        selected.clear();
        selected.insert(clicked_key.clone());
        *anchor = Some(clicked_key);
    }
}

/// Collects deduplicated `TrackId`s across all selected cards in current `indices` order.
pub(crate) fn collect_selected_grid_tracks<'a>(
    indices: &[usize],
    is_selected: impl Fn(usize) -> bool,
    track_ids_of: impl Fn(usize) -> &'a [TrackId],
) -> Vec<TrackId> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for &ci in indices {
        if is_selected(ci) {
            for &tid in track_ids_of(ci) {
                if seen.insert(tid) {
                    out.push(tid);
                }
            }
        }
    }
    out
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
        .show_rows_sonde(ui, card_h + gap, num_rows, |ui, row_range| {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_selection_supports_plain_ctrl_and_shift_range() {
        let keys = ["a", "b", "c", "d", "e"];
        let indices = [0_usize, 1, 2, 3, 4];
        let mut selected = HashSet::new();
        let mut anchor = None;

        // Plain click selects "b" and sets anchor
        update_grid_selection(&mut selected, &mut anchor, &indices, 1, |i| keys[i], false, false);
        assert_eq!(selected, HashSet::from(["b"]));
        assert_eq!(anchor, Some("b"));

        // Shift+click on "d" selects range ["b", "c", "d"] keeping anchor "b"
        update_grid_selection(&mut selected, &mut anchor, &indices, 3, |i| keys[i], false, true);
        assert_eq!(selected, HashSet::from(["b", "c", "d"]));
        assert_eq!(anchor, Some("b"));

        // Shift+click on "a" reverses range around anchor "b" -> ["a", "b"]
        update_grid_selection(&mut selected, &mut anchor, &indices, 0, |i| keys[i], false, true);
        assert_eq!(selected, HashSet::from(["a", "b"]));
        assert_eq!(anchor, Some("b"));

        // Ctrl+click toggles "e" on without clearing ["a", "b"]
        update_grid_selection(&mut selected, &mut anchor, &indices, 4, |i| keys[i], true, false);
        assert_eq!(selected, HashSet::from(["a", "b", "e"]));
        assert_eq!(anchor, Some("e"));

        // Ctrl+click toggles "b" off
        update_grid_selection(&mut selected, &mut anchor, &indices, 1, |i| keys[i], true, false);
        assert_eq!(selected, HashSet::from(["a", "e"]));

        // Plain click on "e" collapses multi-selection to single ["e"]
        update_grid_selection(&mut selected, &mut anchor, &indices, 4, |i| keys[i], false, false);
        assert_eq!(selected, HashSet::from(["e"]));

        // Plain click on already-solely-selected "e" clears selection
        update_grid_selection(&mut selected, &mut anchor, &indices, 4, |i| keys[i], false, false);
        assert!(selected.is_empty());
        assert_eq!(anchor, None);
    }

    #[test]
    fn collect_selected_grid_tracks_preserves_order_and_deduplicates() {
        let track_lists = [
            vec![TrackId(1), TrackId(2)],
            vec![TrackId(2), TrackId(3)],
            vec![TrackId(4)],
        ];
        let indices = [2_usize, 0, 1];
        let out = collect_selected_grid_tracks(
            &indices,
            |ci| ci != 2,
            |ci| &track_lists[ci],
        );
        assert_eq!(out, vec![TrackId(1), TrackId(2), TrackId(3)]);
    }
}

