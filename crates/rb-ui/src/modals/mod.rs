pub mod about;
pub mod artwork_fullscreen;
pub mod dispatch;
mod lastfm_popover;
pub mod open_location;
pub mod playlist_dialogs;
pub mod prefs;
pub mod properties;
pub mod scheduler;
pub mod signal_path;
pub mod spectrogram;
mod themed_window;

pub(crate) use about::show_about_window;
pub(crate) use dispatch::handle_modals_and_dialogs;
pub use spectrogram::{SpectrogramAction, SpectrogramDialog, show_spectrogram_dialog};
pub(crate) use lastfm_popover::draw_lastfm_popover;
pub use open_location::{
    OpenLocationAction, OpenLocationDialog, OpenLocationOutcome, show_open_location_dialog,
};
pub use playlist_dialogs::{AutoplaylistDialog, show_autoplaylist_dialog};
pub use prefs::{PrefTab, PreferencesState};
pub(crate) use prefs::show_preferences_window;
pub(crate) use scheduler::{SleepTimerDialog, SleepTimerDialogAction, show_sleep_timer_dialog};
pub(crate) use signal_path::draw_signal_path_popover;
pub(crate) use themed_window::{show_themed_window, show_themed_window_maximizable};

use rb_core::TrackId;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Owns visibility flags and transient state for all modal dialogs and popovers.
#[derive(Default)]
pub(crate) struct ModalState {
    pub(crate) prefs: PreferencesState,
    pub(crate) autoplaylist: AutoplaylistDialog,
    pub(crate) open_location: OpenLocationDialog,
    pub(crate) spectrogram: SpectrogramDialog,
    pub(crate) sleep_timer: SleepTimerDialog,
    pub(crate) properties_open: bool,
    pub(crate) properties_ids: Vec<TrackId>,
    pub(crate) properties_tab: properties::PropertiesTab,
    pub(crate) properties_artwork: properties::PropertiesArtworkState,
    pub(crate) properties_tags_gen_id: u64,
    pub(crate) properties_tags_target_ids: Vec<TrackId>,
    pub(crate) properties_tags_cancel: Option<Arc<AtomicBool>>,
    pub(crate) properties_saving: bool,
    pub(crate) signal_path_open: bool,
    pub(crate) about_open: bool,
    pub(crate) lastfm_popover_open: bool,
    pub(crate) pending_artist_image_target: Option<String>,
    pub(crate) pending_save_clips_ids: Vec<TrackId>,
    pub(crate) pending_url_download: Option<(Vec<String>, OpenLocationAction)>,
}

impl ModalState {
    pub(crate) fn cancel_properties_tags(&mut self) {
        if let Some(flag) = self.properties_tags_cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
    }

    pub(crate) fn clear_properties_session(&mut self) {
        self.properties_ids.clear();
        self.properties_artwork.clear();
        self.properties_tags_target_ids.clear();
        self.cancel_properties_tags();
    }

    pub(crate) fn any_window_open(&self) -> bool {
        self.prefs.open
            || self.autoplaylist.open
            || self.open_location.open
            || self.spectrogram.open
            || self.sleep_timer.open
            || self.properties_open
            || self.signal_path_open
            || self.about_open
            || self.lastfm_popover_open
    }
}
