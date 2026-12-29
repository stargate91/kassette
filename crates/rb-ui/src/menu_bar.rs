use crate::SondeApp;
use crate::actions::PendingAction;
use crate::file_dialogs::{FileDialogTarget, spawn_pick_files, spawn_pick_folder};
use crate::i18n::{playback_order_label, t};
use crate::jobs::{ScrobbleCmd, send_scrobble_cmd};
use crate::modals::PrefTab;
use crate::panes::{LayoutPresetKind, PaneKind, pane_count_in_tree};
use crate::playlist_state::PlaylistSortField;
use crate::shortcuts::ShortcutAction;
use crate::theme::ThemeTokens;
use crate::window_chrome::{draw_brand_badge, draw_titlebar_drag_strip, draw_window_controls};
use eframe::egui;
use rb_core::{PlaybackOrder, PlaybackState, ReplayGainMode};

fn shortcut_menu_button(
    ui: &mut egui::Ui,
    app: &SondeApp,
    act: ShortcutAction,
    label_key: &str,
) -> egui::Response {
    shortcut_menu_button_enabled(ui, app, true, act, label_key)
}

fn shortcut_menu_button_enabled(
    ui: &mut egui::Ui,
    app: &SondeApp,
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

fn style_titlebar_menu(ui: &mut egui::Ui, tokens: &ThemeTokens) {
    rack_ui::style_titlebar_menu(ui, &tokens.to_rack());
}

pub(crate) fn draw_custom_titlebar(
    app: &mut SondeApp,
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    tokens: &ThemeTokens,
) {
    let accent = tokens.accent;
    let titlebar_bg = tokens.header_fill(app.appearance.backdrop_rendered);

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
                    style_titlebar_menu(ui, tokens);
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
                    let title_str = if app.active_playback_state() == PlaybackState::Stopped
                        || app.current_window_title.is_empty()
                    {
                        "Sonde"
                    } else {
                        app.current_window_title.as_str()
                    };
                    draw_titlebar_drag_strip(ui, title_str);
                });
            });
        });
}

