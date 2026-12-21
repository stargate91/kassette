pub mod dispatch;
pub mod dr_report;
pub mod file_ops;
pub mod masstagger;
pub mod musicbrainz;
pub mod playlist_dialogs;
pub mod prefs;
pub mod signal_path;

pub(crate) use dispatch::handle_modals_and_dialogs;
pub use dr_report::{DrReportDialog, show_dr_report_dialog};
pub use file_ops::{ConverterDialog, FileOpsDialog, show_converter_dialog, show_file_ops_dialog};
pub use masstagger::{MasstaggerAction, MasstaggerDialog, show_masstagger_dialog};
pub(crate) use musicbrainz::{MbDialogAction, MusicBrainzDialog, show_musicbrainz_dialog};
pub use playlist_dialogs::{
    AutoplaylistDialog, OpenLocationDialog, RenamePlaylistDialog, show_autoplaylist_dialog,
    show_open_location_dialog, show_rename_playlist_dialog,
};
pub use prefs::{PrefTab, PreferencesState};
pub(crate) use prefs::{PrefActions, show_preferences_window};
pub(crate) use signal_path::draw_signal_path_popover;
