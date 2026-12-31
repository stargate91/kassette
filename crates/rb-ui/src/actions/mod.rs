mod file_dialogs;
mod library;
pub(crate) mod modals;
mod playlist;
mod prefs;
pub(crate) mod selection_menu;
mod shortcuts;
mod tools;

pub(crate) use file_dialogs::apply_file_dialog_paths;
pub(crate) use library::{
    AlbumContextAction, LibraryActions, navigate_tree_expand, navigate_tree_vertical,
    select_all_in_library, tree_typeahead_backspace, tree_typeahead_input,
    tree_typeahead_is_active,
};
pub(crate) use playlist::PlaylistActions;
pub(crate) use prefs::process_preferences_window;
pub(crate) use selection_menu::{
    draw_open_containing_folder_button, draw_selection_replay_gain,
    draw_selection_spectrogram,
};
pub(crate) use shortcuts::handle_shortcuts;
pub(crate) use tools::ToolActions;

use crate::SondeApp;
use eframe::egui;

#[derive(Default)]
pub(crate) struct PendingAction {
    pub(crate) playlist: PlaylistActions,
    pub(crate) library: LibraryActions,
    pub(crate) tools: ToolActions,
}

impl PendingAction {
    pub(crate) fn apply(self, app: &mut SondeApp, ctx: &egui::Context) {
        let library_filter_updated = self.library.apply(app);
        self.playlist.apply(app, ctx, library_filter_updated);
        self.tools.apply_with_ctx(app, Some(ctx));
    }
}

