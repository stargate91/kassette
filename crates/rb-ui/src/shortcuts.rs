use crate::RustbarApp;
use eframe::egui::{self, Key};
use rb_audio::AudioCommand;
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
}

impl ShortcutAction {
    pub const ALL: [Self; 16] = [
        Self::PlayPause,
        Self::PlaySelected,
        Self::NextTrack,
        Self::PrevTrack,
        Self::StopPlayback,
        Self::StopAfterCurrent,
        Self::JumpToPlaying,
        Self::FocusSearch,
        Self::CommandPalette,
        Self::NewPlaylist,
        Self::OpenPrefs,
        Self::SelectAll,
        Self::RemoveSelected,
        Self::Undo,
        Self::Redo,
        Self::ToggleMute,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::PlayPause => "Play / Pause",
            Self::PlaySelected => "Play Selected Track",
            Self::NextTrack => "Next Track",
            Self::PrevTrack => "Previous Track",
            Self::StopPlayback => "Stop Playback",
            Self::StopAfterCurrent => "Toggle Stop After Current",
            Self::JumpToPlaying => "Jump to Playing Track",
            Self::FocusSearch => "Focus Library Search",
            Self::NewPlaylist => "New Playlist",
            Self::OpenPrefs => "Open Preferences",
            Self::SelectAll => "Select All Tracks",
            Self::RemoveSelected => "Remove Selected from Playlist",
            Self::Undo => "Undo Playlist Edit",
            Self::Redo => "Redo Playlist Edit",
            Self::ToggleMute => "Mute / Unmute",
            Self::CommandPalette => "Open Command Palette",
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
        Self {
            ctrl,
            alt,
            shift,
            key: key_to_name(key).to_string(),
        }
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

pub fn key_to_name(key: Key) -> &'static str {
    KEY_TABLE
        .iter()
        .find_map(|&(name, k)| (k == key).then_some(name))
        .unwrap_or("Space")
}

pub fn name_to_key(name: &str) -> Option<Key> {
    KEY_TABLE
        .iter()
        .find_map(|&(n, k)| n.eq_ignore_ascii_case(name).then_some(k))
}

pub fn capture_pressed_combo(input: &egui::InputState) -> Option<ShortcutCombo> {
    for &(_, k) in KEY_TABLE {
        if input.key_pressed(k) {
            return Some(ShortcutCombo::new(
                input.modifiers.ctrl || input.modifiers.command,
                input.modifiers.alt,
                input.modifiers.shift,
                k,
            ));
        }
    }
    None
}

pub(crate) fn handle_shortcuts(app: &mut RustbarApp, ctx: &egui::Context) {
    if app.prefs_state.capturing_shortcut.is_some() {
        return;
    }
    if let Some(cp_combo) = app.shortcuts.get(&ShortcutAction::CommandPalette)
        && ctx.input(|i| cp_combo.matches(i))
    {
        app.command_palette.toggle();
        return;
    }
    if app.command_palette.open || ctx.egui_wants_keyboard_input() {
        return;
    }
    let any_focused = ctx.memory(|m| m.focused().is_some());
    let mut fired: Vec<ShortcutAction> = Vec::new();
    let mut move_delta: isize = 0;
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
            } else {
                move_delta = 1;
            }
        }
        if i.key_pressed(Key::ArrowUp) {
            if i.modifiers.alt {
                reorder_delta = -1;
            } else {
                move_delta = -1;
            }
        }
    });

    for act in fired {
        match act {
            ShortcutAction::FocusSearch => app.focus_search_requested = true,
            ShortcutAction::CommandPalette => app.command_palette.toggle(),
            ShortcutAction::NewPlaylist => app.create_manual_playlist(),
            ShortcutAction::Undo => app.undo_playlist_edit(),
            ShortcutAction::Redo => app.redo_playlist_edit(),
            ShortcutAction::OpenPrefs => app.prefs_state.open = true,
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
                    app.primary_row = Some(row);
                    app.selected_rows.clear();
                    app.selected_rows.insert(row);
                    app.scroll_to_row = Some(row);
                }
            }
            ShortcutAction::SelectAll => {
                app.selected_rows = (0..app.visible_track_ids.len()).collect();
            }
            ShortcutAction::PlayPause => match app.audio.metrics.state() {
                PlaybackState::Playing => app.audio.send(AudioCommand::Pause),
                PlaybackState::Paused => app.audio.send(AudioCommand::Resume),
                PlaybackState::Stopped => {
                    let row = app.primary_row.unwrap_or(0);
                    app.play_visible_row(row);
                }
            },
            ShortcutAction::PlaySelected => {
                if let Some(row) = app.primary_row {
                    app.play_visible_row(row);
                }
            }
            ShortcutAction::RemoveSelected => app.remove_selected_from_playlist(),
        }
    }
    if clear_filter_or_sel {
        if !app.search_query.is_empty()
            || app.album_filter.is_some()
            || app.library_node_filter.is_some()
            || app.facets.has_active_filter()
        {
            app.search_query.clear();
            app.album_filter = None;
            app.library_node_filter = None;
            app.facets.selected.fill(None);
            app.rebuild_facets();
            app.rebuild_visible_rows();
        } else {
            app.selected_rows.clear();
        }
    }
    if vol_delta != 0.0 {
        let next_v = app.playback.volume + vol_delta;
        app.apply_volume_change(next_v);
    }
    if seek_delta_ms != 0 && app.audio.metrics.state() != PlaybackState::Stopped {
        let dur = app.audio.metrics.duration_ms();
        let cur = app.audio.metrics.position_ms() as i64;
        let target = (cur + seek_delta_ms).clamp(0, dur as i64) as u64;
        app.audio.send(AudioCommand::SeekMs(target));
    }
    if reorder_delta != 0 {
        app.move_selected_rows(reorder_delta);
    } else if move_delta != 0 && !app.visible_track_ids.is_empty() {
        let cur = app.primary_row.unwrap_or(0) as isize;
        let next = (cur + move_delta).clamp(0, app.visible_track_ids.len() as isize - 1) as usize;
        app.primary_row = Some(next);
        app.selected_rows.clear();
        app.selected_rows.insert(next);
        app.scroll_to_row = Some(next);
        if !app.tag_draft.as_ref().is_some_and(|d| d.dirty) {
            app.tag_draft = None;
        }
        if app.playback.follows_cursor {
            app.queue_next_track();
        }
    }
}

