use crate::KassetteApp;
use crate::actions::{
    draw_bpm_scan_submenu, draw_selection_batch_tools, draw_selection_queue_items,
    draw_selection_rg_verify_bpm, draw_selection_spectrogram_and_compare,
    draw_text_and_run_submenus, materialize_selection_tracks,
};
use crate::i18n::{t, tf};
use crate::modals::PrefTab;
use crate::panes::PendingAction;
use crate::column_spec::ColumnSpec;
use eframe::egui;
use egui::RichText;
use rb_core::{Track, TrackId};

pub(super) fn draw_column_header_context_menu(
    app: &KassetteApp,
    action: &mut PendingAction,
    ui: &mut egui::Ui,
    col_nr: usize,
) {
    ui.label(RichText::new(t("ctx_menu.columns_heading")).small().strong());
    if col_nr > 0 {
        ui.separator();
        if ui
            .add_enabled(col_nr > 1, egui::Button::new(t("ctx_menu.move_col_left")))
            .clicked()
        {
            action.playlist.reorder_column = Some((col_nr, col_nr - 1));
            ui.close();
        }
        if ui
            .add_enabled(
                col_nr + 1 < app.columns.len(),
                egui::Button::new(t("ctx_menu.move_col_right")),
            )
            .clicked()
        {
            action.playlist.reorder_column = Some((col_nr, col_nr + 1));
            ui.close();
        }
        if app.playlist.sort_col.is_some() && ui.button(t("ctx_menu.clear_sort")).clicked() {
            action.playlist.clear_sort_col = true;
            ui.close();
        }
    }
    ui.separator();
    for &(title, pattern, width) in ColumnSpec::PRESETS {
        let mut checked = app.columns.iter().any(|c| c.matches_preset(title, pattern));
        if ui.checkbox(&mut checked, title).changed() {
            action.playlist.toggle_preset_column = Some((title, pattern, width));
            ui.close();
        }
    }
    ui.separator();
    if ui.button(t("ctx_menu.reset_default_cols")).clicked() {
        action.playlist.reset_default_columns = true;
        ui.close();
    }
    if ui.button(t("ctx_menu.configure_cols")).clicked() {
        action.tools.open_prefs_tab = Some(PrefTab::Columns);
        ui.close();
    }
}

pub(super) fn draw_group_context_menu(
    app: &KassetteApp,
    action: &mut PendingAction,
    ui: &mut egui::Ui,
    group_key: &str,
    track_rows: &std::ops::Range<usize>,
    collapsed: bool,
) {
    let collect_group_tids = || -> Vec<TrackId> {
        track_rows
            .clone()
            .filter_map(|r| app.playlist.visible_track_ids.get(r).copied())
            .collect()
    };
    let collect_album_tracks = || -> Vec<Track> {
        track_rows
            .clone()
            .filter_map(|r| app.playlist.visible_track_ids.get(r).copied())
            .filter_map(|id| app.get_track(id).cloned())
            .collect()
    };
    if ui.button(t("ctx_menu.play_album")).clicked() {
        action.playlist.play_row = Some(track_rows.start);
        ui.close();
    }
    if ui.button(t("ctx_menu.add_album_queue")).clicked() {
        action.queue.queue_add = Some((collect_group_tids(), false));
        ui.close();
    }
    if ui.button(t("ctx_menu.queue_album_next")).clicked() {
        action.queue.queue_add = Some((collect_group_tids(), true));
        ui.close();
    }
    let toggle_lbl = if collapsed {
        t("ctx_menu.expand_album")
    } else {
        t("ctx_menu.collapse_album")
    };
    if ui.button(toggle_lbl).clicked() {
        action.playlist.toggle_group_collapse = Some(group_key.to_string());
        ui.close();
    }
    ui.separator();
    let track_count = track_rows.len();
    if track_count >= 2 && ui.button(t("library.scan_rg_album")).clicked() {
        action.tools.scan_album_rg_tracks = Some(collect_album_tracks());
        ui.close();
    }
    if track_count > 0 && ui.button(t("library.analyze_dr")).clicked() {
        action.tools.analyze_dr_tracks = Some((group_key.to_string(), collect_album_tracks()));
        ui.close();
    }
    if track_count > 0 && ui.button(t("ctx_menu.verify_integrity")).clicked() {
        action.tools.verify_tracks = Some((group_key.to_string(), collect_album_tracks(), false));
        ui.close();
    }
    if track_count > 0 && ui.button(t("ctx_menu.verify_transcodes")).clicked() {
        action.tools.verify_tracks = Some((group_key.to_string(), collect_album_tracks(), true));
        ui.close();
    }
    if track_count > 0 {
        draw_bpm_scan_submenu(ui, &mut action.tools, collect_album_tracks);
    }
    if track_count > 0 && ui.button(t("ctx_menu.edit_album_tags")).clicked() {
        action.tools.open_properties = Some(Some(track_rows.clone().collect()));
        ui.close();
    }
    if track_count > 0 && ui.button(t("ctx_menu.masstagger")).clicked() {
        action.tools.open_masstagger = Some(collect_album_tracks());
        ui.close();
    }
    if track_count > 0 && ui.button(t("library.mb_lookup")).clicked() {
        action.tools.open_musicbrainz = Some(collect_album_tracks());
        ui.close();
    }
    if track_count > 0 && ui.button(t("library.discogs_lookup")).clicked() {
        action.tools.open_discogs = Some(collect_album_tracks());
        ui.close();
    }
    if track_count > 0 && ui.button(t("ctx_menu.identify_acoustid")).clicked() {
        action.tools.identify_acoustid_tracks = Some(collect_album_tracks());
        ui.close();
    }
}

