use crate::SondeApp;
use crate::shortcuts::ShortcutAction;
use eframe::egui::{self, Key};
use rb_core::PlaybackState;

pub(crate) fn handle_shortcuts(app: &mut SondeApp, ctx: &egui::Context) {
    if app.modals.prefs.capturing_shortcut.is_some() {
        return;
    }
    if ctx.egui_wants_keyboard_input() {
        return;
    }
    let any_focused = ctx.memory(|m| m.focused().is_some());
    let mut fired: Vec<ShortcutAction> = Vec::new();
    let mut move_delta: isize = 0;
    let mut move_shift = false;
    let mut reorder_delta: isize = 0;
    let mut clear_filter_or_sel = false;
    let mut seek_delta_ms: i64 = 0;
    let mut vol_delta: f32 = 0.0;

    let modal_or_popup_open = app.modals.any_window_open() || egui::Popup::is_any_open(ctx);
    let in_library_tree = app.active_pane == crate::library_views::ActivePane::Library
        && app.browser.pane_mode == crate::library_views::LibraryBrowserPaneMode::Tree;
    let tree_typing_eligible = in_library_tree && !modal_or_popup_open;
    let now = std::time::Instant::now();
    let typeahead_active =
        tree_typing_eligible && crate::actions::tree_typeahead_is_active(app, now);
    let mut tree_expand_action: Option<bool> = None;
    let mut tree_typed = String::new();
    let mut tree_backspace = false;

    ctx.input(|i| {
        for (&act, combo) in &app.shortcuts {
            if act.requires_unfocused() && any_focused {
                continue;
            }
            if tree_typing_eligible
                && (combo.is_unmodified_text_key()
                    || (typeahead_active && combo.is_unmodified_space()))
            {
                continue;
            }
            if combo.matches(i) {
                fired.push(act);
            }
        }
        // `egui-winit` translates Ctrl/Cmd+X/C/V into `Event::Cut`/`Copy`/`Paste` instead of
        // `Event::Key` when `clipboard_shortcuts` is active; handle those events too when no
        // text widget wants keyboard input.
        for ev in &i.events {
            let mapped = match ev {
                egui::Event::Cut => Some(ShortcutAction::CutSelected),
                egui::Event::Copy => Some(ShortcutAction::CopySelected),
                egui::Event::Paste(_) if !app.playlist.clipboard_tracks.is_empty() => {
                    Some(ShortcutAction::PasteTracks)
                }
                _ => None,
            };
            if let Some(act) = mapped
                && !fired.contains(&act)
            {
                fired.push(act);
            }
        }
        if i.key_pressed(Key::Escape) {
            clear_filter_or_sel = true;
        }
        if tree_typing_eligible && !i.modifiers.ctrl && !i.modifiers.alt && !i.modifiers.command {
            for ev in &i.events {
                if let egui::Event::Text(txt) = ev {
                    tree_typed.push_str(txt);
                }
            }
            if typeahead_active && i.key_pressed(Key::Space) && !tree_typed.contains(' ') {
                tree_typed.push(' ');
            }
            if typeahead_active && i.key_pressed(Key::Backspace) {
                tree_backspace = true;
            }
        }
        if !i.modifiers.ctrl && !i.modifiers.alt {
            if i.key_pressed(Key::ArrowLeft) {
                seek_delta_ms = -5_000;
            } else if i.key_pressed(Key::ArrowRight) {
                seek_delta_ms = 5_000;
            }
            let plus_pressed = i.key_pressed(Key::Plus)
                || i.key_pressed(Key::Equals)
                || i.events
                    .iter()
                    .any(|e| matches!(e, egui::Event::Text(t) if t == "+"));
            let minus_pressed = i.key_pressed(Key::Minus)
                || i.events
                    .iter()
                    .any(|e| matches!(e, egui::Event::Text(t) if t == "-"));
            if in_library_tree {
                if plus_pressed {
                    tree_expand_action = Some(true);
                } else if minus_pressed {
                    tree_expand_action = Some(false);
                }
            } else if plus_pressed {
                vol_delta = 0.05;
            } else if minus_pressed {
                vol_delta = -0.05;
            }
        }
        if i.key_pressed(Key::ArrowDown) {
            if i.modifiers.alt {
                reorder_delta = 1;
            } else if !i.modifiers.ctrl {
                move_delta = 1;
                move_shift = i.modifiers.shift;
            }
        }
        if i.key_pressed(Key::ArrowUp) {
            if i.modifiers.alt {
                reorder_delta = -1;
            } else if !i.modifiers.ctrl {
                move_delta = -1;
                move_shift = i.modifiers.shift;
            }
        }
    });

    for act in fired {
        execute_shortcut_action(app, act);
    }
    if clear_filter_or_sel
        && !app.modals.any_window_open()
        && !egui::Popup::is_any_open(ctx)
    {
        if app.artwork_fullscreen.open {
            app.artwork_fullscreen.close(ctx);
        } else if app.active_pane == crate::library_views::ActivePane::Library {
            app.browser.clear_tree_typeahead();
            let has_tree_sel = !app.browser.selected_keys.is_empty()
                || app.browser.selected_key.is_some()
                || app.browser.selected_track_id.is_some();
            let has_grid_sel = !app.browser.selected_albums.is_empty()
                || !app.browser.selected_artists.is_empty();
            if has_tree_sel || has_grid_sel || app.has_library_browse_filter() {
                app.browser.clear_tree_selection();
                app.clear_library_browse_filters();
                app.rebuild_visible_rows();
            } else if !app.browser.search_query.is_empty() {
                app.browser.search_query.clear();
                app.browser.applied_search_query.clear();
                app.browser.pending_filter_at = None;
            } else {
                app.clear_playlist_selection();
            }
        } else if !app.playlist.search_query.is_empty() || app.has_library_browse_filter() {
            app.playlist.search_query.clear();
            app.clear_library_browse_filters();
            app.rebuild_visible_rows();
        } else {
            app.clear_playlist_selection();
        }
    }
    if vol_delta != 0.0 {
        let next_v = app.playback.volume + vol_delta;
        app.apply_volume_change(next_v);
    }
    if seek_delta_ms != 0 && app.active_playback_state() != PlaybackState::Stopped {
        let dur = app.active_duration_ms();
        if dur > 0 {
            let cur = app.active_position_ms() as i64;
            let target = (cur + seek_delta_ms).clamp(0, dur as i64) as u64;
            app.seek_to_ms(target);
        }
    }
    if tree_backspace {
        crate::actions::tree_typeahead_backspace(app, now);
    }
    if !tree_typed.is_empty() {
        crate::actions::tree_typeahead_input(app, &tree_typed, now);
    }
    if let Some(expand) = tree_expand_action {
        crate::actions::navigate_tree_expand(app, expand);
    }
    if reorder_delta != 0 {
        app.move_selected_rows(reorder_delta);
    } else if move_delta != 0 && in_library_tree {
        crate::actions::navigate_tree_vertical(app, move_delta, move_shift);
    } else if move_delta != 0 && !app.playlist.visible_track_ids.is_empty() {
        let len = app.playlist.visible_track_ids.len();
        let next = match app.playlist.primary_row {
            Some(cur) => (cur as isize + move_delta).clamp(0, len as isize - 1) as usize,
            None if move_delta > 0 => 0,
            None => len - 1,
        };
        if move_shift {
            app.extend_selection_to_row(next, true);
        } else {
            app.select_single_row(next);
        }
        app.playlist.scroll_to_row = Some((next, None));
        if !app.tag_draft.as_ref().is_some_and(|d| d.dirty) {
            app.tag_draft = None;
        }
        if app.playback.follows_cursor {
            app.queue_next_track();
        }
    }
}

