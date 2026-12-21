use crate::RustbarApp;
use crate::icons::{IconKind, icon_button, paint_icon};
use crate::modals::PrefTab;
use crate::panes::{DragTracksPayload, PendingAction};
use crate::state::{ColumnSpec, PlaylistDisplayRow};
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{Align, Color32, Pos2, Rect, RichText, Sense, Vec2};
use egui_table::{CellInfo, HeaderCellInfo, TableDelegate};
use rb_core::{Track, TrackId, format_duration_ms};
use rb_titlefmt::StyledSpan;

use std::sync::Arc;

pub(super) struct PlaylistTableDelegate<'a> {
    pub(super) app: &'a RustbarApp,
    pub(super) action: &'a mut PendingAction,
    pub(super) tokens: ThemeTokens,
    pub(super) can_reorder: bool,
    pub(super) grouped: bool,
    pub(super) table_x_range: (f32, f32),
    pub(super) last_eval_row: Option<(TrackId, Arc<Vec<Vec<StyledSpan>>>)>,
}

impl<'a> TableDelegate for PlaylistTableDelegate<'a> {
    fn header_cell_ui(&mut self, ui: &mut egui::Ui, cell: &HeaderCellInfo) {
        let col_nr = cell.col_range.start;
        let base_title = self
            .app
            .columns
            .get(col_nr)
            .map(|c| c.title.as_str())
            .unwrap_or("");
        let rect = ui.max_rect();
        ui.painter().rect_filled(rect, 0.0, self.tokens.bg_header);
        if self.app.dragging_col == Some(col_nr) {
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
        let edge_pad = ui.style().interaction.resize_grab_radius_side + 1.0;
        let drag_left = if col_nr > 0 {
            (rect.left() + edge_pad).min(rect.center().x)
        } else {
            rect.left()
        };
        let drag_right = (rect.right() - edge_pad).max(rect.center().x);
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
            self.action.toggle_sort_col = Some(col_nr);
        }
        if col_nr > 0 && resp.drag_started_by(egui::PointerButton::Primary) {
            self.action.set_dragging_col = Some(Some(col_nr));
        }
        if col_nr > 0
            && let Some(src_col) = self.app.dragging_col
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
                self.action.reorder_column = Some((src_col, col_nr));
            }
        }
        resp.context_menu(|ui| {
            ui.label(RichText::new("Columns").small().strong());
            if col_nr > 0 {
                ui.separator();
                if ui
                    .add_enabled(col_nr > 1, egui::Button::new("Move Column Left"))
                    .clicked()
                {
                    self.action.reorder_column = Some((col_nr, col_nr - 1));
                    ui.close();
                }
                if ui
                    .add_enabled(
                        col_nr + 1 < self.app.columns.len(),
                        egui::Button::new("Move Column Right"),
                    )
                    .clicked()
                {
                    self.action.reorder_column = Some((col_nr, col_nr + 1));
                    ui.close();
                }
                if self.app.sort_col.is_some()
                    && ui.button("Clear Sort (Manual Order)").clicked()
                {
                    self.action.clear_sort_col = true;
                    ui.close();
                }
            }
            ui.separator();
            for &(title, pattern, width) in ColumnSpec::PRESETS {
                let enabled = self.app.columns.iter().any(|c| {
                    c.pattern.eq_ignore_ascii_case(pattern) || c.title.eq_ignore_ascii_case(title)
                });
                let mut checked = enabled;
                if ui.checkbox(&mut checked, title).changed() {
                    self.action.toggle_preset_column = Some((title, pattern, width));
                    ui.close();
                }
            }
            ui.separator();
            if ui.button("Reset Default Columns").clicked() {
                self.action.reset_default_columns = true;
                ui.close();
            }
            if ui.button("Configure Columns...").clicked() {
                self.action.open_prefs_tab = Some(PrefTab::Columns);
                ui.close();
            }
        });
        egui::Frame::NONE
            .inner_margin(egui::Margin::symmetric(6, 3))
            .show(ui, |ui| {
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if let Some((c, asc)) = self.app.sort_col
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

    fn cell_ui(&mut self, ui: &mut egui::Ui, cell: &CellInfo) {
        let display_nr = cell.row_nr as usize;
        let row_idx = if self.grouped {
            match self.app.display_rows.get(display_nr) {
                Some(header @ PlaylistDisplayRow::GroupHeader { .. }) => {
                    draw_group_header_cell(
                        self.app,
                        self.action,
                        self.tokens,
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

        let Some(&tid) = self.app.visible_track_ids.get(row_idx) else {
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

        let is_drag_source = self.can_reorder
            && self.app.dragging_row.is_some_and(|src| {
                src == row_idx
                    || (self.app.selected_rows.contains(&src)
                        && self.app.selected_rows.contains(&row_idx))
            });
        let is_playing = self.app.playback.playing_track_id == Some(tid);
        if is_playing {
            ui.painter()
                .rect_filled(ui.max_rect(), 0.0, self.tokens.accent_soft);
        } else if display_nr % 2 == 1 {
            ui.painter()
                .rect_filled(ui.max_rect(), 0.0, self.tokens.row_alt);
        }
        if is_drag_source {
            ui.painter()
                .rect_filled(ui.max_rect(), 0.0, self.tokens.accent.gamma_multiply(0.14));
        }

        let cell_rect = ui.max_rect();
        let resp = ui.interact(
            cell_rect,
            ui.scope_id().with((row_idx, cell.col_nr)),
            Sense::click_and_drag(),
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

        let col0_text = if cell.col_nr == 0 {
            format_col0_text(self.app, row_idx, tid, is_playing)
        } else {
            String::new()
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
            &col0_text,
            spans,
        );
    }

    fn row_top_offset(&self, _ctx: &egui::Context, _table_id: egui::Id, row_nr: u64) -> f32 {
        if self.grouped {
            let nr = row_nr as usize;
            if let Some(&y) = self.app.display_row_offsets.get(nr) {
                return y;
            }
            let last_y = self.app.display_row_offsets.last().copied().unwrap_or(0.0);
            let extra = nr.saturating_sub(self.app.display_row_offsets.len().saturating_sub(1));
            last_y + extra as f32 * self.default_row_height()
        } else {
            row_nr as f32 * self.default_row_height()
        }
    }

    fn default_row_height(&self) -> f32 {
        self.app.theme.row_height
    }

    fn is_row_selected(&self, row_nr: u64) -> bool {
        let nr = row_nr as usize;
        if self.grouped {
            match self.app.display_rows.get(nr) {
                Some(PlaylistDisplayRow::TrackRow(r)) => self.app.selected_rows.contains(r),
                Some(PlaylistDisplayRow::GroupHeader { track_rows, .. }) => {
                    !track_rows.is_empty()
                        && track_rows.clone().all(|r| self.app.selected_rows.contains(&r))
                }
                None => false,
            }
        } else {
            self.app.selected_rows.contains(&nr)
        }
    }
}

fn format_col0_text(app: &RustbarApp, row_idx: usize, tid: TrackId, is_playing: bool) -> String {
    if let Some(q_lbl) = app.playback.queue_label(tid) {
        q_lbl.to_string()
    } else if is_playing {
        String::new()
    } else {
        format!("{}", row_idx + 1)
    }
}

fn draw_group_header_cell(
    app: &RustbarApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
    display_nr: usize,
    col_nr: usize,
    header: &PlaylistDisplayRow,
) {
    let PlaylistDisplayRow::GroupHeader {
        group_key,
        sample_track_id,
        artist,
        album,
        date,
        codec,
        track_rows,
        total_ms,
        collapsed,
    } = header
    else {
        return;
    };

    let rect = ui.max_rect();
    let accent = tokens.accent;
    ui.painter().rect_filled(rect, 0.0, tokens.bg_elevated);
    ui.painter().hline(
        rect.left()..=rect.right(),
        rect.top(),
        egui::Stroke::new(1.0, accent.gamma_multiply(0.45)),
    );
    ui.painter().hline(
        rect.left()..=rect.right(),
        rect.bottom(),
        egui::Stroke::new(1.0, tokens.border_subtle),
    );
    let resp = ui.interact(
        rect,
        ui.scope_id().with(("grp", display_nr, col_nr)),
        Sense::click(),
    );
    if resp.clicked() {
        if col_nr == 0 {
            action.toggle_group_collapse = Some(group_key.clone());
        } else {
            let (ctrl, shift) =
                ui.input(|i| (i.modifiers.ctrl || i.modifiers.command, i.modifiers.shift));
            action.click_row_range = Some((track_rows.clone(), ctrl, shift));
        }
    }
    if resp.double_clicked() {
        action.play_row = Some(track_rows.start);
    }
    let collect_group_tids = || -> Vec<TrackId> {
        track_rows
            .clone()
            .filter_map(|r| app.visible_track_ids.get(r).copied())
            .collect()
    };
    let collect_album_tracks = || -> Vec<Track> {
        track_rows
            .clone()
            .filter_map(|r| app.visible_track_ids.get(r).copied())
            .filter_map(|id| app.get_track(id).cloned())
            .collect()
    };
    resp.context_menu(|ui| {
        if ui.button("Play Album").clicked() {
            action.play_row = Some(track_rows.start);
            ui.close();
        }
        if ui.button("Add Album to Playback Queue").clicked() {
            action.queue_add = Some((collect_group_tids(), false));
            ui.close();
        }
        if ui.button("Queue Album Next").clicked() {
            action.queue_add = Some((collect_group_tids(), true));
            ui.close();
        }
        let toggle_lbl = if *collapsed {
            "Expand Album"
        } else {
            "Collapse Album"
        };
        if ui.button(toggle_lbl).clicked() {
            action.toggle_group_collapse = Some(group_key.clone());
            ui.close();
        }
        ui.separator();
        let track_count = track_rows.len();
        if track_count >= 2 && ui.button("Scan ReplayGain (as Album)").clicked() {
            action.scan_album_rg_tracks = Some(collect_album_tracks());
            ui.close();
        }
        if track_count > 0 && ui.button("Analyze Dynamic Range...").clicked() {
            action.analyze_dr_tracks = Some((group_key.clone(), collect_album_tracks()));
            ui.close();
        }
        if track_count > 0 && ui.button("Edit Album Tags...").clicked() {
            action.open_properties = Some(Some(track_rows.clone().collect()));
            ui.close();
        }
        if track_count > 0 && ui.button("Lookup on MusicBrainz...").clicked() {
            action.open_musicbrainz = Some(collect_album_tracks());
            ui.close();
        }
    });

    let last_col = app.columns.len().saturating_sub(1);
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| match col_nr {
            0 => {
                let thumb_id = app.get_track(*sample_track_id).and_then(|t| {
                    app.artwork_cache
                        .borrow_mut()
                        .get_or_request_thumb_for_track(t)
                        .map(|(id, _)| id)
                });
                let art_side = (rect.height() - 10.0).clamp(28.0, 44.0);
                let art_rect = Rect::from_center_size(rect.center(), Vec2::splat(art_side));
                if let Some(tid) = thumb_id {
                    ui.put(
                        art_rect,
                        egui::Image::new((tid, Vec2::splat(art_side))).corner_radius(4.0),
                    );
                } else {
                    let p = ui.painter_at(art_rect);
                    p.rect_filled(art_rect, 4.0, tokens.bg_canvas);
                    paint_icon(&p, art_rect.shrink(9.0), IconKind::Disc, tokens.text_muted);
                }
            }
            1 => {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.horizontal(|ui| {
                        let chev = if *collapsed {
                            IconKind::ChevronRight
                        } else {
                            IconKind::ChevronDown
                        };
                        if icon_button(
                            ui,
                            chev,
                            Vec2::splat(16.0),
                            if *collapsed {
                                "Expand Album"
                            } else {
                                "Collapse Album"
                            },
                            false,
                            tokens.accent,
                        )
                        .clicked()
                        {
                            action.toggle_group_collapse = Some(group_key.clone());
                        }
                        let year = if date.is_empty() {
                            String::new()
                        } else {
                            format!(" [{date}]")
                        };
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("{artist} — {album}{year}"))
                                    .strong()
                                    .color(accent),
                            )
                            .truncate(),
                        );
                    });
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!(
                                "{} tracks · {} · {}",
                                track_rows.len(),
                                format_duration_ms(*total_ms),
                                codec
                            ))
                            .small()
                            .color(tokens.text_muted),
                        )
                        .truncate(),
                    );
                });
            }
            c if c == last_col || (c == 3 && last_col < 3) => {
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(
                        ui,
                        IconKind::Queue,
                        Vec2::splat(22.0),
                        "Add Album to Playback Queue",
                        false,
                        tokens.accent,
                    )
                    .clicked()
                    {
                        action.queue_add = Some((collect_group_tids(), false));
                    }
                    if icon_button(
                        ui,
                        IconKind::Play,
                        Vec2::splat(22.0),
                        "Play Album",
                        true,
                        tokens.accent,
                    )
                    .clicked()
                    {
                        action.play_row = Some(track_rows.start);
                    }
                });
            }
            _ => {}
        });
}

