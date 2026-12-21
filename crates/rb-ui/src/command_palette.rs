use crate::RustbarApp;
use crate::icons::{IconKind, paint_icon};
use crate::modals::PrefTab;
use crate::panes::{LayoutPresetKind, PaneKind};
use crate::shortcuts::{ShortcutAction, ShortcutCombo};
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{Color32, Key, RichText, Sense, Stroke, Vec2};
use rb_audio::OutputMode;
use rb_core::{PlaybackOrder, TrackId};

#[derive(Default)]
pub(crate) struct CommandPaletteState {
    pub(crate) open: bool,
    pub(crate) query: String,
    pub(crate) selected_idx: usize,
    pub(crate) just_opened: bool,
    pub(crate) cached_query: Option<String>,
    pub(crate) cached_results: std::sync::Arc<Vec<PaletteItem>>,
}

impl CommandPaletteState {
    pub(crate) fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.query.clear();
            self.selected_idx = 0;
            self.just_opened = true;
            self.cached_query = None;
        }
    }
}

#[derive(Clone)]
pub(crate) enum PaletteAction {
    PlayPause,
    NextTrack,
    PrevTrack,
    StopPlayback,
    ToggleStopAfterCurrent,
    ToggleMute,
    ToggleGroupAlbums,
    RescanLibrary,
    NewPlaylist,
    SetPlaybackOrder(PlaybackOrder),
    SetOutputMode(OutputMode),
    ToggleEq,
    ToggleCrossfeed,
    ToggleLimiter,
    ToggleSkipSilence,
    EditTags,
    ApplyLayoutPreset(LayoutPresetKind),
    FocusPane(PaneKind),
    OpenPrefs(PrefTab),
    SwitchPlaylist(usize),
    FilterAlbum { artist: String, album: String },
    PlayTrack(TrackId),
}

#[derive(Clone)]
pub(crate) struct PaletteItem {
    pub(crate) category: &'static str,
    pub(crate) label: String,
    pub(crate) hint: String,
    pub(crate) action: PaletteAction,
}

fn contains_icase(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if needle_lower.is_ascii() && haystack.is_ascii() {
        let nb = needle_lower.as_bytes();
        return haystack
            .as_bytes()
            .windows(nb.len())
            .any(|w| w.eq_ignore_ascii_case(nb));
    }
    haystack.to_lowercase().contains(needle_lower)
}

pub(crate) fn filter_palette_items(
    items: Vec<PaletteItem>,
    query: &str,
    limit: usize,
) -> Vec<PaletteItem> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return items.into_iter().take(limit).collect();
    }
    let terms: Vec<&str> = q.split_whitespace().collect();
    let mut scored: Vec<(i32, PaletteItem)> = items
        .into_iter()
        .filter_map(|item| {
            let all_match = terms.iter().all(|t| {
                contains_icase(&item.label, t)
                    || contains_icase(item.category, t)
                    || contains_icase(&item.hint, t)
            });
            if !all_match {
                return None;
            }
            let lbl = item.label.to_ascii_lowercase();
            let mut score = 0_i32;
            if lbl.starts_with(&q) {
                score += 100;
            } else if lbl.contains(&q) {
                score += 60;
            }
            for term in &terms {
                if lbl.split_whitespace().any(|w| w.starts_with(term)) {
                    score += 20;
                }
            }
            if matches!(item.category, "Action" | "DSP" | "Playlist") {
                score += 10;
            }
            Some((score, item))
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.label.cmp(&b.1.label)));
    scored.into_iter().take(limit).map(|(_, it)| it).collect()
}

