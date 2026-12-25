use crate::KassetteApp;
use crate::file_dialogs::{FileDialogTarget, spawn_export_playlist, spawn_pick_files};
use crate::mini_deck::toggle_mini_mode;
use crate::panes::{LayoutPresetKind, PaneKind, pane_count_in_tree};
use crate::shortcuts::{ShortcutAction, ShortcutCombo};
use crate::theme::ThemeTokens;
use crate::window_chrome::{draw_brand_badge, draw_titlebar_drag_strip, draw_window_controls};
use eframe::egui;
use rb_core::{PlaybackOrder, PlaybackState, ReplayGainMode, Track};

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
                    ui.menu_button("File", |ui| {
                        if ui.button("Open Audio Files...").clicked() {
                            ui.close();
                            spawn_pick_files(
                                FileDialogTarget::ImportAudioFiles,
                                None,
                                app.bg_tx.clone(),
                            );
                        }
                        if ui.button("Open URL...").clicked() {
                            ui.close();
                            app.modals.open_location.open = true;
                        }
                        if ui.button("Rescan Library").clicked() {
                            ui.close();
                            app.trigger_rescan(Vec::new());
                        }
                        ui.separator();
                        if ui.button("New Playlist").clicked() {
                            ui.close();
                            app.create_manual_playlist();
                        }
                        if ui.button("New Autoplaylist...").clicked() {
                            ui.close();
                            app.modals.autoplaylist.editing_playlist_idx = None;
                            app.modals.autoplaylist.name.clear();
                            app.modals.autoplaylist.query.clear();
                            app.modals.autoplaylist.open = true;
                        }
                        if ui.button("Import Playlist (M3U/PLS)...").clicked() {
                            ui.close();
                            spawn_pick_files(
                                FileDialogTarget::ImportAudioFiles,
                                Some(("Playlists", &["m3u8", "m3u", "pls"])),
                                app.bg_tx.clone(),
                            );
                        }
                        if ui.button("Export Active Playlist...").clicked() {
                            ui.close();
                            let raw_name = app
                                .playlist
                                .active_playlist()
                                .map(|p| p.name.clone())
                                .unwrap_or_else(|| "playlist".into());
                            let visible: Vec<Track> = app
                                .playlist
                                .visible_track_ids
                                .iter()
                                .filter_map(|tid| app.get_track(*tid).cloned())
                                .collect();
                            spawn_export_playlist(raw_name, visible, app.bg_tx.clone());
                        }
                        ui.separator();
                        let has_sel = !app.selected_track_ids().is_empty();
                        let props_hint = app
                            .shortcuts
                            .get(&ShortcutAction::EditTags)
                            .map(ShortcutCombo::display)
                            .unwrap_or_else(|| "Alt+Enter".into());
                        if ui
                            .add_enabled(
                                has_sel,
                                egui::Button::new(format!("Properties ({props_hint})...")),
                            )
                            .clicked()
                        {
                            ui.close();
                            app.open_properties_modal(None);
                        }
                        if ui.button("Preferences...").clicked() {
                            ui.close();
                            app.modals.prefs.open = true;
                        }
                    });

                    ui.menu_button("Playback", |ui| {
                        ui.label("Order:");
                        for ord in PlaybackOrder::ALL {
                            if ui.radio_value(&mut app.playback.order, ord, ord.label()).clicked() {
                                app.rebuild_shuffle_deck();
                                app.queue_next_track();
                            }
                        }
                        ui.separator();
                        if ui
                            .checkbox(&mut app.playback.stop_after_current, "Stop After Current")
                            .changed()
                        {
                            app.queue_next_track();
                        }
                        if ui
                            .checkbox(&mut app.playback.follows_cursor, "Playback Follows Cursor")
                            .changed()
                        {
                            app.queue_next_track();
                        }
                        ui.checkbox(
                            &mut app.playback.cursor_follows_playback,
                            "Cursor Follows Playback",
                        )
                        .on_hover_text(
                            "Automatically scroll the playlist when the playing track moves out of view",
                        );
                        if ui
                            .add_enabled(
                                !app.playback.queue.is_empty(),
                                egui::Button::new(format!(
                                    "Flush Playback Queue ({})",
                                    app.playback.queue.len()
                                )),
                            )
                            .clicked()
                        {
                            app.flush_queue();
                            ui.close();
                        }
                        ui.separator();
                        ui.label("ReplayGain:");
                        for (mode, label) in [
                            (ReplayGainMode::Off, "None"),
                            (ReplayGainMode::Track, "Track"),
                            (ReplayGainMode::Album, "Album"),
                        ] {
                            ui.radio_value(&mut app.playback.replay_gain_mode, mode, label);
                        }
                    });

                    ui.menu_button("View", |ui| {
                        ui.checkbox(&mut app.layout_editing_mode, "Layout Editing Mode");
                        ui.menu_button("Panels", |ui| {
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
                        ui.menu_button("Layout Presets", |ui| {
                            for preset in LayoutPresetKind::ALL {
                                if ui.button(preset.label()).clicked() {
                                    app.tree = preset.build_tree();
                                    ui.close();
                                }
                            }
                        });
                        let jump_hint = app
                            .shortcuts
                            .get(&ShortcutAction::JumpToPlaying)
                            .map(ShortcutCombo::display)
                            .unwrap_or_default();
                        let jump_lbl = if jump_hint.is_empty() {
                            "Jump to Playing Track".to_string()
                        } else {
                            format!("Jump to Playing Track ({jump_hint})")
                        };
                        if ui.button(jump_lbl).clicked() {
                            if let Some(row) = app.playback.playing_row_idx {
                                app.select_single_row(row);
                                app.playlist.scroll_to_row = Some((row, Some(egui::Align::Center)));
                            }
                            ui.close();
                        }
                        if ui.button("Mini-Deck Mode").clicked() {
                            toggle_mini_mode(app, ctx);
                            ui.close();
                        }
                        if ui.button("Hide to System Tray").clicked() {
                            app.window_hidden = true;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                            ui.close();
                        }
                        if ui.button("Reset Default Layout").clicked() {
                            app.tree = LayoutPresetKind::DefaultSplit.build_tree();
                            ui.close();
                        }
                        ui.separator();
                        let pal_hint = app
                            .shortcuts
                            .get(&ShortcutAction::CommandPalette)
                            .map(ShortcutCombo::display)
                            .unwrap_or_default();
                        let pal_lbl = if pal_hint.is_empty() {
                            "Command Palette".to_string()
                        } else {
                            format!("Command Palette ({pal_hint})")
                        };
                        if ui.button(pal_lbl).clicked() {
                            app.modals.command_palette.toggle();
                            ui.close();
                        }
                        if ui.button("ABX Blind Comparator...").clicked() {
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
                        .small_button("Mini")
                        .on_hover_text("Switch to Kassette Mini-Deck Mode")
                        .clicked()
                    {
                        toggle_mini_mode(app, ctx);
                    }
                    if app.scanning {
                        ui.separator();
                        ui.label("Scanning...");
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
