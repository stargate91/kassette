use crate::RustbarApp;
use crate::artwork_cache::ArtworkKey;
use crate::icons::{IconKind, icon_button, paint_icon};
use crate::modals::PrefTab;
use crate::panes::{DragTracksPayload, PendingAction};
use crate::state::{ColumnSpec, PlaylistDisplayRow, PlaylistSortField};
use crate::theme::ThemeTokens;
use crate::widgets::clear_icon_button;
use eframe::egui;
use egui::{Align, Color32, Pos2, Rect, RichText, Sense, Vec2};
use egui_table::{CellInfo, Column, HeaderCellInfo, HeaderRow, Table, TableDelegate, TableState};
use rb_core::{TrackId, format_duration_ms};
use rb_titlefmt::StyledSpan;

pub(crate) fn show_playlist_view(
    app: &mut RustbarApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    let (os_hovered, os_dropped): (bool, Vec<std::path::PathBuf>) = ui.input(|i| {
        (
            !i.raw.hovered_files.is_empty(),
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect(),
        )
    });

    ui.horizontal_wrapped(|ui| {
        let pl_count = app.playlists.len();
        for (idx, pl) in app.playlists.iter().enumerate() {
            let is_auto = pl.auto_query.is_some();
            let label = if is_auto {
                format!("* {}", pl.name)
            } else {
                pl.name.clone()
            };
            let tab_btn = egui::Button::selectable(idx == app.active_playlist_idx, label)
                .sense(Sense::click_and_drag());
            let resp = ui.add(tab_btn);
            if resp.clicked() {
                action.switch_playlist = Some(idx);
            }
            if resp.middle_clicked() && pl_count > 1 {
                action.delete_playlist = Some(idx);
            }
            if resp.double_clicked() && !is_auto {
                action.rename_playlist = Some(idx);
            }
            if resp.drag_started() {
                action.set_dragging_tab = Some(Some(idx));
            }
            if let Some(src_tab) = app.dragging_tab
                && src_tab != idx
                && ui.rect_contains_pointer(resp.rect)
            {
                let x = if idx < src_tab { resp.rect.left() } else { resp.rect.right() };
                ui.painter().line_segment(
                    [Pos2::new(x, resp.rect.top()), Pos2::new(x, resp.rect.bottom())],
                    egui::Stroke::new(2.0, tokens.accent),
                );
                if ui.input(|i| i.pointer.any_released()) {
                    action.reorder_playlist_tab = Some((src_tab, idx));
                }
            }

            // Internal DragTracksPayload drop onto manual playlist tabs (or OS file drop onto any tab)
            if !is_auto {
                if let Some(payload) = resp.dnd_hover_payload::<DragTracksPayload>()
                    && payload.source_playlist_idx != Some(idx)
                {
                    ui.painter().rect_stroke(
                        resp.rect,
                        4.0,
                        egui::Stroke::new(2.0, tokens.accent),
                        egui::StrokeKind::Outside,
                    );
                }
                if let Some(payload) = resp.dnd_release_payload::<DragTracksPayload>()
                    && payload.source_playlist_idx != Some(idx)
                {
                    action.drop_tracks_to_playlist =
                        Some((Some(idx), payload.track_ids.clone()));
                }
            }
            if ui.rect_contains_pointer(resp.rect) {
                if os_hovered {
                    ui.painter().rect_stroke(
                        resp.rect,
                        4.0,
                        egui::Stroke::new(2.0, tokens.accent),
                        egui::StrokeKind::Outside,
                    );
                }
                if !os_dropped.is_empty() {
                    let target = (!is_auto).then_some(idx);
                    action.drop_os_paths_to_playlist = Some((target, os_dropped.clone()));
                }
            }
            resp.context_menu(|ui| {
                if !is_auto && ui.button("Rename Playlist...").clicked() {
                    action.rename_playlist = Some(idx);
                    ui.close();
                }
                if is_auto && ui.button("Edit Autoplaylist...").clicked() {
                    action.edit_autoplaylist = Some(idx);
                    ui.close();
                }
                if ui.button("Duplicate Playlist").clicked() {
                    action.duplicate_playlist = Some(idx);
                    ui.close();
                }
                if !is_auto && pl.tracks.len() >= 2 {
                    ui.menu_button("Sort Playlist", |ui| {
                        for (field, lbl) in [
                            (PlaylistSortField::Artist, "By Artist"),
                            (PlaylistSortField::Album, "By Album"),
                            (PlaylistSortField::Title, "By Title"),
                            (PlaylistSortField::Randomize, "Randomize (Shuffle)"),
                        ] {
                            if ui.button(lbl).clicked() {
                                action.sort_playlist = Some((idx, field));
                                ui.close();
                            }
                        }
                    });
                }
                if pl_count > 1 {
                    ui.separator();
                    if ui.button("Close Playlist").clicked() {
                        action.delete_playlist = Some(idx);
                        ui.close();
                    }
                }
            });
        }
        if app.dragging_tab.is_some()
            && ui.input(|i| i.pointer.any_released())
            && action.reorder_playlist_tab.is_none()
        {
            action.set_dragging_tab = Some(None);
        }
        let plus_resp = icon_button(
            ui,
            IconKind::Plus,
            Vec2::new(22.0, 22.0),
            "New Playlist (Ctrl+N) — or drop tracks/files here",
            false,
            tokens.accent,
        );
        if plus_resp.clicked() {
            action.new_playlist = true;
        }
        if plus_resp.dnd_hover_payload::<DragTracksPayload>().is_some()
            || (os_hovered && ui.rect_contains_pointer(plus_resp.rect))
        {
            ui.painter().rect_stroke(
                plus_resp.rect,
                4.0,
                egui::Stroke::new(2.0, tokens.accent),
                egui::StrokeKind::Outside,
            );
        }
        if let Some(payload) = plus_resp.dnd_release_payload::<DragTracksPayload>() {
            action.drop_tracks_to_playlist = Some((None, payload.track_ids.clone()));
        } else if !os_dropped.is_empty() && ui.rect_contains_pointer(plus_resp.rect) {
            action.drop_os_paths_to_playlist = Some((None, os_dropped.clone()));
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let grp_resp = ui
                .selectable_label(app.group_by_album, "Group Albums")
                .on_hover_text("Show visual album group headers inside the playlist");
            if grp_resp.clicked() {
                action.toggle_group_albums = true;
            }

            // Inline Quick Filter (works in all layouts, even when AlbumList is closed)
            if !app.search_query.trim().is_empty() {
                if ui
                    .small_button("+ Auto")
                    .on_hover_text("Save current filter as Autoplaylist")
                    .clicked()
                {
                    action.save_filter_as_autoplaylist = Some(app.search_query.clone());
                }
                if clear_icon_button(ui, "Clear Filter (Esc)").clicked() {
                    app.search_query.clear();
                    action.rebuild_filter = true;
                }
            }
            let filter_w = (ui.available_width() * 0.42).clamp(110.0, 230.0);
            let search_resp = ui.add_sized(
                [filter_w, 22.0],
                egui::TextEdit::singleline(&mut app.search_query)
                    .hint_text("Filter playlist (Ctrl+F)..."),
            );
            if app.focus_search_requested {
                search_resp.request_focus();
                app.focus_search_requested = false;
            }
            if search_resp.changed() {
                action.rebuild_filter = true;
            }
            let (ico_r, _) = ui.allocate_exact_size(Vec2::new(14.0, 14.0), Sense::hover());
            paint_icon(ui.painter(), ico_r, IconKind::Search, tokens.text_muted);
        });
    });
    ui.separator();

    if let Some((filter_artist, filter_album_opt)) = app.album_filter.clone()
        && !app.visible_track_ids.is_empty()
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
    } else if let Some((ref node_label, _)) = app.library_node_filter {
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if ui.small_button("Show All").clicked() {
                action.library_node_filter = Some(None);
            }
            ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!(
                            "Library Filter: {node_label} ({} tracks)",
                            app.visible_track_ids.len()
                        ))
                        .small()
                        .color(tokens.accent),
                    )
                    .truncate(),
                );
            });
        });
    } else if app.facets.has_active_filter() {
        let active_parts: Vec<&str> = app
            .facets
            .selected
            .iter()
            .filter_map(|s| s.as_deref())
            .collect();
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if ui.small_button("Show All").clicked() {
                action.facet_reset = true;
            }
            ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!(
                            "Facets Filter: {} ({} tracks)",
                            active_parts.join(" · "),
                            app.visible_track_ids.len()
                        ))
                        .small()
                        .color(tokens.accent),
                    )
                    .truncate(),
                );
            });
        });
    }

    let table_drop_rect = ui.available_rect_before_wrap();
    let active_is_manual = app
        .playlists
        .get(app.active_playlist_idx)
        .is_some_and(|p| p.auto_query.is_none());
    let pointer_in_table = ui.rect_contains_pointer(table_drop_rect);

    if pointer_in_table
        && active_is_manual
        && let Some(payload) = egui::DragAndDrop::payload::<DragTracksPayload>(ui.ctx())
        && payload.source_playlist_idx != Some(app.active_playlist_idx)
    {
        ui.painter().rect_stroke(
            table_drop_rect.shrink(1.0),
            4.0,
            egui::Stroke::new(2.0, tokens.accent),
            egui::StrokeKind::Inside,
        );
        if ui.input(|i| i.pointer.any_released())
            && let Some(taken) = egui::DragAndDrop::take_payload::<DragTracksPayload>(ui.ctx())
        {
            action.drop_tracks_to_playlist =
                Some((Some(app.active_playlist_idx), taken.track_ids.clone()));
        }
    }
    if pointer_in_table {
        if os_hovered {
            ui.painter().rect_stroke(
                table_drop_rect.shrink(1.0),
                4.0,
                egui::Stroke::new(2.0, tokens.accent),
                egui::StrokeKind::Inside,
            );
        }
        if !os_dropped.is_empty() && action.drop_os_paths_to_playlist.is_none() {
            let target = active_is_manual.then_some(app.active_playlist_idx);
            action.drop_os_paths_to_playlist = Some((target, os_dropped));
        }
    }

    let col_ids: Vec<egui::Id> = (0..app.columns.len())
        .map(|i| egui::Id::unique(("pl_col", i)))
        .collect();
    let cols: Vec<Column> = app
        .columns
        .iter()
        .enumerate()
        .map(|(i, c)| Column::new(c.width).id(col_ids[i]).resizable(true))
        .collect();

    let grouped = app.group_by_album;
    let num_rows = if grouped {
        app.display_rows.len() as u64
    } else {
        app.visible_track_ids.len() as u64
    };
    let scroll_target = app.scroll_to_row.take().and_then(|tr| {
        if grouped {
            app.display_rows
                .iter()
                .position(|d| matches!(d, PlaylistDisplayRow::TrackRow(r) if *r == tr))
                .or_else(|| {
                    app.display_rows.iter().position(|d| {
                        matches!(d, PlaylistDisplayRow::GroupHeader { track_rows, .. } if track_rows.contains(&tr))
                    })
                })
        } else {
            Some(tr)
        }
    });
    let can_reorder = app.manual_reorder_allowed();
    let mut delegate = PlaylistTableDelegate {
        app,
        action,
        tokens,
        can_reorder,
        grouped,
    };

    let mut table = Table::new()
        .id_salt("playlist_table")
        .num_rows(num_rows)
        .columns(cols)
        .headers([HeaderRow::new(24.0)])
        .highlight_hovered_row(true);
    if let Some(row) = scroll_target {
        table = table.scroll_to_row(row as u64, Some(Align::Center));
    }
    table.show(ui, &mut delegate);

    // Sync user column resizing back into ColumnSpec so it persists in PersistedUiState.
    let table_id = TableState::id(ui, egui::IdSalt::new("playlist_table"));
    if app.playlist_table_id != Some(table_id) {
        action.set_playlist_table_id = Some(table_id);
    }
    if let Some(tstate) = TableState::load(ui.ctx(), table_id) {
        let mut updates = Vec::new();
        for (idx, cid) in col_ids.iter().enumerate() {
            if let Some(cs) = tstate.columns.get(cid)
                && let Some(spec) = app.columns.get(idx)
                && (cs.width - spec.width).abs() > 0.5
            {
                updates.push((idx, cs.width));
            }
        }
        if !updates.is_empty() {
            action.sync_col_widths = Some(updates);
        }
    }

    if app.dragging_row.is_some()
        && ui.input(|i| i.pointer.any_released())
        && action.drag_drop_reorder.is_none()
    {
        action.set_dragging_row = Some(None);
    }
}

