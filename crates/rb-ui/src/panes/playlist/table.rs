use super::group_header::draw_group_header_cell;
use super::menus::{draw_column_header_context_menu, draw_track_context_menu};
use crate::KassetteApp;
use crate::icons::{IconKind, paint_icon};
use crate::panes::{DragTracksPayload, PendingAction};
use crate::playlist_state::PlaylistDisplayRow;
use crate::theme::{SavedScrollbarStyle, ThemeTokens, restore_kassette_scrollbar};
use eframe::egui;
use egui::{Align, Color32, Pos2, Rect, RichText, Sense, Vec2};
use egui_table::{CellInfo, HeaderCellInfo, TableDelegate};
use rb_core::{Track, TrackId};
use rb_titlefmt::StyledSpan;

use std::sync::Arc;

pub(super) struct PlaylistTableDelegate<'a> {
    pub(super) app: &'a KassetteApp,
    pub(super) action: &'a mut PendingAction,
    pub(super) tokens: ThemeTokens,
    pub(super) backdrop_rendered: bool,
    pub(super) can_reorder: bool,
    pub(super) grouped: bool,
    pub(super) table_x_range: (f32, f32),
    pub(super) last_eval_row: Option<(TrackId, Arc<Vec<Vec<StyledSpan>>>)>,
    pub(super) col0_buf: String,
    pub(super) header_dividers: Vec<(usize, f32, egui::Rangef)>,
    pub(super) external_drop_pos: Option<Pos2>,
    pub(super) hover_drop_insert: Option<(usize, f32)>,
    pub(super) header_bottom_y: Option<f32>,
    pub(super) last_row_bottom: Option<(usize, f32)>,
    pub(super) saved_scroll_style: Option<SavedScrollbarStyle>,
}