#[allow(clippy::too_many_arguments)]
fn handle_track_cell_interactions(
    app: &RustbarApp,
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
                let new_rating = if track.rating == Some(star) {
                    None
                } else {
                    Some(star)
                };
                action.set_rating = Some((vec![track.id], new_rating));
                star_clicked = true;
            }
        }
    }
    if resp.clicked() && !star_clicked {
        let (ctrl, shift) =
            ui.input(|i| (i.modifiers.ctrl || i.modifiers.command, i.modifiers.shift));
        action.click_row = Some((row_idx, ctrl, shift));
    }
    if resp.double_clicked() {
        action.play_row = Some(row_idx);
    }
    if resp.secondary_clicked() && !app.selected_rows.contains(&row_idx) {
        action.click_row = Some((row_idx, false, false));
    }
    if resp.drag_started_by(egui::PointerButton::Primary) {
        if can_reorder {
            action.set_dragging_row = Some(Some(row_idx));
        }
        let drag_ids: Vec<TrackId> =
            if app.selected_rows.contains(&row_idx) && app.selected_rows.len() > 1 {
                app.selected_rows
                    .iter()
                    .filter_map(|&r| app.visible_track_ids.get(r).copied())
                    .collect()
            } else {
                vec![tid]
            };
        let lbl = format!("{} track(s)", drag_ids.len());
        resp.dnd_set_drag_payload(DragTracksPayload {
            source_playlist_idx: Some(app.active_playlist_idx),
            track_ids: drag_ids,
            label: lbl,
        });
    }
    if can_reorder
        && let Some(src_row) = app.dragging_row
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
        if ui.input(|i| i.pointer.any_released()) && action.drag_drop_reorder.is_none() {
            action.drag_drop_reorder = Some((src_row, row_idx));
        }
    }
    hover_star
}

