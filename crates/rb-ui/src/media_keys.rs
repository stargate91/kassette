use crossbeam_channel::{Receiver, unbounded};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use rb_core::PlaybackState;
use souvlaki::{
    MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
};
use std::time::{Duration, Instant};
use tracing::{debug, warn};

pub struct OsMediaControls {
    inner: Option<MediaControls>,
    pub events: Receiver<MediaControlEvent>,
    last_state: Option<PlaybackState>,
    last_pos_ms: u64,
    last_sync: Instant,
}

impl OsMediaControls {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let (tx, rx) = unbounded();

        #[allow(unused_mut)]
        let mut hwnd: Option<*mut std::ffi::c_void> = None;
        match cc.window_handle() {
            Ok(handle) => {
                if let RawWindowHandle::Win32(win32) = handle.as_raw() {
                    hwnd = Some(win32.hwnd.get() as *mut std::ffi::c_void);
                }
            }
            Err(e) => {
                warn!("Failed to query window handle for OS media controls: {e}");
            }
        }

        let config = PlatformConfig {
            dbus_name: "io.kassette.Kassette",
            display_name: "Kassette",
            hwnd,
        };

        let inner = match MediaControls::new(config) {
            Ok(mut controls) => {
                if let Err(e) = controls.attach(move |ev| {
                    if let Err(send_err) = tx.send(ev) {
                        debug!("OS media event dropped (receiver closed): {send_err}");
                    }
                }) {
                    warn!("Failed to attach OS media controls: {e:?}");
                    None
                } else {
                    Some(controls)
                }
            }
            Err(e) => {
                warn!("OS media controls unavailable: {e:?}");
                None
            }
        };

        Self {
            inner,
            events: rx,
            last_state: None,
            last_pos_ms: 0,
            last_sync: Instant::now(),
        }
    }

    #[cfg(test)]
    pub(crate) fn new_headless() -> Self {
        let (_tx, rx) = unbounded();
        Self {
            inner: None,
            events: rx,
            last_state: None,
            last_pos_ms: 0,
            last_sync: Instant::now(),
        }
    }

    pub fn set_metadata(
        &mut self,
        title: Option<&str>,
        artist: Option<&str>,
        album: Option<&str>,
        duration_ms: u64,
    ) {
        let Some(ref mut mc) = self.inner else {
            return;
        };
        if let Err(e) = mc.set_metadata(MediaMetadata {
            title,
            artist,
            album,
            cover_url: None,
            duration: Some(Duration::from_millis(duration_ms)),
        }) {
            warn!("Failed to update OS media metadata: {e:?}");
        }
    }

    pub fn set_playing(&mut self, playing: bool, position_ms: u64) {
        let Some(ref mut mc) = self.inner else {
            return;
        };
        let pos = Some(MediaPosition(Duration::from_millis(position_ms)));
        let pb = if playing {
            MediaPlayback::Playing { progress: pos }
        } else {
            MediaPlayback::Paused { progress: pos }
        };
        if let Err(e) = mc.set_playback(pb) {
            warn!("Failed to update OS playback state: {e:?}");
        }
    }

    pub fn set_stopped(&mut self) {
        let Some(ref mut mc) = self.inner else {
            return;
        };
        if let Err(e) = mc.set_playback(MediaPlayback::Stopped) {
            warn!("Failed to update OS stopped state: {e:?}");
        }
    }

    pub fn notify_track_started(
        &mut self,
        title: Option<&str>,
        artist: Option<&str>,
        album: Option<&str>,
        duration_ms: u64,
    ) {
        self.set_metadata(title, artist, album, duration_ms);
        self.set_playing(true, 0);
        self.last_state = Some(PlaybackState::Playing);
        self.last_pos_ms = 0;
        self.last_sync = Instant::now();
    }

    /// Syncs OS playback state only on transitions, seeks, or 1 Hz intervals (never every 120 Hz frame).
    pub fn sync_playback(&mut self, cur_state: PlaybackState, cur_pos_ms: u64) {
        let state_changed = self.last_state != Some(cur_state);
        let pos_jumped = cur_pos_ms.abs_diff(self.last_pos_ms) >= 1500;
        let tick_due = cur_state == PlaybackState::Playing
            && self.last_sync.elapsed() >= Duration::from_secs(1);
        if state_changed || pos_jumped || tick_due {
            match cur_state {
                PlaybackState::Playing => self.set_playing(true, cur_pos_ms),
                PlaybackState::Paused => self.set_playing(false, cur_pos_ms),
                PlaybackState::Stopped => self.set_stopped(),
            }
            self.last_state = Some(cur_state);
            self.last_pos_ms = cur_pos_ms;
            self.last_sync = Instant::now();
        }
    }
}