struct PlaylistTableDelegate<'a> {
    app: &'a RustbarApp,
    action: &'a mut PendingAction,
    tokens: ThemeTokens,
    can_reorder: bool,
    grouped: bool,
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
        ui.painter().hline(
            rect.left()..=rect.right(),
            rect.bottom(),
            egui::Stroke::new(1.0, self.tokens.border_subtle),
        );
        let resp = ui.interact(
            rect,
            ui.scope_id().with(("hdr", col_nr)),
            Sense::click(),
        );
        if resp.clicked() && col_nr > 0 {
            self.action.toggle_sort_col = Some(col_nr);
        }
        resp.context_menu(|ui| {
            ui.label(RichText::new("Columns").small().strong());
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
                Some(PlaylistDisplayRow::GroupHeader {
                    group_key,
                    sample_track_id,
                    artist,
                    album,
                    date,
                    codec,
                    track_rows,
                    total_ms,
                    collapsed,
                }) => {
                    let rect = ui.max_rect();
                    let accent = self.tokens.accent;
                    ui.painter().rect_filled(rect, 0.0, self.tokens.bg_elevated);
                    ui.painter().hline(
                        rect.left()..=rect.right(),
                        rect.top(),
                        egui::Stroke::new(1.0, accent.gamma_multiply(0.45)),
                    );
                    ui.painter().hline(
                        rect.left()..=rect.right(),
                        rect.bottom(),
                        egui::Stroke::new(1.0, self.tokens.border_subtle),
                    );
                    let resp = ui.interact(
                        rect,
                        ui.scope_id().with(("grp", display_nr, cell.col_nr)),
                        Sense::click(),
                    );
                    if resp.clicked() {
                        if cell.col_nr == 0 {
                            self.action.toggle_group_collapse = Some(group_key.clone());
                        } else {
                            let (ctrl, shift) = ui.input(|i| {
                                (i.modifiers.ctrl || i.modifiers.command, i.modifiers.shift)
                            });
                            self.action.click_row_range = Some((track_rows.clone(), ctrl, shift));
                        }
                    }
                    if resp.double_clicked() {
                        self.action.play_row = Some(track_rows.start);
                    }
                    let group_tids: Vec<TrackId> = track_rows
                        .clone()
                        .filter_map(|r| self.app.visible_track_ids.get(r).copied())
                        .collect();
                    resp.context_menu(|ui| {
                        if ui.button("Play Album").clicked() {
                            self.action.play_row = Some(track_rows.start);
                            ui.close();
                        }
                        if ui.button("Add Album to Playback Queue").clicked() {
                            self.action.queue_add = Some((group_tids.clone(), false));
                            ui.close();
                        }
                        if ui.button("Queue Album Next").clicked() {
                            self.action.queue_add = Some((group_tids.clone(), true));
                            ui.close();
                        }
                        let toggle_lbl = if *collapsed { "Expand Album" } else { "Collapse Album" };
                        if ui.button(toggle_lbl).clicked() {
                            self.action.toggle_group_collapse = Some(group_key.clone());
                            ui.close();
                        }
                        ui.separator();
                        let album_tracks: Vec<_> = group_tids
                            .iter()
                            .filter_map(|id| self.app.get_track(*id).cloned())
                            .collect();
                        if album_tracks.len() >= 2 && ui.button("Scan ReplayGain (as Album)").clicked() {
                            self.action.scan_album_rg_tracks = Some(album_tracks.clone());
                            ui.close();
                        }
                        if !album_tracks.is_empty() && ui.button("Analyze Dynamic Range...").clicked() {
                            self.action.analyze_dr_tracks = Some((group_key.clone(), album_tracks.clone()));
                            ui.close();
                        }
                        if !album_tracks.is_empty() && ui.button("Lookup on MusicBrainz...").clicked() {
                            self.action.open_musicbrainz = Some(album_tracks);
                            ui.close();
                        }
                    });

                    let last_col = self.app.columns.len().saturating_sub(1);
                    egui::Frame::NONE
                        .inner_margin(egui::Margin::symmetric(6, 4))
                        .show(ui, |ui| match cell.col_nr {
                            0 => {
                                let thumb_id = self.app.get_track(*sample_track_id).and_then(|t| {
                                    let key = ArtworkKey::for_track(t);
                                    self.app
                                        .artwork_cache
                                        .borrow_mut()
                                        .get_or_request_thumb(&key, &t.path)
                                        .map(|(id, _)| id)
                                });
                                let art_side = (rect.height() - 10.0).clamp(28.0, 44.0);
                                let art_rect = Rect::from_center_size(
                                    rect.center(),
                                    Vec2::splat(art_side),
                                );
                                if let Some(tid) = thumb_id {
                                    ui.put(
                                        art_rect,
                                        egui::Image::new((tid, Vec2::splat(art_side)))
                                            .corner_radius(4.0),
                                    );
                                } else {
                                    let p = ui.painter_at(art_rect);
                                    p.rect_filled(art_rect, 4.0, self.tokens.bg_canvas);
                                    paint_icon(
                                        &p,
                                        art_rect.shrink(9.0),
                                        IconKind::Disc,
                                        self.tokens.text_muted,
                                    );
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
                                            if *collapsed { "Expand Album" } else { "Collapse Album" },
                                            false,
                                            self.tokens.accent,
                                        )
                                        .clicked()
                                        {
                                            self.action.toggle_group_collapse =
                                                Some(group_key.clone());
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
                                            .color(self.tokens.text_muted),
                                        )
                                        .truncate(),
                                    );
                                });
                            }
                            c if c == last_col || (c == 3 && last_col < 3) => {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if icon_button(
                                            ui,
                                            IconKind::Queue,
                                            Vec2::splat(22.0),
                                            "Add Album to Playback Queue",
                                            false,
                                            self.tokens.accent,
                                        )
                                        .clicked()
                                        {
                                            self.action.queue_add = Some((group_tids.clone(), false));
                                        }
                                        if icon_button(
                                            ui,
                                            IconKind::Play,
                                            Vec2::splat(22.0),
                                            "Play Album",
                                            true,
                                            self.tokens.accent,
                                        )
                                        .clicked()
                                        {
                                            self.action.play_row = Some(track_rows.start);
                                        }
                                    },
                                );
                            }
                            _ => {}
                        });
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

        let is_playing = self.app.playback.playing_track_id == Some(tid);
        if is_playing {
            ui.painter()
                .rect_filled(ui.max_rect(), 0.0, self.tokens.accent_soft);
        } else if display_nr % 2 == 1 {
            ui.painter()
                .rect_filled(ui.max_rect(), 0.0, self.tokens.row_alt);
        }

        let col0_text;
        let cached_row;
        let spans: &[StyledSpan] = if cell.col_nr == 0 || is_rating_stars_col {
            if self.app.playback.queue.is_empty() {
                col0_text = if is_playing {
                    String::new()
                } else {
                    format!("{}", row_idx + 1)
                };
            } else {
                let q_pos: Vec<String> = self
                    .app
                    .playback
                    .queue
                    .iter()
                    .enumerate()
                    .filter(|&(_, &q_id)| q_id == tid)
                    .map(|(qi, _)| format!("{}", qi + 1))
                    .collect();
                col0_text = if q_pos.is_empty() {
                    if is_playing {
                        String::new()
                    } else {
                        format!("{}", row_idx + 1)
                    }
                } else {
                    format!("[{}]", q_pos.join(","))
                };
            }
            &[]
        } else {
            cached_row = self.app.eval_track_cells(track);
            col0_text = String::new();
            cached_row
                .get(cell.col_nr)
                .map(Vec::as_slice)
                .unwrap_or(&[])
        };

        let cell_rect = ui.max_rect();
        let resp = ui.interact(
            cell_rect,
            ui.scope_id().with((row_idx, cell.col_nr)),
            Sense::click_and_drag(),
        );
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
                    let new_rating = if track.rating == Some(star) { None } else { Some(star) };
                    self.action.set_rating = Some((vec![track.id], new_rating));
                    star_clicked = true;
                }
            }
        }
        if resp.clicked() && !star_clicked {
            let (ctrl, shift) = ui.input(|i| (i.modifiers.ctrl || i.modifiers.command, i.modifiers.shift));
            self.action.click_row = Some((row_idx, ctrl, shift));
        }
        if resp.double_clicked() {
            self.action.play_row = Some(row_idx);
        }
        if resp.secondary_clicked() && !self.app.selected_rows.contains(&row_idx) {
            self.action.click_row = Some((row_idx, false, false));
        }
        if resp.drag_started() {
            if self.can_reorder {
                self.action.set_dragging_row = Some(Some(row_idx));
            }
            let drag_ids: Vec<TrackId> = if self.app.selected_rows.contains(&row_idx)
                && self.app.selected_rows.len() > 1
            {
                self.app
                    .selected_rows
                    .iter()
                    .filter_map(|&r| self.app.visible_track_ids.get(r).copied())
                    .collect()
            } else {
                vec![tid]
            };
            let lbl = format!("{} track(s)", drag_ids.len());
            resp.dnd_set_drag_payload(DragTracksPayload {
                source_playlist_idx: Some(self.app.active_playlist_idx),
                track_ids: drag_ids,
                label: lbl,
            });
        }
        if self.can_reorder
            && let Some(src_row) = self.app.dragging_row
            && src_row != row_idx
            && ui.rect_contains_pointer(ui.max_rect())
        {
            let rect = ui.max_rect();
            let y = if row_idx < src_row { rect.top() } else { rect.bottom() };
            ui.painter().line_segment(
                [Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)],
                egui::Stroke::new(2.0, self.tokens.accent),
            );
            if ui.input(|i| i.pointer.any_released()) {
                self.action.drag_drop_reorder = Some((src_row, row_idx));
            }
        }

        resp.context_menu(|ui| {
            if ui.button("Play").clicked() {
                self.action.play_row = Some(row_idx);
                ui.close();
            }
            let sel_tracks = if self.app.selected_rows.contains(&row_idx) {
                self.app.selected_tracks()
            } else {
                vec![track.clone()]
            };
            let sel_ids: Vec<TrackId> = sel_tracks.iter().map(|t| t.id).collect();
            if ui.button("Add to Playback Queue").clicked() {
                self.action.queue_add = Some((sel_ids.clone(), false));
                ui.close();
            }
            if ui.button("Queue Next").clicked() {
                self.action.queue_add = Some((sel_ids.clone(), true));
                ui.close();
            }
            let any_queued = sel_ids.iter().any(|id| self.app.playback.queue.contains(id));
            if any_queued && ui.button("Remove from Playback Queue").clicked() {
                self.action.queue_remove_ids.extend(sel_ids.iter().copied());
                ui.close();
            }
            if !self.app.playback.queue.is_empty() && ui.button("Flush Playback Queue").clicked() {
                self.action.queue_flush = true;
                ui.close();
            }
            ui.separator();
            if ui.button("Scan ReplayGain (Track)").clicked() {
                self.action.scan_rg_tracks.extend(sel_tracks.clone());
                ui.close();
            }
            if sel_tracks.len() >= 2 && ui.button("Scan ReplayGain (as Album)").clicked() {
                self.action.scan_album_rg_tracks = Some(sel_tracks.clone());
                ui.close();
            }
            if ui.button("Analyze Dynamic Range...").clicked() {
                let label = if sel_tracks.len() == 1 {
                    sel_tracks[0]
                        .tags
                        .get_first("TITLE")
                        .unwrap_or("Single Track")
                        .to_string()
                } else {
                    format!("{} Selected Tracks", sel_tracks.len())
                };
                self.action.analyze_dr_tracks = Some((label, sel_tracks.clone()));
                ui.close();
            }
            if ui.button("Masstagger...").clicked() {
                self.action.open_masstagger = Some(sel_tracks.clone());
                ui.close();
            }
            if ui.button("Lookup on MusicBrainz...").clicked() {
                self.action.open_musicbrainz = Some(sel_tracks.clone());
                ui.close();
            }
            if sel_tracks.len() == 2 && ui.button("ABX Comparator...").clicked() {
                self.action.open_abx = Some((sel_tracks[0].clone(), sel_tracks[1].clone()));
                ui.close();
            }
            if ui.button("File Operations: Rename / Move...").clicked() {
                self.action.open_file_ops = Some(sel_tracks.clone());
                ui.close();
            }
            if ui.button("Convert...").clicked() {
                self.action.open_converter = Some(sel_tracks.clone());
                ui.close();
            }
            ui.menu_button("Set Rating", |ui| {
                let ids: Vec<TrackId> = sel_tracks.iter().map(|t| t.id).collect();
                if ui.button("Clear Rating").clicked() {
                    self.action.set_rating = Some((ids.clone(), None));
                    ui.close();
                }
                for stars in 1..=5_u8 {
                    let lbl = if stars == 1 {
                        "1 Star".to_string()
                    } else {
                        format!("{stars} Stars")
                    };
                    if ui.button(lbl).clicked() {
                        self.action.set_rating = Some((ids.clone(), Some(stars)));
                        ui.close();
                    }
                }
            });
            ui.separator();
            if ui
                .add_enabled(self.can_reorder, egui::Button::new("Move Up (Alt+Up)"))
                .clicked()
            {
                self.action.move_row_delta = -1;
                ui.close();
            }
            if ui
                .add_enabled(self.can_reorder, egui::Button::new("Move Down (Alt+Down)"))
                .clicked()
            {
                self.action.move_row_delta = 1;
                ui.close();
            }
            ui.menu_button("Send to Playlist", |ui| {
                for (p_idx, pl) in self.app.playlists.iter().enumerate() {
                    if pl.auto_query.is_none()
                        && p_idx != self.app.active_playlist_idx
                        && ui.button(&pl.name).clicked()
                    {
                        let ids: Vec<TrackId> = sel_tracks.iter().map(|t| t.id).collect();
                        self.action.send_to_playlist = Some((p_idx, ids));
                        ui.close();
                    }
                }
            });
            ui.separator();
            let can_remove = self.app.can_remove_from_active_playlist();
            if ui
                .add_enabled(can_remove, egui::Button::new("Remove from Playlist"))
                .clicked()
            {
                self.action.remove_selected = true;
                ui.close();
            }
        });

        egui::Frame::NONE
            .inner_margin(egui::Margin::symmetric(6, 2))
            .show(ui, |ui| {
                let default_color = if is_playing {
                    self.tokens.accent
                } else {
                    self.tokens.text_primary
                };
                if cell.col_nr == 0 {
                    ui.horizontal(|ui| {
                        if is_playing {
                            let (ico_r, _) =
                                ui.allocate_exact_size(Vec2::splat(11.0), Sense::hover());
                            paint_icon(ui.painter(), ico_r, IconKind::Play, self.tokens.accent);
                        }
                        if !col0_text.is_empty() {
                            let mut rt = RichText::new(&col0_text).monospace().small();
                            rt = if is_playing {
                                rt.strong().color(default_color)
                            } else {
                                rt.color(self.tokens.text_muted)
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
                                self.tokens.accent
                            } else {
                                self.tokens.rating_star
                            }
                        } else {
                            self.tokens.text_muted.gamma_multiply(0.6)
                        };
                        let cx = cell_rect.left() + 6.0 + (star as f32 - 0.5) * 14.0;
                        let star_rect = Rect::from_center_size(Pos2::new(cx, star_y), Vec2::splat(12.0));
                        paint_icon(
                            &star_painter,
                            star_rect,
                            if filled { IconKind::Star } else { IconKind::StarOutline },
                            col,
                        );
                    }
                } else if spans.len() <= 1 && spans.first().is_none_or(|s| s.color.is_none()) {
                    let text = spans.first().map(|s| s.text.as_str()).unwrap_or("");
                    let mut rt = RichText::new(text);
                    rt = if is_playing {
                        rt.strong().color(default_color)
                    } else {
                        rt.color(default_color)
                    };
                    ui.add(egui::Label::new(rt).truncate());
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

fn draw_album_hero_banner(
    app: &mut RustbarApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
    filter_artist: &str,
    filter_album: Option<&str>,
) {
    let visible_ids = app.visible_track_ids.clone();
    let tracks: Vec<_> = visible_ids
        .iter()
        .filter_map(|id| app.get_track(*id).cloned())
        .collect();
    if tracks.is_empty() {
        return;
    }

    let total_ms: u64 = tracks.iter().map(|t| t.effective_duration_ms()).sum();
    let track_count = tracks.len();
    let first = &tracks[0];
    let key = ArtworkKey::for_track(first);
    let art_res = app
        .artwork_cache
        .borrow_mut()
        .get_or_request_thumb(&key, &first.path);
    let thumb_id = art_res.map(|(id, _)| id);
    let hero_accent = art_res
        .and_then(|(_, rgb)| rgb.map(|c| Color32::from_rgb(c[0], c[1], c[2])))
        .unwrap_or(tokens.accent);

    let title = filter_album
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(filter_artist);
    let year = first.tags.get_first("DATE").unwrap_or("").trim().to_string();
    let genre = first.tags.get_first("GENRE").unwrap_or("").trim().to_string();
    let sample_rate = first.audio.sample_rate;
    let codec = if first.audio.codec.trim().is_empty() {
        "PCM".to_string()
    } else {
        first.audio.codec.to_ascii_uppercase()
    };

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
                    let mut meta_parts = Vec::new();
                    if filter_album.is_some() && !filter_artist.trim().is_empty() {
                        meta_parts.push(filter_artist.to_string());
                    }
                    if !year.is_empty() {
                        meta_parts.push(year);
                    }
                    if !genre.is_empty() {
                        meta_parts.push(genre);
                    }
                    meta_parts.push(format!("{codec} {sample_rate} Hz"));
                    meta_parts.push(format!(
                        "{track_count} tracks · {}",
                        format_duration_ms(total_ms)
                    ));
                    ui.label(
                        RichText::new(meta_parts.join(" · "))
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
                            action.play_tracks_ids = Some((visible_ids.clone(), false));
                        }
                        if ui.small_button("Shuffle").clicked() {
                            action.play_tracks_ids = Some((visible_ids.clone(), true));
                        }
                        if ui.small_button("+ Queue").clicked() {
                            action.queue_add = Some((visible_ids.clone(), false));
                        }
                        if ui.small_button("DR").on_hover_text("Analyze Dynamic Range").clicked() {
                            action.analyze_dr_tracks = Some((title.to_string(), tracks));
                        }
                        if ui.small_button("Show All").clicked() {
                            action.album_filter = Some(None);
                        }
                    });
                });
            });
        });
}

