use super::{
    OsDropEvent, OsDropHoverState, OsDroppedUrl, extract_urls_from_text, parse_moz_url,
    push_unique_url,
};
use crossbeam_channel::Sender;
use eframe::egui;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::cell::Cell;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tracing::{debug, warn};
use windows::Win32::Foundation::{HWND, POINT, POINTL};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::{
    DVASPECT_CONTENT, FORMATETC, IDataObject, STGMEDIUM, TYMED_HGLOBAL,
};
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{
    CF_HDROP, CF_TEXT, CF_UNICODETEXT, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK,
    DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium,
    RevokeDragDrop,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::core::{Ref, Result as WinResult, implement, w};

#[implement(IDropTarget)]
struct KassetteDropTarget {
    hwnd: HWND,
    egui_ctx: egui::Context,
    hover: Arc<Mutex<OsDropHoverState>>,
    tx: Sender<OsDropEvent>,
    fmt_inet_url_w: u16,
    fmt_inet_url_a: u16,
    fmt_moz_url: u16,
    cached_effect: Cell<DROPEFFECT>,
}

impl KassetteDropTarget {
    fn client_px(&self, pt: POINTL) -> [f32; 2] {
        let mut client = POINT { x: pt.x, y: pt.y };
        unsafe {
            if !ScreenToClient(self.hwnd, &mut client).as_bool() {
                debug!(
                    "ScreenToClient failed for OLE drop point ({}, {}): {}",
                    pt.x,
                    pt.y,
                    windows::core::Error::from_thread()
                );
            }
        }
        [client.x as f32, client.y as f32]
    }

    fn set_hover(&self, pos: Option<[f32; 2]>) {
        if let Ok(mut g) = self.hover.lock() {
            g.client_px = pos;
        }
        self.egui_ctx.request_repaint();
    }

    fn choose_effect(&self, allowed: DROPEFFECT, prefer_link: bool) -> DROPEFFECT {
        if prefer_link {
            if (allowed & DROPEFFECT_LINK) != DROPEFFECT_NONE {
                return DROPEFFECT_LINK;
            }
            if (allowed & DROPEFFECT_COPY) != DROPEFFECT_NONE {
                return DROPEFFECT_COPY;
            }
        } else {
            if (allowed & DROPEFFECT_COPY) != DROPEFFECT_NONE {
                return DROPEFFECT_COPY;
            }
            if (allowed & DROPEFFECT_LINK) != DROPEFFECT_NONE {
                return DROPEFFECT_LINK;
            }
        }
        DROPEFFECT_NONE
    }

    fn has_format(&self, data: &IDataObject, cf: u16) -> bool {
        let fmt = FORMATETC {
            cfFormat: cf,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        unsafe { data.QueryGetData(&fmt).is_ok() }
    }

    fn read_hglobal_bytes(&self, data: &IDataObject, cf: u16) -> Option<Vec<u8>> {
        let fmt = FORMATETC {
            cfFormat: cf,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        unsafe {
            let mut medium: STGMEDIUM = match data.GetData(&fmt) {
                Ok(m) => m,
                Err(e) => {
                    debug!("OLE GetData(cf={cf}) failed: {e}");
                    return None;
                }
            };
            let hglobal = medium.u.hGlobal;
            let size = GlobalSize(hglobal);
            let ptr = GlobalLock(hglobal);
            let bytes = if !ptr.is_null() && size > 0 {
                Some(std::slice::from_raw_parts(ptr as *const u8, size).to_vec())
            } else {
                None
            };
            if !ptr.is_null() {
                let _ = GlobalUnlock(hglobal);
            }
            ReleaseStgMedium(&mut medium);
            bytes
        }
    }

    fn read_utf16_str(&self, data: &IDataObject, cf: u16) -> Option<String> {
        let bytes = self.read_hglobal_bytes(data, cf)?;
        let u16_slice: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .take_while(|&w| w != 0)
            .collect();
        (!u16_slice.is_empty()).then(|| String::from_utf16_lossy(&u16_slice))
    }

    fn read_ansi_str(&self, data: &IDataObject, cf: u16) -> Option<String> {
        let bytes = self.read_hglobal_bytes(data, cf)?;
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        (!bytes[..end].is_empty()).then(|| String::from_utf8_lossy(&bytes[..end]).into_owned())
    }

    fn read_hdrop_paths(&self, data: &IDataObject) -> Vec<PathBuf> {
        let fmt = FORMATETC {
            cfFormat: CF_HDROP.0,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        let mut paths = Vec::new();
        unsafe {
            let mut medium: STGMEDIUM = match data.GetData(&fmt) {
                Ok(m) => m,
                Err(e) => {
                    warn!("OLE GetData(CF_HDROP) failed during drop: {e}");
                    return paths;
                }
            };
            let hdrop = HDROP(medium.u.hGlobal.0);
            let count = DragQueryFileW(hdrop, u32::MAX, None);
            for idx in 0..count {
                let len = DragQueryFileW(hdrop, idx, None);
                if len == 0 {
                    warn!("DragQueryFileW returned 0 length for drop item #{idx}");
                    continue;
                }
                let mut buf = vec![0u16; (len as usize) + 1];
                let written = DragQueryFileW(hdrop, idx, Some(&mut buf));
                if written > 0 {
                    let s = String::from_utf16_lossy(&buf[..written as usize]);
                    paths.push(PathBuf::from(s));
                } else {
                    warn!("DragQueryFileW failed copying path for drop item #{idx}");
                }
            }
            ReleaseStgMedium(&mut medium);
        }
        paths
    }

    fn read_urls(&self, data: &IDataObject) -> Vec<OsDroppedUrl> {
        let mut urls = Vec::new();
        if self.fmt_moz_url != 0
            && let Some(text) = self.read_utf16_str(data, self.fmt_moz_url)
            && let Some(item) = parse_moz_url(&text)
        {
            push_unique_url(&mut urls, item);
        }
        if self.fmt_inet_url_w != 0
            && let Some(text) = self.read_utf16_str(data, self.fmt_inet_url_w)
        {
            for item in extract_urls_from_text(&text) {
                push_unique_url(&mut urls, item);
            }
        }
        if self.fmt_inet_url_a != 0
            && let Some(text) = self.read_ansi_str(data, self.fmt_inet_url_a)
        {
            for item in extract_urls_from_text(&text) {
                push_unique_url(&mut urls, item);
            }
        }
        if urls.is_empty()
            && let Some(text) = self.read_utf16_str(data, CF_UNICODETEXT.0)
        {
            for item in extract_urls_from_text(&text) {
                push_unique_url(&mut urls, item);
            }
        }
        if urls.is_empty()
            && let Some(text) = self.read_ansi_str(data, CF_TEXT.0)
        {
            for item in extract_urls_from_text(&text) {
                push_unique_url(&mut urls, item);
            }
        }
        urls
    }

    fn evaluate_effect(&self, data: &IDataObject, allowed: DROPEFFECT) -> DROPEFFECT {
        if self.has_format(data, CF_HDROP.0) {
            return self.choose_effect(allowed, false);
        }
        let has_url_fmt = (self.fmt_inet_url_w != 0 && self.has_format(data, self.fmt_inet_url_w))
            || (self.fmt_inet_url_a != 0 && self.has_format(data, self.fmt_inet_url_a))
            || (self.fmt_moz_url != 0 && self.has_format(data, self.fmt_moz_url));
        if has_url_fmt {
            return self.choose_effect(allowed, true);
        }
        if !self.read_urls(data).is_empty() {
            return self.choose_effect(allowed, true);
        }
        DROPEFFECT_NONE
    }
}

impl IDropTarget_Impl for KassetteDropTarget_Impl {
    fn DragEnter(
        &self,
        pdataobj: Ref<'_, IDataObject>,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> WinResult<()> {
        let allowed = if pdweffect.is_null() {
            DROPEFFECT_COPY | DROPEFFECT_LINK
        } else {
            unsafe { *pdweffect }
        };
        let effect = match pdataobj.as_ref() {
            Some(data) => self.evaluate_effect(data, allowed),
            None => DROPEFFECT_NONE,
        };
        self.cached_effect.set(effect);
        if !pdweffect.is_null() {
            unsafe {
                *pdweffect = effect;
            }
        }
        if effect != DROPEFFECT_NONE {
            self.set_hover(Some(self.client_px(*pt)));
        } else {
            self.set_hover(None);
        }
        Ok(())
    }

    fn DragOver(
        &self,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> WinResult<()> {
        let effect = self.cached_effect.get();
        if !pdweffect.is_null() {
            unsafe {
                *pdweffect = effect;
            }
        }
        if effect != DROPEFFECT_NONE {
            self.set_hover(Some(self.client_px(*pt)));
        }
        Ok(())
    }

    fn DragLeave(&self) -> WinResult<()> {
        self.cached_effect.set(DROPEFFECT_NONE);
        self.set_hover(None);
        Ok(())
    }

    fn Drop(
        &self,
        pdataobj: Ref<'_, IDataObject>,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> WinResult<()> {
        let pos = self.client_px(*pt);
        self.cached_effect.set(DROPEFFECT_NONE);
        self.set_hover(None);

        let mut effect = DROPEFFECT_NONE;
        if let Some(data) = pdataobj.as_ref() {
            let paths = self.read_hdrop_paths(data);
            let urls = self.read_urls(data);
            if !paths.is_empty() || !urls.is_empty() {
                let allowed = if pdweffect.is_null() {
                    DROPEFFECT_COPY | DROPEFFECT_LINK
                } else {
                    unsafe { *pdweffect }
                };
                effect = self.choose_effect(allowed, paths.is_empty());
                if let Err(e) = self.tx.send(OsDropEvent {
                    client_px: pos,
                    paths,
                    urls,
                }) {
                    warn!("Failed to forward OS drop event (UI receiver closed): {e}");
                }
                self.egui_ctx.request_repaint();
            } else {
                debug!("OLE Drop ignored: no paths or URLs could be extracted from data object");
            }
        } else {
            debug!("OLE Drop ignored: null IDataObject");
        }
        if !pdweffect.is_null() {
            unsafe {
                *pdweffect = effect;
            }
        }
        Ok(())
    }
}

pub(super) fn install_drop_target(
    cc: &eframe::CreationContext<'_>,
    hover: Arc<Mutex<OsDropHoverState>>,
    tx: Sender<OsDropEvent>,
) -> Option<isize> {
    let handle = match cc.window_handle() {
        Ok(h) => h,
        Err(e) => {
            warn!("Window handle unavailable for OLE drag-and-drop: {e}");
            return None;
        }
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return None;
    };
    let hwnd = HWND(win32.hwnd.get() as *mut c_void);

    let fmt_inet_url_w = unsafe { RegisterClipboardFormatW(w!("UniformResourceLocatorW")) } as u16;
    if fmt_inet_url_w == 0 {
        warn!(
            "RegisterClipboardFormatW(UniformResourceLocatorW) failed: {}",
            windows::core::Error::from_thread()
        );
    }
    let fmt_inet_url_a = unsafe { RegisterClipboardFormatW(w!("UniformResourceLocator")) } as u16;
    if fmt_inet_url_a == 0 {
        warn!(
            "RegisterClipboardFormatW(UniformResourceLocator) failed: {}",
            windows::core::Error::from_thread()
        );
    }
    let fmt_moz_url = unsafe { RegisterClipboardFormatW(w!("text/x-moz-url")) } as u16;
    if fmt_moz_url == 0 {
        warn!(
            "RegisterClipboardFormatW(text/x-moz-url) failed: {}",
            windows::core::Error::from_thread()
        );
    }

    let target: IDropTarget = KassetteDropTarget {
        hwnd,
        egui_ctx: cc.egui_ctx.clone(),
        hover,
        tx,
        fmt_inet_url_w,
        fmt_inet_url_a,
        fmt_moz_url,
        cached_effect: Cell::new(DROPEFFECT_NONE),
    }
    .into();

    unsafe {
        let _ = RevokeDragDrop(hwnd);
        if let Err(e) = RegisterDragDrop(hwnd, &target) {
            warn!("Failed to register OLE drop target for URL/folder drops: {e}");
            return None;
        }
    }
    debug!("Registered Windows OLE IDropTarget for files, folders, and browser URLs");
    Some(win32.hwnd.get())
}

pub(super) fn uninstall_drop_target(hwnd_raw: isize) {
    let hwnd = HWND(hwnd_raw as *mut c_void);
    unsafe {
        let _ = RevokeDragDrop(hwnd);
    }
}