fn draw_file_menu(ui: &mut egui::Ui, app: &mut SondeApp, ctx: &egui::Context) {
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

pub(crate) fn draw_playlist_sort_buttons(
    ui: &mut egui::Ui,
    mut on_pick: impl FnMut(PlaylistSortField),
) {
    for &(field, key) in &PlaylistSortField::MENU_ITEMS {
        if ui.button(t(key)).clicked() {
            ui.close();
            on_pick(field);
        }
    }
}

fn draw_edit_menu(ui: &mut egui::Ui, app: &mut SondeApp, pending: &mut PendingAction) {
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
    let has_playlist_sel = !app.playlist.selected_rows.is_empty();
    let sel_ids = app.selected_track_ids();
    let can_cut = app.active_pane == crate::library_views::ActivePane::Playlist
        && can_remove
        && has_playlist_sel;
    let can_copy = !sel_ids.is_empty();
    let can_paste = app.playlist.active_is_manual() && !app.playlist.clipboard_tracks.is_empty();

    if shortcut_menu_button_enabled(ui, app, can_cut, ShortcutAction::CutSelected, "menu.cut")
        .clicked()
    {
        ui.close();
        app.cut_selected_tracks(None);
    }
    if shortcut_menu_button_enabled(ui, app, can_copy, ShortcutAction::CopySelected, "menu.copy")
        .clicked()
    {
        ui.close();
        app.copy_selected_tracks(None);
    }
    if shortcut_menu_button_enabled(ui, app, can_paste, ShortcutAction::PasteTracks, "menu.paste")
        .clicked()
    {
        ui.close();
        app.paste_clipboard_tracks(None);
    }
    ui.separator();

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
    let can_select_all = match app.active_pane {
        crate::library_views::ActivePane::Playlist => has_visible,
        crate::library_views::ActivePane::Library => match app.browser.pane_mode {
            crate::library_views::LibraryBrowserPaneMode::Grid => match app.browser.grid_mode {
                crate::album_cards::GridEntityMode::Albums => {
                    !app.browser.album_grid_cache.indices.is_empty()
                }
                crate::album_cards::GridEntityMode::Artists => {
                    !app.browser.artist_grid_cache.indices.is_empty()
                }
            },
            crate::library_views::LibraryBrowserPaneMode::Tree => {
                !app.browser.tree_cache.flat_rows.is_empty()
            }
            crate::library_views::LibraryBrowserPaneMode::Facets => false,
        },
    };
    if shortcut_menu_button_enabled(
        ui,
        app,
        can_select_all,
        ShortcutAction::SelectAll,
        "menu.select_all",
    )
    .clicked()
    {
        ui.close();
        app.select_all_in_active_pane();
    }

    let can_selection = can_remove && has_playlist_sel;
    let can_sort_selection = can_selection && app.playlist.selected_rows.len() >= 2;
    let can_crop = can_selection
        && app
            .playlist
            .selected_rows
            .iter()
            .filter(|&&r| r < app.playlist.visible_track_ids.len())
            .count()
            < active_pl_tracks;
    ui.add_enabled_ui(can_selection, |ui| {
        ui.menu_button(t("menu.selection"), |ui| {
            if shortcut_menu_button_enabled(
                ui,
                app,
                can_selection,
                ShortcutAction::RemoveSelected,
                "common.remove",
            )
            .clicked()
            {
                ui.close();
                pending.playlist.remove_selected = true;
            }
            if ui
                .add_enabled(can_crop, egui::Button::new(t("menu.crop")))
                .clicked()
            {
                ui.close();
                pending.playlist.crop_selected = true;
            }
            ui.add_enabled_ui(can_sort_selection, |ui| {
                ui.menu_button(t("menu.sort"), |ui| {
                    draw_playlist_sort_buttons(ui, |field| {
                        pending.playlist.sort_selection = Some(field);
                    });
                });
            });
        });
    });

    let active_idx = app.playlist.active_idx;
    let can_sort = app.playlist.active_is_manual() && active_pl_tracks >= 2;
    ui.add_enabled_ui(can_sort, |ui| {
        ui.menu_button(t("menu.sort"), |ui| {
            draw_playlist_sort_buttons(ui, |field| {
                pending.playlist.sort_playlist = Some((active_idx, field));
            });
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

fn draw_view_menu(ui: &mut egui::Ui, app: &mut SondeApp, ctx: &egui::Context) {
    ui.set_min_width(220.0);
    let mut on_top = app.always_on_top;
    if ui.checkbox(&mut on_top, t("menu.always_on_top")).changed() {
        app.set_always_on_top(ctx, on_top);
    }

    let pane_total = pane_count_in_tree(&app.tree);
    let toggle_pane = |ui: &mut egui::Ui, app: &mut SondeApp, kind: PaneKind, label: &str| {
        let mut enabled = app.has_pane(kind);
        let can_toggle = !(enabled && pane_total <= 1);
        if ui
            .add_enabled(can_toggle, egui::Checkbox::new(&mut enabled, label))
            .changed()
        {
            app.toggle_pane_kind(kind);
        }
    };

    ui.menu_button(t("menu.panels"), |ui| {
        for kind in PaneKind::AUXILIARY {
            toggle_pane(ui, app, kind, kind.label());
        }
        ui.separator();
        for kind in PaneKind::PRIMARY {
            toggle_pane(ui, app, kind, kind.label());
        }
    });

    ui.menu_button(t("menu.layout"), |ui| {
        ui.checkbox(&mut app.layout_editing_mode, t("menu.layout_editing_mode"));
        ui.separator();
        for preset in LayoutPresetKind::ALL {
            if ui.button(preset.label()).clicked() {
                preset.apply(app);
                ui.close();
            }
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
    if ui.button(t("menu.hide_to_tray")).clicked() {
        app.window_hidden = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        ui.close();
    }
}

fn draw_playback_menu(ui: &mut egui::Ui, app: &mut SondeApp) {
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
    if ui.button(t("menu.sleep_timer")).clicked() {
        app.modals.sleep_timer.open = true;
        ui.close();
    }

    let mut scrobble_on = app.services.lastfm.enabled;
    if ui
        .checkbox(&mut scrobble_on, t("menu.scrobble_tracks"))
        .changed()
    {
        app.services.lastfm.enabled = scrobble_on;
        send_scrobble_cmd(
            app.services.scrobble_tx.as_ref(),
            ScrobbleCmd::UpdateConfig(app.services.lastfm.clone()),
        );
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

fn draw_library_menu(ui: &mut egui::Ui, app: &mut SondeApp) {
    ui.set_min_width(200.0);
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