fn build_palette_candidates(app: &RustbarApp, query: &str) -> Vec<PaletteItem> {
    let hint_for = |act: ShortcutAction, fallback: &str| -> String {
        app.shortcuts
            .get(&act)
            .map(ShortcutCombo::display)
            .unwrap_or_else(|| fallback.to_string())
    };
    let mut items = vec![
        PaletteItem {
            category: "Action",
            label: "Play / Pause".into(),
            hint: hint_for(ShortcutAction::PlayPause, "Space"),
            action: PaletteAction::PlayPause,
        },
        PaletteItem {
            category: "Action",
            label: "Next Track".into(),
            hint: hint_for(ShortcutAction::NextTrack, "Ctrl+Right"),
            action: PaletteAction::NextTrack,
        },
        PaletteItem {
            category: "Action",
            label: "Previous Track".into(),
            hint: hint_for(ShortcutAction::PrevTrack, "Ctrl+Left"),
            action: PaletteAction::PrevTrack,
        },
        PaletteItem {
            category: "Action",
            label: "Stop Playback".into(),
            hint: hint_for(ShortcutAction::StopPlayback, "Ctrl+Shift+S"),
            action: PaletteAction::StopPlayback,
        },
        PaletteItem {
            category: "Action",
            label: if app.playback.stop_after_current {
                "Disable Stop After Current"
            } else {
                "Enable Stop After Current"
            }
            .into(),
            hint: hint_for(ShortcutAction::StopAfterCurrent, "Ctrl+Q"),
            action: PaletteAction::ToggleStopAfterCurrent,
        },
        PaletteItem {
            category: "Action",
            label: "Toggle Mute".into(),
            hint: hint_for(ShortcutAction::ToggleMute, "M"),
            action: PaletteAction::ToggleMute,
        },
        PaletteItem {
            category: "Action",
            label: if app.group_by_album {
                "Disable Group Albums in Playlist"
            } else {
                "Enable Group Albums in Playlist"
            }
            .into(),
            hint: "Playlist".into(),
            action: PaletteAction::ToggleGroupAlbums,
        },
        PaletteItem {
            category: "Action",
            label: "New Manual Playlist".into(),
            hint: hint_for(ShortcutAction::NewPlaylist, "Ctrl+N"),
            action: PaletteAction::NewPlaylist,
        },
        PaletteItem {
            category: "Action",
            label: "Properties / Edit Tags".into(),
            hint: hint_for(ShortcutAction::EditTags, "Alt+Enter"),
            action: PaletteAction::EditTags,
        },
        PaletteItem {
            category: "Action",
            label: "Rescan Media Library".into(),
            hint: "Library".into(),
            action: PaletteAction::RescanLibrary,
        },
        PaletteItem {
            category: "DSP",
            label: if app.audio_cfg.eq_config.enabled {
                "Disable 10-Band Equalizer"
            } else {
                "Enable 10-Band Equalizer"
            }
            .into(),
            hint: "DSP".into(),
            action: PaletteAction::ToggleEq,
        },
        PaletteItem {
            category: "DSP",
            label: if app.audio_cfg.crossfeed.enabled {
                "Disable BS2B Crossfeed"
            } else {
                "Enable BS2B Crossfeed"
            }
            .into(),
            hint: "DSP".into(),
            action: PaletteAction::ToggleCrossfeed,
        },
        PaletteItem {
            category: "DSP",
            label: if app.audio_cfg.limiter_enabled {
                "Disable Soft Peak Limiter"
            } else {
                "Enable Soft Peak Limiter"
            }
            .into(),
            hint: "DSP".into(),
            action: PaletteAction::ToggleLimiter,
        },
        PaletteItem {
            category: "DSP",
            label: if app.audio_cfg.skip_silence.enabled {
                "Disable Skip Silence"
            } else {
                "Enable Skip Silence"
            }
            .into(),
            hint: "DSP".into(),
            action: PaletteAction::ToggleSkipSilence,
        },
        PaletteItem {
            category: "Output",
            label: "Output Mode: Shared (Mixer)".into(),
            hint: "Audio".into(),
            action: PaletteAction::SetOutputMode(OutputMode::Shared),
        },
        PaletteItem {
            category: "Output",
            label: "Output Mode: WASAPI Exclusive (Bit-Perfect)".into(),
            hint: "Audio".into(),
            action: PaletteAction::SetOutputMode(OutputMode::WasapiExclusive),
        },
    ];

    for preset in LayoutPresetKind::ALL {
        items.push(PaletteItem {
            category: "Layout",
            label: format!("Layout Preset: {}", preset.label()),
            hint: "View".into(),
            action: PaletteAction::ApplyLayoutPreset(preset),
        });
    }

    for ord in PlaybackOrder::ALL {
        items.push(PaletteItem {
            category: "Order",
            label: format!("Playback Order: {}", ord.label()),
            hint: "Playback".into(),
            action: PaletteAction::SetPlaybackOrder(ord),
        });
    }

    for kind in PaneKind::ALL {
        items.push(PaletteItem {
            category: "Pane",
            label: format!("Focus / Open Pane: {}", kind.label()),
            hint: "View".into(),
            action: PaletteAction::FocusPane(kind),
        });
    }

    for (tab, name) in [
        (PrefTab::Playback, "Playback & Output"),
        (PrefTab::Equalizer, "Equalizer (DSP)"),
        (PrefTab::Columns, "Playlist Columns"),
        (PrefTab::Appearance, "Appearance"),
        (PrefTab::Shortcuts, "Shortcuts"),
        (PrefTab::Library, "Media Library"),
    ] {
        items.push(PaletteItem {
            category: "Prefs",
            label: format!("Preferences: {name}"),
            hint: "Settings".into(),
            action: PaletteAction::OpenPrefs(tab),
        });
    }

    for (idx, pl) in app.playlists.iter().enumerate() {
        items.push(PaletteItem {
            category: "Playlist",
            label: format!("Switch to Playlist: {}", pl.name),
            hint: format!("{} tracks", pl.tracks.len()),
            action: PaletteAction::SwitchPlaylist(idx),
        });
    }

    let q = query.trim().to_ascii_lowercase();
    if !q.is_empty() {
        let mut album_hits = 0usize;
        for card in app.catalog.cached_album_cards.iter() {
            if card.album_lower.contains(&q) || card.artist_lower.contains(&q) {
                items.push(PaletteItem {
                    category: "Album",
                    label: format!("{} — {}", card.artist, card.album),
                    hint: format!("{} tracks", card.track_ids.len()),
                    action: PaletteAction::FilterAlbum {
                        artist: card.artist.clone(),
                        album: card.album.clone(),
                    },
                });
                album_hits += 1;
                if album_hits >= 15 {
                    break;
                }
            }
        }
    }

    if q.len() >= 2 {
        let mut track_hits = 0usize;
        let mut title_buf = String::with_capacity(64);
        let mut artist_buf = String::with_capacity(64);
        for t in app.catalog.tracks.iter().filter(|t| t.in_library) {
            title_buf.clear();
            rb_titlefmt::resolve_field_into("title", t, &mut title_buf);
            artist_buf.clear();
            rb_titlefmt::resolve_field_into("artist", t, &mut artist_buf);
            if contains_icase(&title_buf, &q) || contains_icase(&artist_buf, &q) {
                items.push(PaletteItem {
                    category: "Track",
                    label: if artist_buf.is_empty() {
                        title_buf.clone()
                    } else {
                        format!("{artist_buf} — {title_buf}")
                    },
                    hint: t.audio.codec.clone(),
                    action: PaletteAction::PlayTrack(t.id),
                });
                track_hits += 1;
                if track_hits >= 15 {
                    break;
                }
            }
        }
    }

    items
}