fn draw_track_context_menu(
    app: &RustbarApp,
    action: &mut PendingAction,
    ui: &mut egui::Ui,
    row_idx: usize,
    track: &Track,
    can_reorder: bool,
) {
    if ui.button("Play").clicked() {
        action.play_row = Some(row_idx);
        ui.close();
    }
    let sel_ids: Vec<TrackId> = if app.selected_rows.contains(&row_idx) {
        app.selected_track_ids()
    } else {
        vec![track.id]
    };
    let materialize_tracks = || -> Vec<Track> {
        sel_ids
            .iter()
            .filter_map(|id| app.get_track(*id).cloned())
            .collect()
    };
    if ui.button("Add to Playback Queue").clicked() {
        action.queue_add = Some((sel_ids.clone(), false));
        ui.close();
    }
    if ui.button("Queue Next").clicked() {
        action.queue_add = Some((sel_ids.clone(), true));
        ui.close();
    }
    let any_queued = sel_ids
        .iter()
        .any(|id| app.playback.queue_labels.contains_key(id));
    if any_queued && ui.button("Remove from Playback Queue").clicked() {
        action.queue_remove_ids.extend(sel_ids.iter().copied());
        ui.close();
    }
    if !app.playback.queue.is_empty() && ui.button("Flush Playback Queue").clicked() {
        action.queue_flush = true;
        ui.close();
    }
    ui.separator();
    if ui.button("Scan ReplayGain (Track)").clicked() {
        action.scan_rg_tracks.extend(materialize_tracks());
        ui.close();
    }
    if sel_ids.len() >= 2 && ui.button("Scan ReplayGain (as Album)").clicked() {
        action.scan_album_rg_tracks = Some(materialize_tracks());
        ui.close();
    }
    if ui.button("Analyze Dynamic Range...").clicked() {
        let tracks = materialize_tracks();
        let label = if tracks.len() == 1 {
            tracks[0]
                .tags
                .get_first("TITLE")
                .unwrap_or("Single Track")
                .to_string()
        } else {
            format!("{} Selected Tracks", tracks.len())
        };
        action.analyze_dr_tracks = Some((label, tracks));
        ui.close();
    }
    let edit_tags_lbl = if sel_ids.len() > 1 {
        format!("Edit Tags ({} tracks, Alt+Enter)...", sel_ids.len())
    } else {
        "Edit Tags / Properties (Alt+Enter)...".to_string()
    };
    if ui.button(edit_tags_lbl).clicked() {
        let rows_override = if app.selected_rows.contains(&row_idx) {
            None
        } else {
            Some(vec![row_idx])
        };
        action.open_properties = Some(rows_override);
        ui.close();
    }
    if ui.button("Lookup on MusicBrainz...").clicked() {
        action.open_musicbrainz = Some(materialize_tracks());
        ui.close();
    }
    if sel_ids.len() == 2 && ui.button("ABX Comparator...").clicked() {
        let tracks = materialize_tracks();
        if tracks.len() == 2 {
            action.open_abx = Some((tracks[0].clone(), tracks[1].clone()));
        }
        ui.close();
    }
    if ui.button("File Operations: Rename / Move...").clicked() {
        action.open_file_ops = Some(materialize_tracks());
        ui.close();
    }
    if ui.button("Convert...").clicked() {
        action.open_converter = Some(materialize_tracks());
        ui.close();
    }
    ui.menu_button("Set Rating", |ui| {
        if ui.button("Clear Rating").clicked() {
            action.set_rating = Some((sel_ids.clone(), None));
            ui.close();
        }
        for stars in 1..=5_u8 {
            let lbl = if stars == 1 {
                "1 Star".to_string()
            } else {
                format!("{stars} Stars")
            };
            if ui.button(lbl).clicked() {
                action.set_rating = Some((sel_ids.clone(), Some(stars)));
                ui.close();
            }
        }
    });
    ui.separator();
    if ui
        .add_enabled(can_reorder, egui::Button::new("Move Up (Alt+Up)"))
        .clicked()
    {
        action.move_row_delta = -1;
        ui.close();
    }
    if ui
        .add_enabled(can_reorder, egui::Button::new("Move Down (Alt+Down)"))
        .clicked()
    {
        action.move_row_delta = 1;
        ui.close();
    }
    ui.menu_button("Send to Playlist", |ui| {
        for (p_idx, pl) in app.playlists.iter().enumerate() {
            if pl.auto_query.is_none()
                && p_idx != app.active_playlist_idx
                && ui.button(&pl.name).clicked()
            {
                action.send_to_playlist = Some((p_idx, sel_ids.clone()));
                ui.close();
            }
        }
    });
    ui.separator();
    let can_remove = app.can_remove_from_active_playlist();
    if ui
        .add_enabled(can_remove, egui::Button::new("Remove from Playlist"))
        .clicked()
    {
        action.remove_selected = true;
        ui.close();
    }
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
                let cur = hover_star.or(track.rating).unwrap_or(0);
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

