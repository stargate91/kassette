mod model;

pub(crate) use model::CommandPaletteState;

use crate::KassetteApp;
use crate::i18n::t;
use crate::icons::{IconKind, paint_icon};
use crate::panes::PaneKind;
use crate::actions::execute_shortcut_action;
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
use eframe::egui;
use egui::{Color32, Key, RichText, Sense, Stroke, Vec2};
use model::{PaletteAction, PaletteQueryInput, build_palette_candidates, filter_palette_items};

pub(crate) fn show_command_palette(
    app: &mut KassetteApp,
    ctx: &egui::Context,
    tokens: &ThemeTokens,
) {
    let pal_id = egui::Id::unique("kassette_command_palette");
    let pal_layer = egui::LayerId::new(egui::Order::Middle, pal_id);
    if !app.modals.command_palette.open {
        crate::modals::mark_window_open_state(ctx, pal_layer, false);
        return;
    }

    let close_pressed = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
    if close_pressed {
        app.modals.command_palette.open = false;
        crate::modals::mark_window_open_state(ctx, pal_layer, false);
        return;
    }
    crate::modals::mark_window_open_state(ctx, pal_layer, true);

    let (up_pressed, down_pressed, enter_pressed) = ctx.input(|i| {
        (
            i.key_pressed(Key::ArrowUp),
            i.key_pressed(Key::ArrowDown),
            i.key_pressed(Key::Enter),
        )
    });

    if app.modals.command_palette.cached_query.as_deref()
        != Some(app.modals.command_palette.query.as_str())
    {
        app.ensure_album_cards();
        let candidates = build_palette_candidates(
            &PaletteQueryInput {
                shortcuts: &app.shortcuts,
                stop_after_current: app.playback.stop_after_current,
                group_by_album: app.playlist.group_by_album,
                audio_cfg: &app.audio_cfg,
                playlists: &app.playlist.playlists,
                album_cards: &app.views.album_cards.data,
                tracks: &app.catalog.tracks,
            },
            &app.modals.command_palette.query,
        );
        let filtered = filter_palette_items(candidates, &app.modals.command_palette.query, 24);
        app.modals.command_palette.cached_results = std::sync::Arc::new(filtered);
        app.modals.command_palette.cached_query = Some(app.modals.command_palette.query.clone());
    }
    let results = std::sync::Arc::clone(&app.modals.command_palette.cached_results);
    if results.is_empty() {
        app.modals.command_palette.selected_idx = 0;
    } else if app.modals.command_palette.selected_idx >= results.len() {
        app.modals.command_palette.selected_idx = results.len() - 1;
    }

    if up_pressed && !results.is_empty() {
        app.modals.command_palette.selected_idx =
            app.modals.command_palette.selected_idx.saturating_sub(1);
    }
    if down_pressed && !results.is_empty() {
        app.modals.command_palette.selected_idx =
            (app.modals.command_palette.selected_idx + 1).min(results.len() - 1);
    }

    let mut chosen: Option<PaletteAction> = None;
    if enter_pressed
        && let Some(item) = results.get(app.modals.command_palette.selected_idx)
    {
        chosen = Some(item.action.clone());
    }

    let screen = ctx.content_rect();
    let win_w = 540.0_f32.min((screen.width() - 24.0).max(260.0));
    let top_y = if screen.height() < 460.0 { 24.0 } else { 72.0 };
    let win_h = 360.0_f32.min((screen.height() - top_y - 16.0).max(180.0));

    let mut open = app.modals.command_palette.open;
    egui::Window::new(t("palette.window_title"))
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
                    egui::TextEdit::singleline(&mut app.modals.command_palette.query)
                        .hint_text(t("palette.search_hint")),
                );
                if app.modals.command_palette.just_opened {
                    resp.request_focus();
                    app.modals.command_palette.just_opened = false;
                }
                if resp.changed() {
                    app.modals.command_palette.selected_idx = 0;
                }
                ui.label(
                    RichText::new(t("palette.esc"))
                        .small()
                        .monospace()
                        .color(tokens.text_muted),
                );
            });
            ui.separator();

            egui::ScrollArea::vertical()
                .max_height((win_h - 58.0).max(100.0))
                .auto_shrink([false, false])
                .show_kassette(ui, |ui| {
                    if results.is_empty() {
                        ui.label(RichText::new(t("palette.empty")).color(tokens.text_muted));
                        return;
                    }
                    for (idx, item) in results.iter().enumerate() {
                        let selected = idx == app.modals.command_palette.selected_idx;
                        let resp = draw_palette_row(ui, tokens, item, selected);
                        if selected && (up_pressed || down_pressed) {
                            resp.scroll_to_me(Some(egui::Align::Center));
                        }
                        if resp.hovered() {
                            app.modals.command_palette.selected_idx = idx;
                        }
                        if resp.clicked() {
                            chosen = Some(item.action.clone());
                        }
                    }
                });
        });

    if !open {
        app.modals.command_palette.open = false;
        crate::modals::mark_window_open_state(ctx, pal_layer, false);
    }

    if let Some(act) = chosen {
        app.modals.command_palette.open = false;
        crate::modals::mark_window_open_state(ctx, pal_layer, false);
        execute_palette_action(app, act);
    }
}

