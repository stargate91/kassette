use crate::KassetteApp;
use crate::modals::PrefTab;
use crate::panes::PendingAction;
use super::ColumnSpec;
use eframe::egui;
use egui::RichText;
use rb_core::{Track, TrackId};

pub(super) fn draw_column_header_context_menu(
    app: &KassetteApp,
    action: &mut PendingAction,
    ui: &mut egui::Ui,
    col_nr: usize,
) {
    ui.label(RichText::new("Columns").small().strong());
    if col_nr > 0 {
        ui.separator();
        if ui
            .add_enabled(col_nr > 1, egui::Button::new("Move Column Left"))
            .clicked()
        {
            action.playlist.reorder_column = Some((col_nr, col_nr - 1));
            ui.close();
        }
        if ui
            .add_enabled(
                col_nr + 1 < app.columns.len(),
                egui::Button::new("Move Column Right"),
            )
            .clicked()
        {
            action.playlist.reorder_column = Some((col_nr, col_nr + 1));
            ui.close();
        }
        if app.playlist.sort_col.is_some() && ui.button("Clear Sort (Manual Order)").clicked() {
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
    if ui.button("Reset Default Columns").clicked() {
        action.playlist.reset_default_columns = true;
        ui.close();
    }
    if ui.button("Configure Columns...").clicked() {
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
    if ui.button("Play Album").clicked() {
        action.playlist.play_row = Some(track_rows.start);
        ui.close();
    }
    if ui.button("Add Album to Playback Queue").clicked() {
        action.queue.queue_add = Some((collect_group_tids(), false));
        ui.close();
    }
    if ui.button("Queue Album Next").clicked() {
        action.queue.queue_add = Some((collect_group_tids(), true));
        ui.close();
    }
    let toggle_lbl = if collapsed {
        "Expand Album"
    } else {
        "Collapse Album"
    };
    if ui.button(toggle_lbl).clicked() {
        action.playlist.toggle_group_collapse = Some(group_key.to_string());
        ui.close();
    }
    ui.separator();
    let track_count = track_rows.len();
    if track_count >= 2 && ui.button("Scan ReplayGain (as Album)").clicked() {
        action.tools.scan_album_rg_tracks = Some(collect_album_tracks());
        ui.close();
    }
    if track_count > 0 && ui.button("Analyze Dynamic Range...").clicked() {
        action.tools.analyze_dr_tracks = Some((group_key.to_string(), collect_album_tracks()));
        ui.close();
    }
    if track_count > 0 && ui.button("Edit Album Tags...").clicked() {
        action.tools.open_properties = Some(Some(track_rows.clone().collect()));
        ui.close();
    }
    if track_count > 0 && ui.button("Lookup on MusicBrainz...").clicked() {
        action.tools.open_musicbrainz = Some(collect_album_tracks());
        ui.close();
    }
    if track_count > 0 && ui.button("Identify via Acoustic Fingerprint (AcoustID)...").clicked() {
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
    if ui.button("Play").clicked() {
        action.playlist.play_row = Some(row_idx);
        ui.close();
    }
    let sel_ids: Vec<TrackId> = if app.playlist.selected_rows.contains(&row_idx) {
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
        action.queue.queue_add = Some((sel_ids.clone(), false));
        ui.close();
    }
    if ui.button("Queue Next").clicked() {
        action.queue.queue_add = Some((sel_ids.clone(), true));
        ui.close();
    }
    let any_queued = sel_ids
        .iter()
        .any(|id| app.playback.queue_labels.contains_key(id));
    if any_queued && ui.button("Remove from Playback Queue").clicked() {
        action.queue.queue_remove_ids.extend(sel_ids.iter().copied());
        ui.close();
    }
    if !app.playback.queue.is_empty() && ui.button("Flush Playback Queue").clicked() {
        action.queue.queue_flush = true;
        ui.close();
    }
    ui.separator();
    if ui.button("Scan ReplayGain (Track)").clicked() {
        action.tools.scan_rg_tracks.extend(materialize_tracks());
        ui.close();
    }
    if sel_ids.len() >= 2 && ui.button("Scan ReplayGain (as Album)").clicked() {
        action.tools.scan_album_rg_tracks = Some(materialize_tracks());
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
        action.tools.analyze_dr_tracks = Some((label, tracks));
        ui.close();
    }
    let edit_tags_lbl = if sel_ids.len() > 1 {
        format!("Edit Tags ({} tracks, Alt+Enter)...", sel_ids.len())
    } else {
        "Edit Tags / Properties (Alt+Enter)...".to_string()
    };
    if ui.button(edit_tags_lbl).clicked() {
        let rows_override = if app.playlist.selected_rows.contains(&row_idx) {
            None
        } else {
            Some(vec![row_idx])
        };
        action.tools.open_properties = Some(rows_override);
        ui.close();
    }
    if ui.button("Lookup on MusicBrainz...").clicked() {
        action.tools.open_musicbrainz = Some(materialize_tracks());
        ui.close();
    }
    if ui.button("Identify via Acoustic Fingerprint (AcoustID)...").clicked() {
        action.tools.identify_acoustid_tracks = Some(materialize_tracks());
        ui.close();
    }
    if sel_ids.len() == 2 && ui.button("ABX Comparator...").clicked() {
        let tracks = materialize_tracks();
        if tracks.len() == 2 {
            action.tools.open_abx = Some((tracks[0].clone(), tracks[1].clone()));
        }
        ui.close();
    }
    if ui.button("File Operations: Rename / Move...").clicked() {
        action.tools.open_file_ops = Some(materialize_tracks());
        ui.close();
    }
    if ui.button("Convert...").clicked() {
        action.tools.open_converter = Some(materialize_tracks());
        ui.close();
    }
    let has_youtube = sel_ids.iter().any(|id| {
        app.get_track(*id)
            .is_some_and(|t| rb_services::ytdlp::is_youtube_url(&t.path.to_string_lossy()))
    });
    if has_youtube
        && ui
            .button("Keep / Save Clip(s) to Folder...")
            .on_hover_text("Save YouTube clip(s) permanently to disk and promote into Library & Stats")
            .clicked()
    {
        action.tools.save_youtube_clips = Some(sel_ids.clone());
        ui.close();
    }
    ui.menu_button("Set Rating", |ui| {
        if ui.button("Clear Rating").clicked() {
            action.tools.set_rating = Some((sel_ids.clone(), None));
            ui.close();
        }
        for stars in 1..=5_u8 {
            let lbl = if stars == 1 {
                "1 Star".to_string()
            } else {
                format!("{stars} Stars")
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
        .add_enabled(any_played, egui::Button::new("Reset Play Count"))
        .clicked()
    {
        action.tools.reset_play_count = Some(sel_ids.clone());
        ui.close();
    }
    ui.separator();
    if ui
        .add_enabled(can_reorder, egui::Button::new("Move Up (Alt+Up)"))
        .clicked()
    {
        action.playlist.move_row_delta = -1;
        ui.close();
    }
    if ui
        .add_enabled(can_reorder, egui::Button::new("Move Down (Alt+Down)"))
        .clicked()
    {
        action.playlist.move_row_delta = 1;
        ui.close();
    }
    ui.menu_button("Send to Playlist", |ui| {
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
        .add_enabled(can_remove, egui::Button::new("Remove from Playlist"))
        .clicked()
    {
        action.playlist.remove_selected = true;
        ui.close();
    }
}

