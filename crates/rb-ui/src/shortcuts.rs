use crate::KassetteApp;
use eframe::egui::{self, Key};
use rb_core::PlaybackState;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ShortcutAction {
    PlayPause,
    PlaySelected,
    NextTrack,
    PrevTrack,
    StopPlayback,
    StopAfterCurrent,
    JumpToPlaying,
    FocusSearch,
    NewPlaylist,
    OpenPrefs,
    SelectAll,
    RemoveSelected,
    Undo,
    Redo,
    ToggleMute,
    CommandPalette,
    EditTags,
    AddFiles,
    OpenUrl,
    ExportPlaylist,
}

impl ShortcutAction {
    pub const ALL: [Self; 20] = [
        Self::PlayPause,
        Self::PlaySelected,
        Self::NextTrack,
        Self::PrevTrack,
        Self::StopPlayback,
        Self::StopAfterCurrent,
        Self::JumpToPlaying,
        Self::FocusSearch,
        Self::CommandPalette,
        Self::AddFiles,
        Self::OpenUrl,
        Self::NewPlaylist,
        Self::ExportPlaylist,
        Self::OpenPrefs,
        Self::SelectAll,
        Self::RemoveSelected,
        Self::Undo,
        Self::Redo,
        Self::ToggleMute,
        Self::EditTags,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::PlayPause => crate::i18n::t("shortcuts.play_pause"),
            Self::PlaySelected => crate::i18n::t("shortcuts.play_selected"),
            Self::NextTrack => crate::i18n::t("shortcuts.next_track"),
            Self::PrevTrack => crate::i18n::t("shortcuts.prev_track"),
            Self::StopPlayback => crate::i18n::t("shortcuts.stop_playback"),
            Self::StopAfterCurrent => crate::i18n::t("shortcuts.stop_after_current"),
            Self::JumpToPlaying => crate::i18n::t("shortcuts.jump_to_playing"),
            Self::FocusSearch => crate::i18n::t("shortcuts.focus_search"),
            Self::NewPlaylist => crate::i18n::t("shortcuts.new_playlist"),
            Self::OpenPrefs => crate::i18n::t("shortcuts.open_prefs"),
            Self::SelectAll => crate::i18n::t("shortcuts.select_all"),
            Self::RemoveSelected => crate::i18n::t("shortcuts.remove_selected"),
            Self::Undo => crate::i18n::t("shortcuts.undo"),
            Self::Redo => crate::i18n::t("shortcuts.redo"),
            Self::ToggleMute => crate::i18n::t("shortcuts.toggle_mute"),
            Self::CommandPalette => crate::i18n::t("shortcuts.command_palette"),
            Self::EditTags => crate::i18n::t("shortcuts.edit_tags"),
            Self::AddFiles => crate::i18n::t("shortcuts.add_files"),
            Self::OpenUrl => crate::i18n::t("shortcuts.open_url"),
            Self::ExportPlaylist => crate::i18n::t("shortcuts.export_playlist"),
        }
    }

    pub fn requires_unfocused(self) -> bool {
        matches!(self, Self::PlayPause | Self::PlaySelected)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutCombo {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: String,
}

impl ShortcutCombo {
    pub fn new(ctrl: bool, alt: bool, shift: bool, key: Key) -> Self {
        Self::try_new(ctrl, alt, shift, key)
            .expect("shortcut key missing from KEY_TABLE")
    }

    pub fn try_new(ctrl: bool, alt: bool, shift: bool, key: Key) -> Option<Self> {
        Some(Self {
            ctrl,
            alt,
            shift,
            key: key_to_name(key)?.to_string(),
        })
    }

    pub fn display(&self) -> String {
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("Ctrl");
        }
        if self.alt {
            parts.push("Alt");
        }
        if self.shift {
            parts.push("Shift");
        }
        parts.push(&self.key);
        parts.join("+")
    }

    pub fn matches(&self, input: &egui::InputState) -> bool {
        let Some(k) = name_to_key(&self.key) else {
            return false;
        };
        let ctrl_ok = input.modifiers.ctrl == self.ctrl || (self.ctrl && input.modifiers.command);
        ctrl_ok
            && input.modifiers.alt == self.alt
            && input.modifiers.shift == self.shift
            && input.key_pressed(k)
    }
}

