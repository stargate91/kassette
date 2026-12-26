use crate::KassetteApp;
use crate::file_dialogs::{FileDialogTarget, spawn_pick_files, spawn_pick_folder};
use crate::i18n::{playback_order_label, t, tf};
use crate::mini_deck::toggle_mini_mode;
use crate::panes::{LayoutPresetKind, PaneKind, pane_count_in_tree};
use crate::shortcuts::ShortcutAction;
use crate::theme::ThemeTokens;
use crate::window_chrome::{draw_brand_badge, draw_titlebar_drag_strip, draw_window_controls};
use eframe::egui;
use rb_core::{PlaybackOrder, PlaybackState, ReplayGainMode};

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
                ui.horizontal(|ui| {
                    ui.visuals_mut().button_frame = false;
                    ui.menu_button(t("menu.file"), |ui| {
                        ui.set_min_width(250.0);
                        if shortcut_menu_button(ui, app, ShortcutAction::AddFiles, "menu.add_files")
                            .clicked()
                        {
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
                        if shortcut_menu_button(ui, app, ShortcutAction::OpenUrl, "menu.open_url")
                            .clicked()
                        {
                            ui.close();
                            app.modals.open_location.open = true;
                        }
                        if ui.button(t("menu.rescan_library")).clicked() {
                            ui.close();
                            app.trigger_rescan(Vec::new());
                        }
                        ui.separator();
                        if shortcut_menu_button(
                            ui,
                            app,
                            ShortcutAction::NewPlaylist,
                            "menu.new_playlist",
                        )
                        .clicked()
                        {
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
                        let has_sel = !app.selected_track_ids().is_empty();
                        if shortcut_menu_button_enabled(
                            ui,
                            app,
                            has_sel,
                            ShortcutAction::EditTags,
                            "menu.properties",
                        )
                        .clicked()
                        {
                            ui.close();
                            app.open_properties_modal(None);
                        }
                        if shortcut_menu_button(
                            ui,
                            app,
                            ShortcutAction::OpenPrefs,
                            "menu.preferences",
                        )
                        .clicked()
                        {
                            ui.close();
                            app.modals.prefs.open = true;
                        }
                        ui.separator();
                        if ui.button(t("menu.exit")).clicked() {
                            ui.close();
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });

                    ui.menu_button(t("menu.playback"), |ui| {
                        ui.label(t("menu.order"));
                        for ord in PlaybackOrder::ALL {
                            if ui
                                .radio_value(&mut app.playback.order, ord, playback_order_label(ord))
                                .clicked()
                            {
                                app.rebuild_shuffle_deck();
                                app.queue_next_track();
                            }
                        }
                        ui.separator();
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
                        ui.label(t("menu.replay_gain"));
                        for (mode, label) in [
                            (ReplayGainMode::Off, t("common.none")),
                            (ReplayGainMode::Track, t("prefs.playback.rg_track")),
                            (ReplayGainMode::Album, t("prefs.playback.rg_album")),
                        ] {
                            ui.radio_value(&mut app.playback.replay_gain_mode, mode, label);
                        }
                    });

                    ui.menu_button(t("menu.view"), |ui| {
                        ui.set_min_width(220.0);
                        ui.checkbox(&mut app.layout_editing_mode, t("menu.layout_editing_mode"));
                        ui.menu_button(t("menu.panels"), |ui| {
                            let pane_total = pane_count_in_tree(&app.tree);
                            let mut draw_panel_toggle = |ui: &mut egui::Ui, kind: PaneKind| {
                                let mut enabled = app.has_pane(kind);
                                let can_toggle = !(enabled && pane_total <= 1);
                                if ui
                                    .add_enabled(
                                        can_toggle,
                                        egui::Checkbox::new(&mut enabled, kind.label()),
                                    )
                                    .changed()
                                {
                                    app.toggle_pane_kind(kind);
                                }
                            };
                            for kind in PaneKind::AUXILIARY {
                                draw_panel_toggle(ui, kind);
                            }
                            ui.separator();
                            for kind in PaneKind::PRIMARY {
                                draw_panel_toggle(ui, kind);
                            }
                        });
                        ui.menu_button(t("menu.layout_presets"), |ui| {
                            for preset in LayoutPresetKind::ALL {
                                if ui.button(preset.label()).clicked() {
                                    app.tree = preset.build_tree();
                                    ui.close();
                                }
                            }
                        });
                        if shortcut_menu_button(
                            ui,
                            app,
                            ShortcutAction::JumpToPlaying,
                            "menu.jump_to_playing",
                        )
                        .clicked()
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
                        if ui.button(t("menu.reset_default_layout")).clicked() {
                            app.tree = LayoutPresetKind::DefaultSplit.build_tree();
                            ui.close();
                        }
                        ui.separator();
                        if shortcut_menu_button(
                            ui,
                            app,
                            ShortcutAction::CommandPalette,
                            "menu.command_palette",
                        )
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
                    });
                });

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