pub(crate) fn show_command_palette(
    app: &mut RustbarApp,
    ctx: &egui::Context,
    tokens: &ThemeTokens,
) {
    if !app.command_palette.open {
        return;
    }

    let (close_pressed, up_pressed, down_pressed, enter_pressed) = ctx.input(|i| {
        (
            i.key_pressed(Key::Escape),
            i.key_pressed(Key::ArrowUp),
            i.key_pressed(Key::ArrowDown),
            i.key_pressed(Key::Enter),
        )
    });

    if close_pressed {
        app.command_palette.open = false;
        return;
    }

    if app.command_palette.cached_query.as_deref() != Some(app.command_palette.query.as_str()) {
        app.ensure_album_cards();
        let candidates = build_palette_candidates(app, &app.command_palette.query);
        let filtered = filter_palette_items(candidates, &app.command_palette.query, 24);
        app.command_palette.cached_results = std::sync::Arc::new(filtered);
        app.command_palette.cached_query = Some(app.command_palette.query.clone());
    }
    let results = std::sync::Arc::clone(&app.command_palette.cached_results);
    if results.is_empty() {
        app.command_palette.selected_idx = 0;
    } else if app.command_palette.selected_idx >= results.len() {
        app.command_palette.selected_idx = results.len() - 1;
    }

    if up_pressed && !results.is_empty() {
        app.command_palette.selected_idx = app.command_palette.selected_idx.saturating_sub(1);
    }
    if down_pressed && !results.is_empty() {
        app.command_palette.selected_idx =
            (app.command_palette.selected_idx + 1).min(results.len() - 1);
    }

    let mut chosen: Option<PaletteAction> = None;
    if enter_pressed
        && let Some(item) = results.get(app.command_palette.selected_idx)
    {
        chosen = Some(item.action.clone());
    }

    let screen = ctx.content_rect();
    let win_w = 540.0_f32.min((screen.width() - 24.0).max(260.0));
    let top_y = if screen.height() < 460.0 { 24.0 } else { 72.0 };
    let win_h = 360.0_f32.min((screen.height() - top_y - 16.0).max(180.0));

    let mut open = app.command_palette.open;
    egui::Window::new("Command Palette")
        .id(egui::Id::unique("kassette_command_palette"))
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_TOP, Vec2::new(0.0, top_y))
        .fixed_size(Vec2::new(win_w, win_h))
        .frame(
            egui::Frame::window(&ctx.style_of(ctx.theme()))
                .fill(tokens.bg_surface)
                .stroke(Stroke::new(1.5, tokens.accent.gamma_multiply(0.75)))
                .inner_margin(egui::Margin::same(10)),
        )
        .open(&mut open)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                let (ico_r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                paint_icon(ui.painter(), ico_r, IconKind::Search, tokens.accent);
                let esc_budget =
                    (ui.text_style_height(&egui::TextStyle::Small) * 3.2).max(38.0);
                let resp = ui.add_sized(
                    [(ui.available_width() - esc_budget).max(80.0), 26.0],
                    egui::TextEdit::singleline(&mut app.command_palette.query)
                        .hint_text("Type a command, DSP toggle, playlist, album, or track..."),
                );
                if app.command_palette.just_opened {
                    resp.request_focus();
                    app.command_palette.just_opened = false;
                }
                if resp.changed() {
                    app.command_palette.selected_idx = 0;
                }
                ui.label(RichText::new("Esc").small().monospace().color(tokens.text_muted));
            });
            ui.separator();

            egui::ScrollArea::vertical()
                .max_height((win_h - 58.0).max(100.0))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if results.is_empty() {
                        ui.label(
                            RichText::new("No matching commands, albums, or tracks.")
                                .color(tokens.text_muted),
                        );
                        return;
                    }
                    for (idx, item) in results.iter().enumerate() {
                        let selected = idx == app.command_palette.selected_idx;
                        let bg = if selected {
                            tokens.accent_soft
                        } else {
                            Color32::TRANSPARENT
                        };
                        let frame_resp = egui::Frame::NONE
                            .fill(bg)
                            .corner_radius(4.0)
                            .inner_margin(egui::Margin::symmetric(8, 5))
                            .show(ui, |ui| {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if !item.hint.is_empty() {
                                            ui.label(
                                                RichText::new(&item.hint)
                                                    .small()
                                                    .monospace()
                                                    .color(tokens.text_muted),
                                            );
                                        }
                                        ui.with_layout(
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                ui.label(
                                                    RichText::new(format!("[{}]", item.category))
                                                        .monospace()
                                                        .small()
                                                        .color(tokens.accent),
                                                );
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&item.label)
                                                            .color(tokens.text_primary),
                                                    )
                                                    .truncate(),
                                                );
                                            },
                                        );
                                    },
                                );
                            });
                        let resp = frame_resp.response.interact(Sense::click());
                        if selected && (up_pressed || down_pressed) {
                            resp.scroll_to_me(Some(egui::Align::Center));
                        }
                        if resp.hovered() {
                            app.command_palette.selected_idx = idx;
                        }
                        if resp.clicked() {
                            chosen = Some(item.action.clone());
                        }
                    }
                });
        });

    if !open {
        app.command_palette.open = false;
    }

    if let Some(act) = chosen {
        app.command_palette.open = false;
        execute_palette_action(app, act);
    }
}