pub fn default_shortcuts() -> BTreeMap<ShortcutAction, ShortcutCombo> {
    BTreeMap::from([
        (ShortcutAction::PlayPause, ShortcutCombo::new(false, false, false, Key::Space)),
        (ShortcutAction::PlaySelected, ShortcutCombo::new(false, false, false, Key::Enter)),
        (ShortcutAction::NextTrack, ShortcutCombo::new(true, false, false, Key::ArrowRight)),
        (ShortcutAction::PrevTrack, ShortcutCombo::new(true, false, false, Key::ArrowLeft)),
        (ShortcutAction::StopPlayback, ShortcutCombo::new(true, false, true, Key::S)),
        (ShortcutAction::StopAfterCurrent, ShortcutCombo::new(true, false, false, Key::Q)),
        (ShortcutAction::JumpToPlaying, ShortcutCombo::new(true, false, false, Key::J)),
        (ShortcutAction::FocusSearch, ShortcutCombo::new(true, false, false, Key::F)),
        (ShortcutAction::NewPlaylist, ShortcutCombo::new(true, false, false, Key::N)),
        (ShortcutAction::OpenPrefs, ShortcutCombo::new(true, false, false, Key::P)),
        (ShortcutAction::SelectAll, ShortcutCombo::new(true, false, false, Key::A)),
        (ShortcutAction::RemoveSelected, ShortcutCombo::new(false, false, false, Key::Delete)),
        (ShortcutAction::Undo, ShortcutCombo::new(true, false, false, Key::Z)),
        (ShortcutAction::Redo, ShortcutCombo::new(true, false, false, Key::Y)),
        (ShortcutAction::ToggleMute, ShortcutCombo::new(false, false, false, Key::M)),
        (ShortcutAction::CommandPalette, ShortcutCombo::new(true, false, false, Key::K)),
        (ShortcutAction::EditTags, ShortcutCombo::new(false, true, false, Key::Enter)),
        (ShortcutAction::AddFiles, ShortcutCombo::new(true, false, false, Key::O)),
        (ShortcutAction::OpenUrl, ShortcutCombo::new(true, false, false, Key::U)),
        (ShortcutAction::ExportPlaylist, ShortcutCombo::new(true, false, false, Key::S)),
    ])
}

const KEY_TABLE: &[(&str, Key)] = &[
    ("Space", Key::Space),
    ("Enter", Key::Enter),
    ("Delete", Key::Delete),
    ("Backspace", Key::Backspace),
    ("Tab", Key::Tab),
    ("ArrowUp", Key::ArrowUp),
    ("ArrowDown", Key::ArrowDown),
    ("ArrowLeft", Key::ArrowLeft),
    ("ArrowRight", Key::ArrowRight),
    ("Home", Key::Home),
    ("End", Key::End),
    ("PageUp", Key::PageUp),
    ("PageDown", Key::PageDown),
    ("Insert", Key::Insert),
    ("A", Key::A),
    ("B", Key::B),
    ("C", Key::C),
    ("D", Key::D),
    ("E", Key::E),
    ("F", Key::F),
    ("G", Key::G),
    ("H", Key::H),
    ("I", Key::I),
    ("J", Key::J),
    ("K", Key::K),
    ("L", Key::L),
    ("M", Key::M),
    ("N", Key::N),
    ("O", Key::O),
    ("P", Key::P),
    ("Q", Key::Q),
    ("R", Key::R),
    ("S", Key::S),
    ("T", Key::T),
    ("U", Key::U),
    ("V", Key::V),
    ("W", Key::W),
    ("X", Key::X),
    ("Y", Key::Y),
    ("Z", Key::Z),
    ("0", Key::Num0),
    ("1", Key::Num1),
    ("2", Key::Num2),
    ("3", Key::Num3),
    ("4", Key::Num4),
    ("5", Key::Num5),
    ("6", Key::Num6),
    ("7", Key::Num7),
    ("8", Key::Num8),
    ("9", Key::Num9),
    ("F1", Key::F1),
    ("F2", Key::F2),
    ("F3", Key::F3),
    ("F4", Key::F4),
    ("F5", Key::F5),
    ("F6", Key::F6),
    ("F7", Key::F7),
    ("F8", Key::F8),
    ("F9", Key::F9),
    ("F10", Key::F10),
    ("F11", Key::F11),
    ("F12", Key::F12),
];

