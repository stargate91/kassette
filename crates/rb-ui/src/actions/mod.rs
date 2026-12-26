mod file_dialogs;
mod library;
pub(crate) mod modals;
mod playlist;
mod prefs;
mod queue;
mod tools;

pub(crate) use file_dialogs::apply_file_dialog_paths;
pub(crate) use library::{AlbumContextAction, LibraryActions};
pub(crate) use playlist::PlaylistActions;
pub(crate) use prefs::process_preferences_window;
pub(crate) use queue::QueueActions;
pub(crate) use tools::ToolActions;

use crate::KassetteApp;
use eframe::egui;

#[derive(Default)]
pub(crate) struct PendingAction {
    pub(crate) playlist: PlaylistActions,
    pub(crate) library: LibraryActions,
    pub(crate) queue: QueueActions,
    pub(crate) tools: ToolActions,
}

impl PendingAction {
    pub(crate) fn apply(self, app: &mut KassetteApp, ctx: &egui::Context) {
        let library_filter_updated = self.library.apply(app);
        self.playlist.apply(app, ctx, library_filter_updated);
        self.tools.apply_with_ctx(app, Some(ctx));
        self.queue.apply(app);
    }
}