pub(super) fn draw_track_context_menu(
    app: &KassetteApp,
    action: &mut PendingAction,
    ui: &mut egui::Ui,
    row_idx: usize,
    track: &Track,
    can_reorder: bool,
) {
    if ui.button(t("ctx_menu.play")).clicked() {
        action.playlist.play_row = Some(row_idx);
        ui.close();
    }
    let sel_ids: Vec<TrackId> = if app.playlist.selected_rows.contains(&row_idx) {
        app.selected_track_ids()
    } else {
        vec![track.id]
    };
    let materialize_tracks = || materialize_selection_tracks(app, &sel_ids);
    draw_selection_queue_items(ui, app, &mut action.queue, &sel_ids, true);
    ui.separator();
    draw_selection_rg_verify_bpm(ui, app, &mut action.tools, &sel_ids, true);
    let edit_tags_lbl = if sel_ids.len() > 1 {
        let count_s = sel_ids.len().to_string();
        tf("ctx_menu.edit_tags_multi", &[("count", &count_s)])
    } else {
        t("ctx_menu.edit_tags_single").to_string()
    };
    let mut edit_tags_btn = egui::Button::new(edit_tags_lbl);
    if let Some(combo) = app.shortcuts.get(&crate::shortcuts::ShortcutAction::EditTags) {
        edit_tags_btn = edit_tags_btn.shortcut_text(combo.display());
    }
    if ui.add(edit_tags_btn).clicked() {
        let rows_override = if app.playlist.selected_rows.contains(&row_idx) {
            None
        } else {
            Some(vec![row_idx])
        };
        action.tools.open_properties = Some(rows_override);
        ui.close();
    }
    if ui.button(t("library.mb_lookup")).clicked() {
        action.tools.open_musicbrainz = Some(materialize_tracks());
        ui.close();
    }
    if ui.button(t("library.discogs_lookup")).clicked() {
        action.tools.open_discogs = Some(materialize_tracks());
        ui.close();
    }
    if ui.button(t("ctx_menu.identify_acoustid")).clicked() {
        action.tools.identify_acoustid_tracks = Some(materialize_tracks());
        ui.close();
    }
    draw_selection_spectrogram_and_compare(ui, app, &mut action.tools, &sel_ids, true);
    draw_selection_batch_tools(ui, app, &mut action.tools, &sel_ids, false);
    draw_text_and_run_submenus(ui, app, &mut action.tools, materialize_tracks);
    let has_youtube = sel_ids.iter().any(|id| {
        app.get_track(*id)
            .is_some_and(|t| rb_services::ytdlp::is_youtube_url(&t.path.to_string_lossy()))
    });
    if has_youtube
        && ui
            .button(t("ctx_menu.keep_clips"))
            .on_hover_text(t("ctx_menu.keep_clips_tip"))
            .clicked()
    {
        action.tools.save_youtube_clips = Some(sel_ids.clone());
        ui.close();
    }
    ui.menu_button(t("ctx_menu.set_rating"), |ui| {
        if ui.button(t("ctx_menu.clear_rating")).clicked() {
            action.tools.set_rating = Some((sel_ids.clone(), None));
            ui.close();
        }
        for stars in 1..=5_u8 {
            let lbl = if stars == 1 {
                t("ctx_menu.star_1").to_string()
            } else {
                let s = stars.to_string();
                tf("ctx_menu.star_n", &[("count", &s)])
            };
            if ui.button(lbl).clicked() {
                action.tools.set_rating = Some((sel_ids.clone(), Some(stars)));
                ui.close();
            }
        }
    });
    let any_played = sel_ids
        .iter()
        .any(|id| app.get_track(*id).is_some_and(|t| t.play_count > 0));
    if ui
        .add_enabled(any_played, egui::Button::new(t("ctx_menu.reset_play_count")))
        .clicked()
    {
        action.tools.reset_play_count = Some(sel_ids.clone());
        ui.close();
    }
    ui.separator();
    if ui
        .add_enabled(
            can_reorder,
            egui::Button::new(t("ctx_menu.move_up")).shortcut_text("Alt+Up"),
        )
        .clicked()
    {
        action.playlist.move_row_delta = -1;
        ui.close();
    }
    if ui
        .add_enabled(
            can_reorder,
            egui::Button::new(t("ctx_menu.move_down")).shortcut_text("Alt+Down"),
        )
        .clicked()
    {
        action.playlist.move_row_delta = 1;
        ui.close();
    }
    ui.menu_button(t("ctx_menu.send_to_playlist"), |ui| {
        for (p_idx, pl) in app.playlist.playlists.iter().enumerate() {
            if pl.auto_query.is_none()
                && p_idx != app.playlist.active_idx
                && ui.button(&pl.name).clicked()
            {
                action.playlist.send_to_playlist = Some((p_idx, sel_ids.clone()));
                ui.close();
            }
        }
    });
    ui.separator();
    let can_remove = app.can_remove_from_active_playlist();
    if ui
        .add_enabled(
            can_remove,
            egui::Button::new(t("ctx_menu.remove_from_playlist")),
        )
        .clicked()
    {
        action.playlist.remove_selected = true;
        ui.close();
    }
}

