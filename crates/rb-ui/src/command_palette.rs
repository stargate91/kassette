use crate::RustbarApp;
use crate::icons::{IconKind, paint_icon};
use crate::modals::PrefTab;
use crate::panes::{
    PaneKind, default_layout_tree, preset_compact_tree, preset_cover_grid_tree,
    preset_facets_lyrics_tree,
};
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{Color32, Key, RichText, Sense, Stroke, Vec2};
use rb_audio::{AudioCommand, OutputMode};
use rb_core::{PlaybackOrder, PlaybackState, TrackId};

#[derive(Default)]
pub(crate) struct CommandPaletteState {
    pub(crate) open: bool,
    pub(crate) query: String,
    pub(crate) selected_idx: usize,
    pub(crate) just_opened: bool,
}

impl CommandPaletteState {
    pub(crate) fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.query.clear();
            self.selected_idx = 0;
            self.just_opened = true;
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum LayoutPresetKind {
    DefaultSplit,
    ModernCoverGrid,
    FacetsLyrics,
    Compact,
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
            let lbl = item.label.to_ascii_lowercase();
            let cat = item.category.to_ascii_lowercase();
            let hint = item.hint.to_ascii_lowercase();
            let hay = format!("{cat} {lbl} {hint}");
            if !terms.iter().all(|t| hay.contains(t)) {
                return None;
            }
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
    let mut items = vec![
        PaletteItem {
            category: "Action",
            label: "Play / Pause".into(),
            hint: "Space".into(),
            action: PaletteAction::PlayPause,
        },
        PaletteItem {
            category: "Action",
            label: "Next Track".into(),
            hint: "Ctrl+Right".into(),
            action: PaletteAction::NextTrack,
        },
        PaletteItem {
            category: "Action",
            label: "Previous Track".into(),
            hint: "Ctrl+Left".into(),
            action: PaletteAction::PrevTrack,
        },
        PaletteItem {
            category: "Action",
            label: "Stop Playback".into(),
            hint: "Ctrl+Shift+S".into(),
            action: PaletteAction::StopPlayback,
        },
        PaletteItem {
            category: "Action",
            label: if app.stop_after_current {
                "Disable Stop After Current"
            } else {
                "Enable Stop After Current"
            }
            .into(),
            hint: "Ctrl+Q".into(),
            action: PaletteAction::ToggleStopAfterCurrent,
        },
        PaletteItem {
            category: "Action",
            label: "Toggle Mute".into(),
            hint: "M".into(),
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
            hint: "Ctrl+N".into(),
            action: PaletteAction::NewPlaylist,
        },
        PaletteItem {
            category: "Action",
            label: "Rescan Media Library".into(),
            hint: "Library".into(),
            action: PaletteAction::RescanLibrary,
        },
        PaletteItem {
            category: "DSP",
            label: if app.eq_config.enabled {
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
            label: if app.crossfeed.enabled {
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
            label: if app.limiter_enabled {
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
            label: if app.skip_silence.enabled {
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
        PaletteItem {
            category: "Layout",
            label: "Layout Preset: Default Split".into(),
            hint: "View".into(),
            action: PaletteAction::ApplyLayoutPreset(LayoutPresetKind::DefaultSplit),
        },
        PaletteItem {
            category: "Layout",
            label: "Layout Preset: Modern Cover Grid".into(),
            hint: "View".into(),
            action: PaletteAction::ApplyLayoutPreset(LayoutPresetKind::ModernCoverGrid),
        },
        PaletteItem {
            category: "Layout",
            label: "Layout Preset: Facets + Lyrics".into(),
            hint: "View".into(),
            action: PaletteAction::ApplyLayoutPreset(LayoutPresetKind::FacetsLyrics),
        },
        PaletteItem {
            category: "Layout",
            label: "Layout Preset: Compact Player".into(),
            hint: "View".into(),
            action: PaletteAction::ApplyLayoutPreset(LayoutPresetKind::Compact),
        },
    ];

    for ord in PlaybackOrder::ALL {
        items.push(PaletteItem {
            category: "Order",
            label: format!("Playback Order: {}", ord.label()),
            hint: "Playback".into(),
            action: PaletteAction::SetPlaybackOrder(ord),
        });
    }

    for (kind, name) in [
        (PaneKind::AlbumGrid, "Album Grid (Covers)"),
        (PaneKind::AlbumList, "Album List"),
        (PaneKind::PlaylistView, "Playlist"),
        (PaneKind::Queue, "Playback Queue"),
        (PaneKind::Facets, "Facets Browser"),
        (PaneKind::Lyrics, "Lyrics"),
        (PaneKind::Spectrum, "Spectrum"),
        (PaneKind::VuMeter, "Meters & Scope"),
        (PaneKind::Artwork, "Artwork"),
        (PaneKind::TrackProperties, "Properties"),
        (PaneKind::Console, "Console"),
        (PaneKind::RadioBrowser, "Radio Browser"),
        (PaneKind::Insights, "Listening Insights"),
    ] {
        items.push(PaletteItem {
            category: "Pane",
            label: format!("Focus / Open Pane: {name}"),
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
        for card in app.cached_album_cards.iter() {
            if card.album.to_ascii_lowercase().contains(&q)
                || card.artist.to_ascii_lowercase().contains(&q)
            {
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
        for t in &app.tracks {
            let title = rb_titlefmt::resolve_field("title", t).text;
            let artist = rb_titlefmt::resolve_field("artist", t).text;
            if title.to_ascii_lowercase().contains(&q)
                || artist.to_ascii_lowercase().contains(&q)
            {
                items.push(PaletteItem {
                    category: "Track",
                    label: if artist.is_empty() {
                        title
                    } else {
                        format!("{artist} — {title}")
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

    let candidates = build_palette_candidates(app, &app.command_palette.query);
    let results = filter_palette_items(candidates, &app.command_palette.query, 24);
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

    let mut open = app.command_palette.open;
    egui::Window::new("Command Palette")
        .id(egui::Id::unique("kassette_command_palette"))
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_TOP, Vec2::new(0.0, 72.0))
        .fixed_size(Vec2::new(540.0, 360.0))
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
                let resp = ui.add_sized(
                    [ui.available_width() - 40.0, 26.0],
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
                .max_height(300.0)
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
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(format!("[{}]", item.category))
                                            .monospace()
                                            .small()
                                            .color(tokens.accent),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&item.label).color(tokens.text_primary),
                                        )
                                        .truncate(),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.label(
                                                RichText::new(&item.hint)
                                                    .small()
                                                    .monospace()
                                                    .color(tokens.text_muted),
                                            );
                                        },
                                    );
                                });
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
        PaletteAction::PlayPause => match app.audio.metrics.state() {
            PlaybackState::Playing => app.audio.send(AudioCommand::Pause),
            PlaybackState::Paused => app.audio.send(AudioCommand::Resume),
            PlaybackState::Stopped => {
                let row = app.primary_row.unwrap_or(0);
                app.play_visible_row(row);
            }
        },
        PaletteAction::NextTrack => app.play_next(),
        PaletteAction::PrevTrack => app.play_prev(),
        PaletteAction::StopPlayback => {
            app.stop_after_current = false;
            app.playing_track_id = None;
            app.playing_row_idx = None;
            app.audio.send(AudioCommand::Stop);
        }
        PaletteAction::ToggleStopAfterCurrent => {
            app.stop_after_current = !app.stop_after_current;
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
            app.playback_order = ord;
            app.rebuild_shuffle_deck();
            app.queue_next_track();
        }
        PaletteAction::SetOutputMode(mode) => {
            app.output_mode = mode;
            app.audio.send(AudioCommand::SetOutputConfig {
                device: app.output_device.clone(),
                mode,
            });
        }
        PaletteAction::ToggleEq => {
            app.eq_config.enabled = !app.eq_config.enabled;
            app.audio.send(AudioCommand::SetEq(app.eq_config.clone()));
        }
        PaletteAction::ToggleCrossfeed => {
            app.crossfeed.enabled = !app.crossfeed.enabled;
            app.audio
                .send(AudioCommand::SetCrossfeed(app.crossfeed.clone()));
        }
        PaletteAction::ToggleLimiter => {
            app.limiter_enabled = !app.limiter_enabled;
            app.audio.send(AudioCommand::SetLimiter(app.limiter_enabled));
        }
        PaletteAction::ToggleSkipSilence => {
            app.skip_silence.enabled = !app.skip_silence.enabled;
            app.audio
                .send(AudioCommand::SetSkipSilence(app.skip_silence.clone()));
        }
        PaletteAction::ApplyLayoutPreset(kind) => {
            app.tree = match kind {
                LayoutPresetKind::DefaultSplit => default_layout_tree(),
                LayoutPresetKind::ModernCoverGrid => preset_cover_grid_tree(),
                LayoutPresetKind::FacetsLyrics => preset_facets_lyrics_tree(),
                LayoutPresetKind::Compact => preset_compact_tree(),
            };
        }
        PaletteAction::FocusPane(kind) => app.focus_or_open_pane(kind),
        PaletteAction::OpenPrefs(tab) => {
            app.prefs_state.tab = tab;
            app.prefs_state.open = true;
        }
        PaletteAction::SwitchPlaylist(idx) => {
            if idx < app.playlists.len() {
                app.active_playlist_idx = idx;
                app.selected_rows.clear();
                app.primary_row = None;
                app.rebuild_visible_rows();
            }
        }
        PaletteAction::FilterAlbum { artist, album } => {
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