impl<'a> TableDelegate for PlaylistTableDelegate<'a> {
    fn header_cell_ui(&mut self, ui: &mut egui::Ui, cell: &HeaderCellInfo) {
        if let Some(ref saved) = self.saved_scroll_style {
            restore_kassette_scrollbar(ui, saved);
        }
        let col_nr = cell.col_range.start;
        let base_title = self
            .app
            .columns
            .get(col_nr)
            .map(|c| c.title.as_str())
            .unwrap_or("");
        let rect = ui.max_rect();
        ui.painter()
            .rect_filled(rect, 0.0, self.tokens.table_header_fill(self.backdrop_rendered));
        if self.app.playlist.dragging_col == Some(col_nr) {
            ui.painter()
                .rect_filled(rect, 0.0, self.tokens.accent.gamma_multiply(0.18));
        }
        ui.painter().hline(
            rect.left()..=rect.right(),
            rect.bottom(),
            egui::Stroke::new(1.0, self.tokens.border_subtle),
        );
        // Leave the column edge resize grab zone unobstructed while letting the header body
        // be clicked to sort or dragged to reposition columns.
        let edge_pad = ui.style().interaction.resize_grab_radius_side.max(4.0) + 1.0;
        let drag_left = if col_nr > 0 {
            (rect.left() + edge_pad).min(rect.center().x)
        } else {
            rect.left()
        };
        let drag_right = (rect.right() - edge_pad).max(rect.center().x);
        if !ui.is_sizing_pass() {
            self.header_bottom_y = Some(rect.bottom());
            let clip = ui.clip_rect();
            if rect.right() >= clip.left() - 0.5 && rect.right() <= clip.right() + 0.5 {
                self.header_dividers
                    .push((col_nr, rect.right(), rect.y_range()));
            }
        }
        let drag_rect = Rect::from_min_max(
            Pos2::new(drag_left, rect.top()),
            Pos2::new(drag_right, rect.bottom()),
        );
        let resp = ui.interact(
            drag_rect,
            ui.scope_id().with(("hdr", col_nr)),
            if col_nr > 0 {
                Sense::click_and_drag()
            } else {
                Sense::click()
            },
        );
        if resp.clicked() && col_nr > 0 {
            self.action.playlist.toggle_sort_col = Some(col_nr);
        }
        if col_nr > 0 && resp.drag_started_by(egui::PointerButton::Primary) {
            self.action.playlist.set_dragging_col = Some(Some(col_nr));
        }
        if col_nr > 0
            && let Some(src_col) = self.app.playlist.dragging_col
            && src_col != col_nr
            && ui.rect_contains_pointer(rect)
        {
            let x = if col_nr < src_col {
                rect.left() + 1.0
            } else {
                rect.right() - 1.0
            };
            ui.painter().line_segment(
                [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
                egui::Stroke::new(2.5, self.tokens.accent),
            );
            if ui.input(|i| i.pointer.any_released()) {
                self.action.playlist.reorder_column = Some((src_col, col_nr));
            }
        }
        resp.context_menu(|ui| {
            draw_column_header_context_menu(self.app, self.action, ui, col_nr);
        });
        egui::Frame::NONE
            .inner_margin(egui::Margin::symmetric(6, 3))
            .show(ui, |ui| {
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if let Some((c, asc)) = self.app.playlist.sort_col
                        && c == col_nr
                    {
                        let (ico_r, _) = ui.allocate_exact_size(Vec2::splat(11.0), Sense::hover());
                        let icon = if asc {
                            IconKind::ChevronUp
                        } else {
                            IconKind::ChevronDown
                        };
                        paint_icon(ui.painter(), ico_r, icon, self.tokens.accent);
                    }
                    ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(base_title)
                                    .strong()
                                    .small()
                                    .color(self.tokens.text_muted),
                            )
                            .truncate(),
                        );
                    });
                });
            });
    }

    fn row_ui(&mut self, ui: &mut egui::Ui, row_nr: u64) {
        let display_nr = row_nr as usize;
        let row_idx = if self.grouped {
            match self.app.playlist.display_rows.get(display_nr) {
                Some(PlaylistDisplayRow::TrackRow(r)) => *r,
                Some(PlaylistDisplayRow::GroupHeader { .. }) | None => return,
            }
        } else {
            display_nr
        };
        let Some(&tid) = self.app.playlist.visible_track_ids.get(row_idx) else {
            return;
        };

        let row_rect = ui.max_rect();
        let is_playing = self.app.playback.playing_track_id == Some(tid);
        let is_selected = self.app.playlist.selected_rows.contains(&row_idx);
        let is_hovered =
            ui.ctx().dragged_id().is_none() && ui.rect_contains_pointer(row_rect);
        let is_drag_source = self.can_reorder
            && self.app.playlist.dragging_row.is_some_and(|src| {
                src == row_idx
                    || (self.app.playlist.selected_rows.contains(&src)
                        && self.app.playlist.selected_rows.contains(&row_idx))
            });

        let painter = ui.painter();
        if self.app.appearance.theme.alternating_row_bg
            && display_nr % 2 == 1
            && !is_selected
            && !is_hovered
        {
            painter.rect_filled(
                row_rect,
                0.0,
                self.tokens.row_alt_fill(self.backdrop_rendered),
            );
        }
        if is_playing {
            painter.rect_filled(row_rect, 0.0, self.tokens.accent_soft);
        }
        if is_hovered {
            let hover_fill = if is_selected {
                self.tokens.bg_hover.gamma_multiply(0.35)
            } else if self.backdrop_rendered {
                self.tokens.bg_hover.gamma_multiply(0.65)
            } else {
                ui.visuals().table_hovered_row_fill()
            };
            painter.rect_filled(row_rect, 0.0, hover_fill);
        }
        if is_drag_source {
            painter.rect_filled(row_rect, 0.0, self.tokens.accent.gamma_multiply(0.14));
        }
    }

    fn cell_ui(&mut self, ui: &mut egui::Ui, cell: &CellInfo) {
        if let Some(ref saved) = self.saved_scroll_style {
            restore_kassette_scrollbar(ui, saved);
        }
        let display_nr = cell.row_nr as usize;
        if !ui.is_sizing_pass() {
            let row_rect = ui.max_rect();
            let row_insert = if self.grouped {
                match self.app.playlist.display_rows.get(display_nr) {
                    Some(PlaylistDisplayRow::GroupHeader {
                        track_rows,
                        collapsed,
                        ..
                    }) => Some((
                        track_rows.start,
                        if *collapsed {
                            track_rows.end
                        } else {
                            track_rows.start
                        },
                        track_rows.end,
                    )),
                    Some(PlaylistDisplayRow::TrackRow(r)) => Some((*r, *r + 1, *r + 1)),
                    None => None,
                }
            } else if display_nr < self.app.playlist.visible_track_ids.len() {
                Some((display_nr, display_nr + 1, display_nr + 1))
            } else {
                None
            };
            if let Some((before_idx, after_idx, end_idx)) = row_insert {
                let replace_bottom = self
                    .last_row_bottom
                    .is_none_or(|(_, y)| row_rect.bottom() >= y);
                if replace_bottom {
                    self.last_row_bottom = Some((end_idx, row_rect.bottom()));
                }
                if self.hover_drop_insert.is_none()
                    && let Some(pos) = self.external_drop_pos
                    && (self.table_x_range.0..=self.table_x_range.1).contains(&pos.x)
                    && (row_rect.top()..=row_rect.bottom()).contains(&pos.y)
                {
                    let (insert_vis_idx, line_y) = if pos.y < row_rect.center().y {
                        (before_idx, row_rect.top() + 1.0)
                    } else {
                        (after_idx, row_rect.bottom() - 1.0)
                    };
                    self.hover_drop_insert = Some((insert_vis_idx, line_y));
                }
            }
        }
        let row_idx = if self.grouped {
            match self.app.playlist.display_rows.get(display_nr) {
                Some(header @ PlaylistDisplayRow::GroupHeader { .. }) => {
                    draw_group_header_cell(
                        self.app,
                        self.action,
                        self.tokens,
                        self.backdrop_rendered,
                        ui,
                        display_nr,
                        cell.col_nr,
                        header,
                    );
                    return;
                }
                Some(PlaylistDisplayRow::TrackRow(r)) => *r,
                None => return,
            }
        } else {
            display_nr
        };

        let Some(&tid) = self.app.playlist.visible_track_ids.get(row_idx) else {
            return;
        };
        let Some(track) = self.app.get_track(tid) else {
            return;
        };

        let is_rating_stars_col = self
            .app
            .columns
            .get(cell.col_nr)
            .is_some_and(|c| c.pattern.trim().eq_ignore_ascii_case("%rating_stars%"));

        let is_playing = self.app.playback.playing_track_id == Some(tid);

        let cell_rect = ui.max_rect();
        let select_mod =
            ui.input(|i| i.modifiers.ctrl || i.modifiers.command || i.modifiers.shift);
        let resp = ui.interact(
            cell_rect,
            ui.scope_id().with((row_idx, cell.col_nr)),
            if select_mod {
                Sense::click()
            } else {
                Sense::click_and_drag()
            },
        );
        let hover_star = handle_track_cell_interactions(
            self.app,
            self.action,
            self.tokens,
            ui,
            &resp,
            cell_rect,
            self.table_x_range,
            row_idx,
            tid,
            track,
            is_rating_stars_col,
            self.can_reorder,
        );

        resp.context_menu(|ui| {
            draw_track_context_menu(self.app, self.action, ui, row_idx, track, self.can_reorder);
        });

        let col0_text: &str = if cell.col_nr == 0 {
            format_col0_into(&self.app.playback, row_idx, tid, is_playing, &mut self.col0_buf)
        } else {
            ""
        };
        let spans: &[StyledSpan] = if cell.col_nr == 0 || is_rating_stars_col {
            &[]
        } else {
            let needs_fetch = self
                .last_eval_row
                .as_ref()
                .is_none_or(|(last_tid, _)| *last_tid != tid);
            if needs_fetch {
                self.last_eval_row = Some((tid, self.app.eval_track_cells(track)));
            }
            self.last_eval_row
                .as_ref()
                .and_then(|(_, row)| row.get(cell.col_nr))
                .map(Vec::as_slice)
                .unwrap_or(&[])
        };

        render_track_cell_contents(
            self.tokens,
            ui,
            cell_rect,
            cell.col_nr,
            track,
            is_playing,
            is_rating_stars_col,
            hover_star,
            col0_text,
            spans,
        );
    }

    fn row_top_offset(&self, _ctx: &egui::Context, _table_id: egui::Id, row_nr: u64) -> f32 {
        if self.grouped {
            let nr = row_nr as usize;
            if let Some(&y) = self.app.playlist.display_row_offsets.get(nr) {
                return y;
            }
            let last_y = self.app.playlist.display_row_offsets.last().copied().unwrap_or(0.0);
            let extra = nr.saturating_sub(self.app.playlist.display_row_offsets.len().saturating_sub(1));
            last_y + extra as f32 * self.default_row_height()
        } else {
            row_nr as f32 * self.default_row_height()
        }
    }

    fn default_row_height(&self) -> f32 {
        self.app.appearance.theme.row_height
    }

    fn is_row_selected(&self, row_nr: u64) -> bool {
        let nr = row_nr as usize;
        if self.grouped {
            match self.app.playlist.display_rows.get(nr) {
                Some(PlaylistDisplayRow::TrackRow(r)) => self.app.playlist.selected_rows.contains(r),
                Some(PlaylistDisplayRow::GroupHeader { track_rows, .. }) => {
                    !track_rows.is_empty()
                        && track_rows.clone().all(|r| self.app.playlist.selected_rows.contains(&r))
                }
                None => false,
            }
        } else {
            self.app.playlist.selected_rows.contains(&nr)
        }
    }
}

