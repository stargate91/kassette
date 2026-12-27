mod file_dialogs;
mod library;
pub(crate) mod modals;
mod playlist;
mod prefs;
pub(crate) mod selection_menu;
mod shortcuts;
mod tools;

pub(crate) use file_dialogs::apply_file_dialog_paths;
pub(crate) use library::{AlbumContextAction, LibraryActions};
pub(crate) use playlist::PlaylistActions;
pub(crate) use prefs::process_preferences_window;
pub(crate) use selection_menu::{
    draw_open_containing_folder_button, draw_selection_rg_and_verify,
    draw_selection_spectrogram_and_compare,
};
pub(crate) use shortcuts::handle_shortcuts;
pub(crate) use tools::ToolActions;

use crate::KassetteApp;
use eframe::egui;

#[derive(Default)]
pub(crate) struct PendingAction {
    pub(crate) playlist: PlaylistActions,
    pub(crate) library: LibraryActions,
    pub(crate) tools: ToolActions,
}

impl PendingAction {
    pub(crate) fn apply(self, app: &mut KassetteApp, ctx: &egui::Context) {
        let library_filter_updated = self.library.apply(app);
        self.playlist.apply(app, ctx, library_filter_updated);
        self.tools.apply_with_ctx(app, Some(ctx));
    }
}

