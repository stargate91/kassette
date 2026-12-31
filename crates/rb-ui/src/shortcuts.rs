use eframe::egui::{self, Key};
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
    CutSelected,
    CopySelected,
    PasteTracks,
    RemoveSelected,
    Undo,
    Redo,
    ToggleMute,
    EditTags,
    AddFiles,
    OpenUrl,
    ExportPlaylist,
}

impl ShortcutAction {
    pub const ALL: [Self; 22] = [
        Self::PlayPause,
        Self::PlaySelected,
        Self::NextTrack,
        Self::PrevTrack,
        Self::StopPlayback,
        Self::StopAfterCurrent,
        Self::JumpToPlaying,
        Self::FocusSearch,
        Self::AddFiles,
        Self::OpenUrl,
        Self::NewPlaylist,
        Self::ExportPlaylist,
        Self::OpenPrefs,
        Self::SelectAll,
        Self::CutSelected,
        Self::CopySelected,
        Self::PasteTracks,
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
            Self::CutSelected => crate::i18n::t("shortcuts.cut_selected"),
            Self::CopySelected => crate::i18n::t("shortcuts.copy_selected"),
            Self::PasteTracks => crate::i18n::t("shortcuts.paste_tracks"),
            Self::RemoveSelected => crate::i18n::t("shortcuts.remove_selected"),
            Self::Undo => crate::i18n::t("shortcuts.undo"),
            Self::Redo => crate::i18n::t("shortcuts.redo"),
            Self::ToggleMute => crate::i18n::t("shortcuts.toggle_mute"),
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

    /// True for bare alphanumeric keys (A-Z / 0-9, with optional Shift) that collide with type-ahead.
    pub fn is_unmodified_text_key(&self) -> bool {
        !self.ctrl && !self.alt && self.key.len() == 1
    }

    pub fn is_unmodified_space(&self) -> bool {
        !self.ctrl && !self.alt && !self.shift && self.key == "Space"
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
        (ShortcutAction::CutSelected, ShortcutCombo::new(true, false, false, Key::X)),
        (ShortcutAction::CopySelected, ShortcutCombo::new(true, false, false, Key::C)),
        (ShortcutAction::PasteTracks, ShortcutCombo::new(true, false, false, Key::V)),
        (ShortcutAction::RemoveSelected, ShortcutCombo::new(false, false, false, Key::Delete)),
        (ShortcutAction::Undo, ShortcutCombo::new(true, false, false, Key::Z)),
        (ShortcutAction::Redo, ShortcutCombo::new(true, false, false, Key::Y)),
        (ShortcutAction::ToggleMute, ShortcutCombo::new(false, false, false, Key::M)),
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