fn execute_palette_action(app: &mut RustbarApp, act: PaletteAction) {
    match act {
        PaletteAction::PlayPause => app.toggle_play_pause(),
        PaletteAction::NextTrack => app.play_next(),
        PaletteAction::PrevTrack => app.play_prev(),
        PaletteAction::StopPlayback => app.stop_playback(),
        PaletteAction::ToggleStopAfterCurrent => {
            app.playback.stop_after_current = !app.playback.stop_after_current;
            app.queue_next_track();
        }
        PaletteAction::ToggleMute => app.toggle_mute(),
        PaletteAction::ToggleGroupAlbums => {
            app.group_by_album = !app.group_by_album;
            app.rebuild_display_rows();
        }
        PaletteAction::RescanLibrary => app.trigger_rescan(Vec::new()),
        PaletteAction::NewPlaylist => app.create_manual_playlist(),
        PaletteAction::SetPlaybackOrder(ord) => {
            app.playback.order = ord;
            app.rebuild_shuffle_deck();
            app.queue_next_track();
        }
        PaletteAction::SetOutputMode(mode) => {
            app.audio_cfg.set_output_mode(mode, &app.audio);
        }
        PaletteAction::ToggleEq => {
            app.audio_cfg.toggle_eq(&app.audio);
        }
        PaletteAction::ToggleCrossfeed => {
            app.audio_cfg.toggle_crossfeed(&app.audio);
        }
        PaletteAction::ToggleLimiter => {
            app.audio_cfg.toggle_limiter(&app.audio);
        }
        PaletteAction::ToggleSkipSilence => {
            app.audio_cfg.toggle_skip_silence(&app.audio);
        }
        PaletteAction::EditTags => app.open_properties_modal(None),
        PaletteAction::ApplyLayoutPreset(kind) => {
            app.tree = kind.build_tree();
        }
        PaletteAction::FocusPane(kind) => app.focus_or_open_pane(kind),
        PaletteAction::OpenPrefs(tab) => {
            app.prefs_state.tab = tab;
            app.prefs_state.open = true;
        }
        PaletteAction::SwitchPlaylist(idx) => {
            if idx < app.playlists.len() {
                app.active_playlist_idx = idx;
                app.clear_library_browse_filters();
                app.selected_rows.clear();
                app.primary_row = None;
                app.rebuild_visible_rows();
            }
        }
        PaletteAction::FilterAlbum { artist, album } => {
            app.clear_library_browse_filters();
            app.album_filter = Some((artist, Some(album)));
            app.rebuild_visible_rows();
            app.focus_or_open_pane(PaneKind::PlaylistView);
        }
        PaletteAction::PlayTrack(tid) => {
            app.play_track_id(tid, None, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_palette_ranks_prefix_matches_first() {
        let items = vec![
            PaletteItem {
                category: "Action",
                label: "Disable Equalizer".into(),
                hint: "DSP".into(),
                action: PaletteAction::ToggleEq,
            },
            PaletteItem {
                category: "DSP",
                label: "Equalizer Settings".into(),
                hint: "Settings".into(),
                action: PaletteAction::OpenPrefs(PrefTab::Equalizer),
            },
        ];
        let res = filter_palette_items(items, "equalizer", 10);
        assert_eq!(res.len(), 2);
        assert_eq!(res[0].label, "Equalizer Settings");
    }
}
