use crate::RustbarApp;
use crate::mini_deck::toggle_mini_mode;
use crate::modals::PrefTab;
use crate::panes::{
    PaneKind, default_layout_tree, preset_compact_tree, preset_cover_grid_tree,
    preset_facets_lyrics_tree,
};
use crate::theme::ThemeTokens;
use crate::window_chrome::{draw_brand_badge, draw_titlebar_drag_strip, draw_window_controls};
use eframe::egui;
use egui::RichText;
use rb_core::{PlaybackOrder, PlaybackState, ReplayGainMode, Track};
use tracing::warn;

pub(crate) fn draw_custom_titlebar(
    app: &mut RustbarApp,
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    tokens: &ThemeTokens,
) {
    let accent = tokens.accent;
    let titlebar_bg = tokens.bg_header;

    egui::Panel::top("custom_titlebar")
        .frame(
            egui::Frame::new()
                .fill(titlebar_bg)
                .stroke(egui::Stroke::new(1.0, tokens.border_subtle))
                .inner_margin(egui::Margin::symmetric(8, 4)),
        )
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                draw_brand_badge(ui, accent);
                ui.strong("Kassette");
                ui.add_space(4.0);

                // Draw menu buttons inside a compact horizontal scope without MenuBar::ui(),
                // which otherwise steals full remaining width in egui 0.38 and pushes
                // right-aligned window controls + drag strip off-screen.
                ui.horizontal(|ui| {
                    ui.visuals_mut().button_frame = false;
                    ui.menu_button("File", |ui| {
                        if ui.button("Open Audio Files...").clicked() {
                            ui.close();
                            if let Some(files) = rfd::FileDialog::new().pick_files() {
                                app.import_files(files);
                            }
                        }
                        if ui.button("Open Location (Radio / URL)...").clicked() {
                            ui.close();
                            app.open_location_dlg.open = true;
                        }
                        if ui.button("Add Music Folder...").clicked() {
                            ui.close();
                            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                                app.trigger_rescan(vec![folder]);
                            }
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
                            app.autoplaylist_dlg.editing_playlist_idx = None;
                            app.autoplaylist_dlg.name.clear();
                            app.autoplaylist_dlg.query.clear();
                            app.autoplaylist_dlg.open = true;
                        }
                        if ui.button("Import Playlist (M3U/PLS)...").clicked() {
                            ui.close();
                            if let Some(files) = rfd::FileDialog::new()
                                .add_filter("Playlists", &["m3u8", "m3u", "pls"])
                                .pick_files()
                            {
                                app.import_files(files);
                            }
                        }
                        if ui.button("Export Active Playlist...").clicked() {
                            ui.close();
                            let default_name = app
                                .playlists
                                .get(app.active_playlist_idx)
                                .map(|p| format!("{}.m3u8", p.name))
                                .unwrap_or_else(|| "playlist.m3u8".into());
                            if let Some(dest) = rfd::FileDialog::new()
                                .set_file_name(&default_name)
                                .add_filter("M3U8 Playlist", &["m3u8"])
                                .add_filter("PLS Playlist", &["pls"])
                                .save_file()
                            {
                                let visible: Vec<Track> = app
                                    .visible_track_ids
                                    .iter()
                                    .filter_map(|tid| app.get_track(*tid).cloned())
                                    .collect();
                                let is_pls = dest
                                    .extension()
                                    .and_then(|e| e.to_str())
                                    .is_some_and(|e| e.eq_ignore_ascii_case("pls"));
                                let res = if is_pls {
                                    rb_library::m3u::export_pls(&dest, &visible)
                                } else {
                                    rb_library::m3u::export_m3u8(&dest, &visible)
                                };
                                match res {
                                    Ok(()) => app.log(format!("Saved playlist to {}", dest.display())),
                                    Err(e) => {
                                        warn!("Failed to export playlist: {e}");
                                        app.log(format!("Playlist export error: {e}"));
                                    }
                                }
                            }
                        }
                        ui.separator();
                        if ui.button("Preferences...").clicked() {
                            ui.close();
                            app.prefs_state.open = true;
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
                        ui.menu_button("Add Pane", |ui| {
                            for (kind, label) in [
                                (PaneKind::AlbumGrid, "Album Grid (Covers)"),
                                (PaneKind::Queue, "Playback Queue"),
                                (PaneKind::Facets, "Facets Browser"),
                                (PaneKind::Lyrics, "Lyrics"),
                                (PaneKind::VuMeter, "Meters & Scope"),
                                (PaneKind::AlbumList, "Album List"),
                                (PaneKind::PlaylistView, "Playlist"),
                                (PaneKind::TrackProperties, "Properties"),
                                (PaneKind::Artwork, "Artwork"),
                                (PaneKind::Spectrum, "Spectrum"),
                                (PaneKind::Console, "Console"),
                                (PaneKind::RadioBrowser, "Radio Browser"),
                                (PaneKind::Insights, "Listening Insights"),
                            ] {
                                if ui.button(label).clicked() {
                                    app.add_pane_to_tree(kind);
                                    ui.close();
                                }
                            }
                        });
                        ui.menu_button("Layout Presets", |ui| {
                            if ui.button("Default Split").clicked() {
                                app.tree = default_layout_tree();
                                ui.close();
                            }
                            if ui.button("Modern Cover Grid").clicked() {
                                app.tree = preset_cover_grid_tree();
                                ui.close();
                            }
                            if ui.button("Facets + Lyrics Power Layout").clicked() {
                                app.tree = preset_facets_lyrics_tree();
                                ui.close();
                            }
                            if ui.button("Compact Player").clicked() {
                                app.tree = preset_compact_tree();
                                ui.close();
                            }
                        });
                        if ui.button("Jump to Playing Track (Ctrl+J)").clicked() {
                            if let Some(row) = app.playback.playing_row_idx {
                                app.primary_row = Some(row);
                                app.selected_rows.clear();
                                app.selected_rows.insert(row);
                                app.scroll_to_row = Some(row);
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
                            app.tree = default_layout_tree();
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Command Palette (Ctrl+K)").clicked() {
                            app.command_palette.toggle();
                            ui.close();
                        }
                        if ui.button("ABX Blind Comparator...").clicked() {
                            let sel = app.selected_tracks();
                            if sel.len() >= 2 {
                                app.abx_state
                                    .open_with_tracks(sel[0].clone(), sel[1].clone());
                            } else {
                                app.abx_state.open = true;
                            }
                            ui.close();
                        }
                        if ui.button("Equalizer / Preferences...").clicked() {
                            app.prefs_state.tab = PrefTab::Equalizer;
                            app.prefs_state.open = true;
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
                    ui.separator();
                    if app.scanning {
                        ui.label("Scanning...");
                        ui.spinner();
                    } else {
                        ui.label(
                            RichText::new(format!("{} tracks", app.tracks.len()))
                                .small()
                                .weak(),
                        );
                    }
                    let title_str = if app.audio.metrics.state() == PlaybackState::Stopped {
                        ""
                    } else {
                        app.current_window_title.as_str()
                    };
                    draw_titlebar_drag_strip(ui, title_str);
                });
            });
        });
}
