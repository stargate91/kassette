use crate::KassetteApp;
use crate::actions::PendingAction;
use crate::file_dialogs::{FileDialogTarget, spawn_pick_files, spawn_pick_folder};
use crate::i18n::{playback_order_label, t, tf};
use crate::jobs::{ScrobbleCmd, send_scrobble_cmd};
use crate::mini_deck::toggle_mini_mode;
use crate::modals::PrefTab;
use crate::panes::{LayoutPresetKind, PaneKind, pane_count_in_tree};
use crate::playlist_state::PlaylistSortField;
use crate::shortcuts::ShortcutAction;
use crate::theme::ThemeTokens;
use crate::window_chrome::{draw_brand_badge, draw_titlebar_drag_strip, draw_window_controls};
use eframe::egui;
use rb_core::{PlaybackOrder, PlaybackState, ReplayGainMode, Track};

fn shortcut_menu_button(
    ui: &mut egui::Ui,
    app: &KassetteApp,
    act: ShortcutAction,
    label_key: &str,
) -> egui::Response {
    shortcut_menu_button_enabled(ui, app, true, act, label_key)
}

fn shortcut_menu_button_enabled(
    ui: &mut egui::Ui,
    app: &KassetteApp,
    enabled: bool,
    act: ShortcutAction,
    label_key: &str,
) -> egui::Response {
    let mut btn = egui::Button::new(t(label_key));
    if let Some(combo) = app.shortcuts.get(&act) {
        btn = btn.shortcut_text(combo.display());
    }
    ui.add_enabled(enabled, btn)
}

pub(crate) fn draw_custom_titlebar(
    app: &mut KassetteApp,
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    tokens: &ThemeTokens,
) {
    let accent = tokens.accent;
    let titlebar_bg = tokens.header_fill(app.backdrop_rendered);

    egui::Panel::top("custom_titlebar")
        .frame(
            egui::Frame::new()
                .fill(titlebar_bg)
                .stroke(egui::Stroke::new(1.0, tokens.border_subtle))
                .inner_margin(egui::Margin::symmetric(8, 4)),
        )
        .show(ui, |ui| {
            ui.style_mut().interaction.selectable_labels = false;
            ui.horizontal(|ui| {
                draw_brand_badge(ui, accent);
                ui.add_space(4.0);

                // Draw menu buttons inside a compact horizontal scope without MenuBar::ui(),
                // which otherwise steals full remaining width in egui 0.38 and pushes
                // right-aligned window controls + drag strip off-screen.
                let mut pending = PendingAction::default();
                ui.horizontal(|ui| {
                    ui.visuals_mut().button_frame = false;
                    ui.menu_button(t("menu.file"), |ui| {
                        draw_file_menu(ui, app, ctx);
                    });
                    ui.menu_button(t("menu.edit"), |ui| {
                        draw_edit_menu(ui, app, &mut pending);
                    });
                    ui.menu_button(t("menu.view"), |ui| {
                        draw_view_menu(ui, app, ctx);
                    });
                    ui.menu_button(t("menu.playback"), |ui| {
                        draw_playback_menu(ui, app);
                    });
                    ui.menu_button(t("menu.library"), |ui| {
                        draw_library_menu(ui, app);
                    });
                    ui.menu_button(t("menu.help"), |ui| {
                        ui.set_min_width(180.0);
                        if ui.button(t("menu.about")).clicked() {
                            ui.close();
                            app.modals.about_open = true;
                        }
                    });
                });
                pending.apply(app, ctx);

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    draw_window_controls(ui);
                    if ui
                        .small_button(t("menu.mini_btn"))
                        .on_hover_text(t("menu.mini_btn_tip"))
                        .clicked()
                    {
                        toggle_mini_mode(app, ctx);
                    }
                    if app.scanning {
                        ui.separator();
                        ui.label(t("menu.scanning"));
                        ui.spinner();
                    }
                    let title_str = if app.active_playback_state() == PlaybackState::Stopped {
                        ""
                    } else {
                        app.current_window_title.as_str()
                    };
                    draw_titlebar_drag_strip(ui, title_str);
                });
            });
        });
}

