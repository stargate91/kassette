mod library;
mod playlist;
mod prefs;
mod queue;
mod tools;

pub(crate) use library::{AlbumContextAction, LibraryActions};
pub(crate) use playlist::PlaylistActions;
pub(crate) use prefs::{apply_file_dialog_paths, process_preferences_window};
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
        self.tools.apply(app);
        self.queue.apply(app);
    }
}