fn execute_shortcut_action(app: &mut SondeApp, act: ShortcutAction) {
    match act {
        ShortcutAction::FocusSearch => app.browser.focus_search_requested = true,
        ShortcutAction::NewPlaylist => app.create_manual_playlist(),
        ShortcutAction::Undo => app.undo_playlist_edit(),
        ShortcutAction::Redo => app.redo_playlist_edit(),
        ShortcutAction::OpenPrefs => app.modals.prefs.open = true,
        ShortcutAction::ToggleMute => app.toggle_mute(),
        ShortcutAction::StopPlayback => app.stop_playback(),
        ShortcutAction::StopAfterCurrent => {
            app.playback.stop_after_current = !app.playback.stop_after_current;
            app.queue_next_track();
        }
        ShortcutAction::NextTrack => app.play_next(),
        ShortcutAction::PrevTrack => app.play_prev(),
        ShortcutAction::JumpToPlaying => {
            if let Some(row) = app.playback.playing_row_idx {
                app.select_single_row(row);
                app.playlist.scroll_to_row = Some((row, Some(egui::Align::Center)));
            }
        }
        ShortcutAction::SelectAll => app.select_all_in_active_pane(),
        ShortcutAction::CutSelected => {
            app.cut_selected_tracks(None);
        }
        ShortcutAction::CopySelected => {
            app.copy_selected_tracks(None);
        }
        ShortcutAction::PasteTracks => {
            app.paste_clipboard_tracks(None);
        }
        ShortcutAction::PlayPause => app.toggle_play_pause(),
        ShortcutAction::PlaySelected => {
            if let Some(row) = app.playlist.primary_row {
                app.play_visible_row(row);
            }
        }
        ShortcutAction::RemoveSelected => app.remove_selected_from_playlist(),
        ShortcutAction::EditTags => app.open_properties_modal(None),
        ShortcutAction::AddFiles => crate::file_dialogs::spawn_pick_files(
            crate::file_dialogs::FileDialogTarget::ImportAudioFiles,
            None,
            app.bg_tx.clone(),
        ),
        ShortcutAction::OpenUrl => app.modals.open_location.open = true,
        ShortcutAction::ExportPlaylist => app.spawn_export_active_playlist_dialog(),
    }
}