fn draw_file_menu(ui: &mut egui::Ui, app: &mut KassetteApp, ctx: &egui::Context) {
    ui.set_min_width(250.0);
    if shortcut_menu_button(ui, app, ShortcutAction::AddFiles, "menu.add_files").clicked() {
        ui.close();
        spawn_pick_files(
            FileDialogTarget::ImportAudioFiles,
            None,
            app.bg_tx.clone(),
        );
    }
    if ui.button(t("menu.add_folder")).clicked() {
        ui.close();
        spawn_pick_folder(FileDialogTarget::ImportFolder, app.bg_tx.clone());
    }
    if shortcut_menu_button(ui, app, ShortcutAction::OpenUrl, "menu.open_url").clicked() {
        ui.close();
        app.modals.open_location.open = true;
    }
    ui.separator();
    if shortcut_menu_button(ui, app, ShortcutAction::NewPlaylist, "menu.new_playlist").clicked() {
        ui.close();
        app.create_manual_playlist();
    }
    if ui.button(t("menu.new_autoplaylist")).clicked() {
        ui.close();
        app.modals.autoplaylist.editing_playlist_idx = None;
        app.modals.autoplaylist.name.clear();
        app.modals.autoplaylist.query.clear();
        app.modals.autoplaylist.open = true;
    }
    if ui.button(t("menu.import_playlist")).clicked() {
        ui.close();
        spawn_pick_files(
            FileDialogTarget::ImportAudioFiles,
            Some((t("menu.playlists_filter"), &["m3u8", "m3u", "pls"])),
            app.bg_tx.clone(),
        );
    }
    if shortcut_menu_button(
        ui,
        app,
        ShortcutAction::ExportPlaylist,
        "menu.export_active_playlist",
    )
    .clicked()
    {
        ui.close();
        app.spawn_export_active_playlist_dialog();
    }
    ui.separator();
    if shortcut_menu_button(ui, app, ShortcutAction::OpenPrefs, "menu.preferences").clicked() {
        ui.close();
        app.modals.prefs.open = true;
    }
    ui.separator();
    if ui.button(t("menu.exit")).clicked() {
        ui.close();
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

fn draw_edit_menu(ui: &mut egui::Ui, app: &mut KassetteApp, pending: &mut PendingAction) {
    ui.set_min_width(220.0);
    let can_undo = !app.playlist.undo_stack.is_empty();
    let can_redo = !app.playlist.redo_stack.is_empty();
    if shortcut_menu_button_enabled(ui, app, can_undo, ShortcutAction::Undo, "menu.undo").clicked() {
        ui.close();
        app.undo_playlist_edit();
    }
    if shortcut_menu_button_enabled(ui, app, can_redo, ShortcutAction::Redo, "menu.redo").clicked() {
        ui.close();
        app.redo_playlist_edit();
    }
    ui.separator();

    let can_remove = app.can_remove_from_active_playlist();
    let has_visible = !app.playlist.visible_track_ids.is_empty();
    let active_pl_tracks = app
        .playlist
        .active_playlist()
        .map_or(0, |pl| pl.tracks.len());

    if ui
        .add_enabled(can_remove && active_pl_tracks > 0, egui::Button::new(t("menu.clear")))
        .clicked()
    {
        ui.close();
        app.clear_active_playlist();
    }
    if shortcut_menu_button_enabled(
        ui,
        app,
        has_visible,
        ShortcutAction::SelectAll,
        "menu.select_all",
    )
    .clicked()
    {
        ui.close();
        app.playlist.selection_anchor = None;
        app.playlist
            .selected_rows
            .replace((0..app.playlist.visible_track_ids.len()).collect());
    }

    let sel_ids = app.selected_track_ids();
    ui.add_enabled_ui(!sel_ids.is_empty(), |ui| {
        ui.menu_button(t("menu.selection"), |ui| {
            let materialize_tracks = |app: &KassetteApp| -> Vec<Track> {
                sel_ids
                    .iter()
                    .filter_map(|id| app.get_track(*id).cloned())
                    .collect()
            };
            if ui.button(t("menu.play")).clicked() {
                ui.close();
                if let Some(&first_row) = app.playlist.selected_rows.iter().next() {
                    app.play_visible_row(first_row);
                }
            }
            if ui.button(t("ctx_menu.add_to_queue")).clicked() {
                ui.close();
                pending.queue.queue_add = Some((sel_ids.clone(), false));
            }
            if ui.button(t("ctx_menu.queue_next")).clicked() {
                ui.close();
                pending.queue.queue_add = Some((sel_ids.clone(), true));
            }
            ui.separator();
            if ui.button(t("ctx_menu.file_ops")).clicked() {
                ui.close();
                pending.tools.open_file_ops = Some(materialize_tracks(app));
            }
            if ui.button(t("ctx_menu.masstagger")).clicked() {
                ui.close();
                pending.tools.open_masstagger = Some(materialize_tracks(app));
            }
            if ui.button(t("library.discogs_lookup")).clicked() {
                ui.close();
                pending.tools.open_discogs = Some(materialize_tracks(app));
            }
            if ui.button(t("ctx_menu.convert")).clicked() {
                ui.close();
                pending.tools.open_converter = Some(materialize_tracks(app));
            }
            if ui.button(t("ctx_menu.scan_rg_track")).clicked() {
                ui.close();
                pending.tools.scan_rg_tracks.extend(materialize_tracks(app));
            }
            if sel_ids.len() >= 2 && ui.button(t("library.scan_rg_album")).clicked() {
                ui.close();
                pending.tools.scan_album_rg_tracks = Some(materialize_tracks(app));
            }
            if ui.button(t("ctx_menu.verify_integrity")).clicked() {
                ui.close();
                let tracks = materialize_tracks(app);
                let label = if tracks.len() == 1 {
                    tracks[0]
                        .tags
                        .get_first("TITLE")
                        .unwrap_or_else(|| t("ctx_menu.dr_single_track"))
                        .to_string()
                } else {
                    let count_s = tracks.len().to_string();
                    tf("ctx_menu.dr_selected_tracks", &[("count", &count_s)])
                };
                pending.tools.verify_tracks = Some((label, tracks, false));
            }
            if ui.button(t("ctx_menu.verify_transcodes")).clicked() {
                ui.close();
                let tracks = materialize_tracks(app);
                let label = if tracks.len() == 1 {
                    tracks[0]
                        .tags
                        .get_first("TITLE")
                        .unwrap_or_else(|| t("ctx_menu.dr_single_track"))
                        .to_string()
                } else {
                    let count_s = tracks.len().to_string();
                    tf("ctx_menu.dr_selected_tracks", &[("count", &count_s)])
                };
                pending.tools.verify_tracks = Some((label, tracks, true));
            }
            if sel_ids.len() == 1
                && let Some(single) = materialize_tracks(app).into_iter().next()
                && !single.is_stream()
                && ui.button(t("ctx_menu.spectrogram")).clicked()
            {
                ui.close();
                pending.tools.open_spectrogram = Some(single);
            }
            if sel_ids.len() == 2 && ui.button(t("ctx_menu.bit_compare")).clicked() {
                ui.close();
                let tracks = materialize_tracks(app);
                if tracks.len() == 2 {
                    pending.tools.bit_compare_tracks = Some((tracks[0].clone(), tracks[1].clone()));
                }
            }
            crate::panes::playlist::draw_bpm_scan_submenu(ui, &mut pending.tools, || {
                materialize_tracks(app)
            });
            crate::panes::playlist::draw_text_and_run_submenus(
                ui,
                app,
                &mut pending.tools,
                || materialize_tracks(app),
            );
            ui.separator();
            if shortcut_menu_button_enabled(
                ui,
                app,
                can_remove,
                ShortcutAction::RemoveSelected,
                "common.remove",
            )
            .clicked()
            {
                ui.close();
                app.remove_selected_from_playlist();
            }
            if shortcut_menu_button(ui, app, ShortcutAction::EditTags, "menu.properties").clicked()
            {
                ui.close();
                pending.tools.open_properties = Some(None);
            }
        });
    });

    let active_idx = app.playlist.active_idx;
    let can_sort = app.playlist.active_is_manual() && active_pl_tracks >= 2;
    ui.add_enabled_ui(can_sort, |ui| {
        ui.menu_button(t("menu.sort"), |ui| {
            for (field, lbl) in [
                (PlaylistSortField::Artist, t("playlist.sort_by_artist")),
                (PlaylistSortField::Album, t("playlist.sort_by_album")),
                (PlaylistSortField::Title, t("playlist.sort_by_title")),
                (PlaylistSortField::Randomize, t("playlist.sort_randomize")),
            ] {
                if ui.button(lbl).clicked() {
                    ui.close();
                    pending.playlist.sort_playlist = Some((active_idx, field));
                }
            }
        });
    });

    if shortcut_menu_button(ui, app, ShortcutAction::FocusSearch, "menu.search").clicked() {
        ui.close();
        app.browser.focus_search_requested = true;
    }

    ui.separator();
    if ui
        .add_enabled(
            can_remove && active_pl_tracks >= 2,
            egui::Button::new(t("menu.remove_duplicates")),
        )
        .clicked()
    {
        ui.close();
        app.remove_duplicates_from_playlist();
    }
    if ui
        .add_enabled(
            can_remove && active_pl_tracks > 0,
            egui::Button::new(t("menu.remove_dead_items")),
        )
        .clicked()
    {
        ui.close();
        app.remove_dead_items_from_playlist();
    }
}

fn draw_view_menu(ui: &mut egui::Ui, app: &mut KassetteApp, ctx: &egui::Context) {
    ui.set_min_width(220.0);
    let mut on_top = app.always_on_top;
    if ui.checkbox(&mut on_top, t("menu.always_on_top")).changed() {
        app.set_always_on_top(ctx, on_top);
    }

    let pane_total = pane_count_in_tree(&app.tree);
    let toggle_pane = |ui: &mut egui::Ui, app: &mut KassetteApp, kind: PaneKind, label: &str| {
        let mut enabled = app.has_pane(kind);
        let can_toggle = !(enabled && pane_total <= 1);
        if ui
            .add_enabled(can_toggle, egui::Checkbox::new(&mut enabled, label))
            .changed()
        {
            app.toggle_pane_kind(kind);
        }
    };

    ui.menu_button(t("menu.visualizations"), |ui| {
        toggle_pane(ui, app, PaneKind::Spectrum, PaneKind::Spectrum.label());
        toggle_pane(ui, app, PaneKind::VuMeter, PaneKind::VuMeter.label());
    });
    ui.menu_button(t("menu.panels"), |ui| {
        for kind in PaneKind::AUXILIARY {
            toggle_pane(ui, app, kind, kind.label());
        }
        ui.separator();
        for kind in PaneKind::PRIMARY {
            toggle_pane(ui, app, kind, kind.label());
        }
    });
    toggle_pane(ui, app, PaneKind::Console, t("menu.console"));
    if ui.button(t("menu.internet_radio")).clicked() {
        app.focus_or_open_pane(PaneKind::RadioBrowser);
        ui.close();
    }
    if ui.button(t("menu.web_remote")).clicked() {
        app.modals.prefs.tab = PrefTab::Remote;
        app.modals.prefs.open = true;
        ui.close();
    }

    ui.menu_button(t("menu.layout"), |ui| {
        ui.checkbox(&mut app.layout_editing_mode, t("menu.layout_editing_mode"));
        ui.separator();
        for preset in LayoutPresetKind::ALL {
            if ui.button(preset.label()).clicked() {
                app.tree = preset.build_tree();
                ui.close();
            }
        }
        ui.separator();
        if ui.button(t("menu.reset_default_layout")).clicked() {
            app.tree = LayoutPresetKind::DefaultSplit.build_tree();
            ui.close();
        }
    });

    ui.separator();
    if shortcut_menu_button(ui, app, ShortcutAction::JumpToPlaying, "menu.jump_to_playing").clicked()
    {
        if let Some(row) = app.playback.playing_row_idx {
            app.select_single_row(row);
            app.playlist.scroll_to_row = Some((row, Some(egui::Align::Center)));
        }
        ui.close();
    }
    if ui.button(t("menu.mini_deck_mode")).clicked() {
        toggle_mini_mode(app, ctx);
        ui.close();
    }
    if ui.button(t("menu.hide_to_tray")).clicked() {
        app.window_hidden = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        ui.close();
    }
    ui.separator();
    if shortcut_menu_button(ui, app, ShortcutAction::CommandPalette, "menu.command_palette")
        .clicked()
    {
        app.modals.command_palette.toggle();
        ui.close();
    }
    if ui.button(t("menu.abx_comparator")).clicked() {
        let sel = app.selected_tracks();
        if sel.len() >= 2 {
            app.modals
                .abx
                .open_with_tracks(sel[0].clone(), sel[1].clone());
        } else {
            app.modals.abx.open = true;
        }
        ui.close();
    }
}

fn draw_playback_menu(ui: &mut egui::Ui, app: &mut KassetteApp) {
    ui.set_min_width(230.0);
    let state = app.active_playback_state();
    let is_active = state != PlaybackState::Stopped;
    if shortcut_menu_button_enabled(
        ui,
        app,
        is_active,
        ShortcutAction::StopPlayback,
        "menu.stop",
    )
    .clicked()
    {
        ui.close();
        app.stop_playback();
    }
    if shortcut_menu_button_enabled(ui, app, is_active, ShortcutAction::PlayPause, "menu.pause")
        .clicked()
    {
        ui.close();
        app.toggle_play_pause();
    }
    let can_play = !app.playlist.visible_track_ids.is_empty() || state == PlaybackState::Paused;
    if shortcut_menu_button_enabled(
        ui,
        app,
        can_play,
        ShortcutAction::PlaySelected,
        "menu.play",
    )
    .clicked()
    {
        ui.close();
        if state == PlaybackState::Paused {
            app.toggle_play_pause();
        } else {
            let row = app.playlist.primary_row.unwrap_or(0);
            app.play_visible_row(row);
        }
    }
    if shortcut_menu_button(ui, app, ShortcutAction::PrevTrack, "menu.previous").clicked() {
        ui.close();
        app.play_prev();
    }
    if shortcut_menu_button(ui, app, ShortcutAction::NextTrack, "menu.next").clicked() {
        ui.close();
        app.play_next();
    }
    if ui
        .add_enabled(
            !app.playlist.visible_track_ids.is_empty(),
            egui::Button::new(t("menu.random")),
        )
        .clicked()
    {
        ui.close();
        app.play_random();
    }

    ui.separator();
    ui.menu_button(t("menu.order_menu"), |ui| {
        for ord in PlaybackOrder::ALL {
            if ui
                .radio_value(&mut app.playback.order, ord, playback_order_label(ord))
                .clicked()
            {
                app.rebuild_shuffle_deck();
                app.queue_next_track();
            }
        }
    });
    if ui
        .checkbox(&mut app.playback.stop_after_current, t("menu.stop_after_current"))
        .changed()
    {
        app.queue_next_track();
    }
    if ui
        .checkbox(
            &mut app.playback.follows_cursor,
            t("menu.playback_follows_cursor"),
        )
        .changed()
    {
        app.queue_next_track();
    }
    ui.checkbox(
        &mut app.playback.cursor_follows_playback,
        t("menu.cursor_follows_playback"),
    )
    .on_hover_text(t("menu.cursor_follows_playback_tip"));
    if ui
        .checkbox(&mut app.playback.skip_query_enabled, t("menu.skip_matching"))
        .changed()
    {
        app.queue_next_track();
    }
    if ui
        .checkbox(&mut app.playback.auto_dj.enabled, t("menu.auto_dj"))
        .changed()
    {
        app.queue_next_track();
    }
    if ui.button(t("menu.sleep_timer")).clicked() {
        app.modals.sleep_timer.open = true;
        ui.close();
    }

    let mut scrobble_on = app.lastfm.enabled;
    if ui
        .checkbox(&mut scrobble_on, t("menu.scrobble_tracks"))
        .changed()
    {
        app.lastfm.enabled = scrobble_on;
        send_scrobble_cmd(
            app.scrobble_tx.as_ref(),
            ScrobbleCmd::UpdateConfig(app.lastfm.clone()),
        );
    }

    if ui
        .add_enabled(
            !app.playback.queue.is_empty(),
            egui::Button::new(tf(
                "menu.flush_queue",
                &[("count", &app.playback.queue.len().to_string())],
            )),
        )
        .clicked()
    {
        app.flush_queue();
        ui.close();
    }

    ui.separator();
    ui.menu_button(t("menu.replay_gain_menu"), |ui| {
        for (mode, label) in [
            (ReplayGainMode::Off, t("common.none")),
            (ReplayGainMode::Track, t("prefs.playback.rg_track")),
            (ReplayGainMode::Album, t("prefs.playback.rg_album")),
        ] {
            ui.radio_value(&mut app.playback.replay_gain_mode, mode, label);
        }
    });
}

fn draw_library_menu(ui: &mut egui::Ui, app: &mut KassetteApp) {
    ui.set_min_width(200.0);
    for kind in [
        PaneKind::AlbumList,
        PaneKind::AlbumGrid,
        PaneKind::Facets,
        PaneKind::Insights,
    ] {
        if ui.button(kind.label()).clicked() {
            app.focus_or_open_pane(kind);
            ui.close();
        }
    }
    ui.separator();
    if shortcut_menu_button(ui, app, ShortcutAction::FocusSearch, "menu.search").clicked() {
        app.browser.focus_search_requested = true;
        ui.close();
    }
    if ui.button(t("menu.rescan_library")).clicked() {
        app.trigger_rescan(Vec::new());
        ui.close();
    }
    if ui.button(t("menu.configure")).clicked() {
        app.modals.prefs.tab = PrefTab::Library;
        app.modals.prefs.open = true;
        ui.close();
    }
}
