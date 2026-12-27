use crossbeam_channel::TryRecvError;
use crate::i18n::t;
use crate::theme::ThemeConfig;
use crate::cassette_icon::build_cassette_icon_rgba;
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tracing::{debug, warn};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    PlayPause,
    Next,
    Prev,
    ToggleVisible,
    Quit,
}

pub struct SystemTray {
    tray: Option<TrayIcon>,
    last_accent: Option<[u8; 3]>,
    item_play_pause: Option<MenuItem>,
    item_next: Option<MenuItem>,
    item_prev: Option<MenuItem>,
    item_show: Option<MenuItem>,
    item_quit: Option<MenuItem>,
    id_play_pause: MenuId,
    id_next: MenuId,
    id_prev: MenuId,
    id_show: MenuId,
    id_quit: MenuId,
}

impl SystemTray {
    pub fn new() -> Self {
        let menu = Menu::new();
        let play_pause = MenuItem::new(t("tray.play_pause"), true, None);
        let next = MenuItem::new(t("tray.next_track"), true, None);
        let prev = MenuItem::new(t("tray.previous_track"), true, None);
        let show = MenuItem::new(t("tray.show_window"), true, None);
        let quit = MenuItem::new(t("tray.quit"), true, None);

        let id_play_pause = play_pause.id().clone();
        let id_next = next.id().clone();
        let id_prev = prev.id().clone();
        let id_show = show.id().clone();
        let id_quit = quit.id().clone();

        for item in [
            &play_pause as &dyn tray_icon::menu::IsMenuItem,
            &prev,
            &next,
        ] {
            if let Err(e) = menu.append(item) {
                warn!("Failed to append tray menu item: {e}");
            }
        }
        if let Err(e) = menu.append(&PredefinedMenuItem::separator()) {
            warn!("Failed to append tray menu separator: {e}");
        }
        for item in [&show as &dyn tray_icon::menu::IsMenuItem, &quit] {
            if let Err(e) = menu.append(item) {
                warn!("Failed to append tray menu item: {e}");
            }
        }

        let default_accent = ThemeConfig::default().accent_rgb;
        let icon = build_tray_cassette_icon(default_accent);
        let tray = match icon.and_then(|ic| {
            TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_tooltip("Kassette")
                .with_icon(ic)
                .build()
                .map_err(|e| e.to_string())
        }) {
            Ok(t) => Some(t),
            Err(e) => {
                warn!("System tray unavailable: {e}");
                None
            }
        };

        Self {
            last_accent: tray.as_ref().map(|_| default_accent),
            tray,
            item_play_pause: Some(play_pause),
            item_next: Some(next),
            item_prev: Some(prev),
            item_show: Some(show),
            item_quit: Some(quit),
            id_play_pause,
            id_next,
            id_prev,
            id_show,
            id_quit,
        }
    }

    pub(crate) fn refresh_labels(&self) {
        if let Some(ref it) = self.item_play_pause {
            it.set_text(t("tray.play_pause"));
        }
        if let Some(ref it) = self.item_next {
            it.set_text(t("tray.next_track"));
        }
        if let Some(ref it) = self.item_prev {
            it.set_text(t("tray.previous_track"));
        }
        if let Some(ref it) = self.item_show {
            it.set_text(t("tray.show_window"));
        }
        if let Some(ref it) = self.item_quit {
            it.set_text(t("tray.quit"));
        }
    }

    #[cfg(test)]
    pub(crate) fn new_headless() -> Self {
        Self {
            tray: None,
            last_accent: None,
            item_play_pause: None,
            item_next: None,
            item_prev: None,
            item_show: None,
            item_quit: None,
            id_play_pause: MenuId::new("test_pp"),
            id_next: MenuId::new("test_next"),
            id_prev: MenuId::new("test_prev"),
            id_show: MenuId::new("test_show"),
            id_quit: MenuId::new("test_quit"),
        }
    }

    pub(crate) fn set_accent_rgba(&mut self, accent_rgb: [u8; 3], rgba_32: Vec<u8>) {
        if self.last_accent == Some(accent_rgb) {
            return;
        }
        let Some(ref tray) = self.tray else {
            return;
        };
        let icon = match Icon::from_rgba(rgba_32, 32, 32) {
            Ok(icon) => icon,
            Err(e) => {
                warn!("Failed to build tray icon from RGBA: {e}");
                return;
            }
        };
        if let Err(e) = tray.set_icon(Some(icon)) {
            warn!("Failed to update tray icon accent: {e}");
            return;
        }
        self.last_accent = Some(accent_rgb);
    }

    pub fn poll_actions(&self) -> Vec<TrayAction> {
        let mut out = Vec::new();
        loop {
            match MenuEvent::receiver().try_recv() {
                Ok(ev) => {
                    if ev.id == self.id_play_pause {
                        out.push(TrayAction::PlayPause);
                    } else if ev.id == self.id_next {
                        out.push(TrayAction::Next);
                    } else if ev.id == self.id_prev {
                        out.push(TrayAction::Prev);
                    } else if ev.id == self.id_show {
                        out.push(TrayAction::ToggleVisible);
                    } else if ev.id == self.id_quit {
                        out.push(TrayAction::Quit);
                    } else {
                        debug!("Ignoring unrecognized system tray MenuId: {:?}", ev.id);
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if self.tray.is_some() {
                        warn!("System tray MenuEvent receiver disconnected");
                    }
                    break;
                }
            }
        }
        loop {
            match TrayIconEvent::receiver().try_recv() {
                Ok(ev) => match ev {
                    TrayIconEvent::DoubleClick {
                        button: MouseButton::Left,
                        ..
                    } => out.push(TrayAction::ToggleVisible),
                    TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } => out.push(TrayAction::ToggleVisible),
                    _ => {}
                },
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if self.tray.is_some() {
                        warn!("System tray icon event receiver disconnected");
                    }
                    break;
                }
            }
        }
        out
    }
}

impl Default for SystemTray {
    fn default() -> Self {
        Self::new()
    }
}

fn build_tray_cassette_icon(accent_rgb: [u8; 3]) -> Result<Icon, String> {
    let size = 32_u32;
    let rgba = build_cassette_icon_rgba(accent_rgb, size);
    Icon::from_rgba(rgba, size, size).map_err(|e| e.to_string())
}