fn execute_palette_action(app: &mut KassetteApp, act: PaletteAction) {
    match act {
        PaletteAction::Shortcut(shortcut) => execute_shortcut_action(app, shortcut),
        PaletteAction::ToggleGroupAlbums => {
            app.playlist.group_by_album = !app.playlist.group_by_album;
            app.rebuild_display_rows();
        }
        PaletteAction::RescanLibrary => app.trigger_rescan(Vec::new()),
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
        PaletteAction::ApplyLayoutPreset(kind) => {
            app.tree = kind.build_tree();
        }
        PaletteAction::FocusPane(kind) => app.focus_or_open_pane(kind),
        PaletteAction::OpenPrefs(tab) => {
            app.modals.prefs.tab = tab;
            app.modals.prefs.open = true;
        }
        PaletteAction::SwitchPlaylist(idx) => {
            if idx < app.playlist.playlists.len() {
                app.playlist.active_idx = idx;
                app.clear_library_browse_filters();
                app.clear_playlist_selection();
                app.rebuild_visible_rows();
            }
        }
        PaletteAction::FilterAlbum { artist, album } => {
            app.clear_library_browse_filters();
            app.playlist.album_filter = Some((artist, Some(album)));
            app.rebuild_visible_rows();
            app.focus_or_open_pane(PaneKind::PlaylistView);
        }
        PaletteAction::PlayTrack(tid) => {
            app.play_track_id(tid, None, true);
        }
    }
}

fn draw_palette_row(
    ui: &mut egui::Ui,
    tokens: &ThemeTokens,
    item: &model::PaletteItem,
    selected: bool,
) -> egui::Response {
    let bg = if selected {
        tokens.accent_soft
    } else {
        Color32::TRANSPARENT
    };
    let row_inner_h = (ui.text_style_height(&egui::TextStyle::Body) + 2.0).max(20.0);
    let frame_resp = egui::Frame::NONE
        .fill(bg)
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(8, 5))
        .show(ui, |ui| {
            let row_w = ui.available_width().max(80.0);
            ui.allocate_ui_with_layout(
                Vec2::new(row_w, row_inner_h),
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
                    let left_w = ui.available_width().max(40.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(left_w, row_inner_h),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.label(
                                RichText::new(format!("[{}]", item.category.label()))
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
                        },
                    );
                },
            );
        });
    frame_resp.response.interact(Sense::click())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcuts::ShortcutAction;
    use crate::theme::ThemeConfig;
    use model::{PaletteCategory, PaletteItem};

    #[test]
    fn palette_rows_keep_compact_single_line_height() {
        let ctx = egui::Context::default();
        let tokens = ThemeTokens::from_config(&ThemeConfig::default(), None);
        let item = PaletteItem {
            category: PaletteCategory::Action,
            label: "Play / Pause".into(),
            hint: "Space".into(),
            action: PaletteAction::Shortcut(ShortcutAction::PlayPause),
        };
        let mut row_heights = Vec::new();
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(1280.0, 720.0),
                )),
                ..Default::default()
            },
            |ui| {
                egui::Window::new("palette_test")
                    .fixed_size(Vec2::new(540.0, 360.0))
                    .show(ui.ctx(), |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(302.0)
                            .auto_shrink([false, false])
                            .show_kassette(ui, |ui| {
                                for idx in 0..5 {
                                    let resp = draw_palette_row(ui, &tokens, &item, idx == 0);
                                    row_heights.push(resp.rect.height());
                                }
                            });
                    });
            },
        );
        out.textures_delta.clear();
        assert_eq!(row_heights.len(), 5);
        for h in &row_heights {
            assert!(
                *h <= 36.0,
                "palette row stretched vertically instead of staying compact: {row_heights:?}"
            );
        }
    }
}