pub fn key_to_name(key: Key) -> Option<&'static str> {
    KEY_TABLE
        .iter()
        .find_map(|&(name, k)| (k == key).then_some(name))
}

pub fn name_to_key(name: &str) -> Option<Key> {
    KEY_TABLE
        .iter()
        .find_map(|&(n, k)| n.eq_ignore_ascii_case(name).then_some(k))
}

pub fn capture_pressed_combo(input: &egui::InputState) -> Option<ShortcutCombo> {
    for &(_, k) in KEY_TABLE {
        if input.key_pressed(k) {
            return ShortcutCombo::try_new(
                input.modifiers.ctrl || input.modifiers.command,
                input.modifiers.alt,
                input.modifiers.shift,
                k,
            );
        }
    }
    None
}

pub(crate) fn handle_shortcuts(app: &mut KassetteApp, ctx: &egui::Context) {
    if app.modals.prefs.capturing_shortcut.is_some() {
        return;
    }
    if let Some(cp_combo) = app.shortcuts.get(&ShortcutAction::CommandPalette)
        && ctx.input(|i| cp_combo.matches(i))
    {
        app.modals.command_palette.toggle();
        return;
    }
    if app.modals.command_palette.open || ctx.egui_wants_keyboard_input() {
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

    ctx.input(|i| {
        for (&act, combo) in &app.shortcuts {
            if act.requires_unfocused() && any_focused {
                continue;
            }
            if combo.matches(i) {
                fired.push(act);
            }
        }
        if i.key_pressed(Key::Escape) {
            clear_filter_or_sel = true;
        }
        if !i.modifiers.ctrl && !i.modifiers.alt {
            if i.key_pressed(Key::ArrowLeft) {
                seek_delta_ms = -5_000;
            } else if i.key_pressed(Key::ArrowRight) {
                seek_delta_ms = 5_000;
            }
            if i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals) {
                vol_delta = 0.05;
            } else if i.key_pressed(Key::Minus) {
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
    if clear_filter_or_sel {
        if app.artwork_fullscreen.open {
            app.artwork_fullscreen.close(ctx);
        } else if app.modals.properties_open {
            app.modals.properties_open = false;
            app.modals.properties_ids.clear();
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
        let cur = app.active_position_ms() as i64;
        let target = (cur + seek_delta_ms).clamp(0, dur as i64) as u64;
        app.seek_to_ms(target);
    }
    if reorder_delta != 0 {
        app.move_selected_rows(reorder_delta);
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

pub(crate) fn execute_shortcut_action(app: &mut KassetteApp, act: ShortcutAction) {
    match act {
        ShortcutAction::FocusSearch => app.browser.focus_search_requested = true,
        ShortcutAction::CommandPalette => app.modals.command_palette.toggle(),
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
        ShortcutAction::SelectAll => {
            app.playlist.selection_anchor = None;
            app.playlist
                .selected_rows
                .replace((0..app.playlist.visible_track_ids.len()).collect());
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