pub(super) fn format_col0_into<'a>(
    _playback: &'a crate::playback::PlaybackController,
    row_idx: usize,
    _tid: TrackId,
    is_playing: bool,
    buf: &'a mut String,
) -> &'a str {
    if is_playing {
        ""
    } else {
        buf.clear();
        use std::fmt::Write;
        let _ = write!(buf, "{}", row_idx + 1);
        buf.as_str()
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_track_cell_interactions(
    app: &KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &egui::Ui,
    resp: &egui::Response,
    cell_rect: Rect,
    table_x_range: (f32, f32),
    row_idx: usize,
    tid: TrackId,
    track: &Track,
    is_rating_stars_col: bool,
    can_reorder: bool,
) -> Option<u8> {
    let mut star_clicked = false;
    let mut hover_star: Option<u8> = None;
    if is_rating_stars_col {
        if resp.hovered()
            && let Some(pos) = ui.ctx().input(|i| i.pointer.hover_pos())
            && cell_rect.contains(pos)
        {
            let rel_x = pos.x - (cell_rect.left() + 6.0);
            if (0.0..70.0).contains(&rel_x) {
                hover_star = Some(((rel_x / 14.0) as u8 + 1).clamp(1, 5));
            }
        }
        if resp.clicked()
            && let Some(pos) = resp.interact_pointer_pos()
        {
            let rel_x = pos.x - (cell_rect.left() + 6.0);
            if (0.0..70.0).contains(&rel_x) {
                let star = ((rel_x / 14.0) as u8 + 1).clamp(1, 5);
                let new_rating = if track.effective_rating() == Some(star) {
                    None
                } else {
                    Some(star)
                };
                action.tools.set_rating = Some((vec![track.id], new_rating));
                star_clicked = true;
            }
        }
    }
    let (ctrl, shift, primary_released, pos_opt, press_origin) = ui.input(|i| {
        (
            i.modifiers.ctrl || i.modifiers.command,
            i.modifiers.shift,
            i.pointer.primary_released(),
            i.pointer.interact_pos().or_else(|| i.pointer.latest_pos()),
            i.pointer.press_origin(),
        )
    });
    let on_star_hitbox = is_rating_stars_col
        && pos_opt.is_some_and(|p| (0.0..70.0).contains(&(p.x - (cell_rect.left() + 6.0))));
    let select_mod_released = (ctrl || shift)
        && !star_clicked
        && !on_star_hitbox
        && primary_released
        && app.playlist.dragging_row.is_none()
        && ui.ctx().dragged_id().is_none()
        && press_origin.is_some_and(|orig| (table_x_range.0..=table_x_range.1).contains(&orig.x))
        && pos_opt.is_some_and(|p| {
            p.x >= cell_rect.left()
                && p.x < cell_rect.right()
                && p.y >= cell_rect.top()
                && p.y < cell_rect.bottom()
                && ui.ctx().layer_id_at(p) == Some(ui.layer_id())
        });
    if (resp.clicked() && !star_clicked) || select_mod_released {
        action.playlist.click_row = Some((row_idx, ctrl, shift));
    }
    if resp.double_clicked() {
        action.playlist.play_row = Some(row_idx);
    }
    if resp.secondary_clicked() && !app.playlist.selected_rows.contains(&row_idx) {
        action.playlist.click_row = Some((row_idx, false, false));
    }
    if resp.drag_started_by(egui::PointerButton::Primary) {
        if can_reorder {
            action.playlist.set_dragging_row = Some(Some(row_idx));
        }
        let drag_ids: Vec<TrackId> =
            if app.playlist.selected_rows.contains(&row_idx) && app.playlist.selected_rows.len() > 1 {
                app.playlist
                    .selected_rows
                    .iter()
                    .filter_map(|&r| app.playlist.visible_track_ids.get(r).copied())
                    .collect()
            } else {
                vec![tid]
            };
        let count_s = drag_ids.len().to_string();
        let lbl = crate::i18n::tf("playlist.drag_tracks", &[("count", &count_s)]);
        resp.dnd_set_drag_payload(DragTracksPayload {
            source_playlist_idx: Some(app.playlist.active_idx),
            track_ids: drag_ids,
            label: lbl,
        });
    }
    if can_reorder
        && let Some(src_row) = app.playlist.dragging_row
        && src_row != row_idx
        && let Some(pos) = ui
            .ctx()
            .input(|i| i.pointer.interact_pos().or_else(|| i.pointer.latest_pos()))
        && (table_x_range.0..=table_x_range.1).contains(&pos.x)
        && (cell_rect.top()..=cell_rect.bottom()).contains(&pos.y)
        && ui.ctx().layer_id_at(pos) == Some(ui.layer_id())
    {
        let y = if row_idx < src_row {
            cell_rect.top() + 1.0
        } else {
            cell_rect.bottom() - 1.0
        };
        ui.painter().line_segment(
            [Pos2::new(cell_rect.left(), y), Pos2::new(cell_rect.right(), y)],
            egui::Stroke::new(2.5, tokens.accent),
        );
        if ui.input(|i| i.pointer.any_released()) && action.playlist.drag_drop_reorder.is_none() {
            action.playlist.drag_drop_reorder = Some((src_row, row_idx));
        }
    }
    hover_star
}

#[allow(clippy::too_many_arguments)]
fn render_track_cell_contents(
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
    cell_rect: Rect,
    col_nr: usize,
    track: &Track,
    is_playing: bool,
    is_rating_stars_col: bool,
    hover_star: Option<u8>,
    col0_text: &str,
    spans: &[StyledSpan],
) {
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(6, 2))
        .show(ui, |ui| {
            let default_color = if is_playing {
                tokens.accent
            } else {
                tokens.text_primary
            };
            if col_nr == 0 {
                ui.horizontal(|ui| {
                    if is_playing {
                        let (ico_r, _) =
                            ui.allocate_exact_size(Vec2::splat(11.0), Sense::hover());
                        paint_icon(ui.painter(), ico_r, IconKind::Play, tokens.accent);
                    }
                    if !col0_text.is_empty() {
                        let mut rt = RichText::new(col0_text).monospace().small();
                        rt = if is_playing {
                            rt.strong().color(default_color)
                        } else {
                            rt.color(tokens.text_muted)
                        };
                        ui.add(egui::Label::new(rt).truncate());
                    }
                });
            } else if is_rating_stars_col {
                let cur = hover_star.or_else(|| track.effective_rating()).unwrap_or(0);
                let star_y = cell_rect.center().y;
                let star_painter = ui.painter_at(cell_rect);
                for star in 1..=5_u8 {
                    let filled = star <= cur;
                    let col = if filled {
                        if hover_star.is_some() {
                            tokens.accent
                        } else {
                            tokens.rating_star
                        }
                    } else {
                        tokens.text_muted.gamma_multiply(0.6)
                    };
                    let cx = cell_rect.left() + 6.0 + (star as f32 - 0.5) * 14.0;
                    let star_rect =
                        Rect::from_center_size(Pos2::new(cx, star_y), Vec2::splat(12.0));
                    paint_icon(
                        &star_painter,
                        star_rect,
                        if filled {
                            IconKind::Star
                        } else {
                            IconKind::StarOutline
                        },
                        col,
                    );
                }
            } else if spans.len() <= 1 && spans.first().is_none_or(|s| s.color.is_none()) {
                let text = spans.first().map(|s| s.text.as_str()).unwrap_or("");
                let mut rt = RichText::new(text);
                if is_playing {
                    rt = rt.strong();
                }
                ui.add(egui::Label::new(rt.color(default_color)).truncate());
            } else {
                let font_id = egui::FontSelection::Default.resolve(ui.style());
                let mut job = egui::text::LayoutJob::default();
                job.wrap.max_rows = 1;
                job.wrap.break_anywhere = true;
                for span in spans {
                    if span.text.is_empty() {
                        continue;
                    }
                    let color = if let Some([r, g, b]) = span.color {
                        Color32::from_rgb(r, g, b)
                    } else {
                        default_color
                    };
                    job.append(
                        &span.text,
                        0.0,
                        egui::text::TextFormat {
                            font_id: font_id.clone(),
                            color,
                            ..Default::default()
                        },
                    );
                }
                ui.add(egui::Label::new(job).truncate());
            }
        });
}

