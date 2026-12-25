use crossbeam_channel::{Receiver, unbounded};
use eframe::egui::{self, Pos2};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OsDroppedUrl {
    pub(crate) url: String,
    pub(crate) title: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct OsDropFrame {
    pub(crate) hovered: bool,
    pub(crate) cursor_pos: Option<Pos2>,
    pub(crate) dropped_paths: Vec<PathBuf>,
    pub(crate) dropped_urls: Vec<OsDroppedUrl>,
}

impl OsDropFrame {
    pub(crate) fn has_drops(&self) -> bool {
        !self.dropped_paths.is_empty() || !self.dropped_urls.is_empty()
    }
}

#[derive(Debug, Clone)]
struct OsDropEvent {
    client_px: [f32; 2],
    paths: Vec<PathBuf>,
    urls: Vec<OsDroppedUrl>,
}

#[derive(Default)]
struct OsDropHoverState {
    client_px: Option<[f32; 2]>,
}

pub(crate) struct OsDropController {
    hover: Arc<Mutex<OsDropHoverState>>,
    rx: Receiver<OsDropEvent>,
    #[cfg(windows)]
    hwnd_raw: Option<isize>,
}

impl Default for OsDropController {
    fn default() -> Self {
        let (_tx, rx) = unbounded();
        Self {
            hover: Arc::new(Mutex::new(OsDropHoverState::default())),
            rx,
            #[cfg(windows)]
            hwnd_raw: None,
        }
    }
}

impl OsDropController {
    pub(crate) fn attach(cc: &eframe::CreationContext<'_>) -> Self {
        let (tx, rx) = unbounded();
        let hover = Arc::new(Mutex::new(OsDropHoverState::default()));

        #[cfg(windows)]
        let hwnd_raw = win32::install_drop_target(cc, Arc::clone(&hover), tx);

        #[cfg(not(windows))]
        let _ = cc;

        Self {
            hover,
            rx,
            #[cfg(windows)]
            hwnd_raw,
        }
    }

    pub(crate) fn poll(&self, ctx: &egui::Context) -> OsDropFrame {
        let ppp = ctx.pixels_per_point().max(0.1);
        let mut frame = OsDropFrame::default();

        if let Ok(guard) = self.hover.lock()
            && let Some([x, y]) = guard.client_px
        {
            frame.hovered = true;
            frame.cursor_pos = Some(Pos2::new(x / ppp, y / ppp));
        }

        let mut drop_pos: Option<Pos2> = None;
        while let Ok(ev) = self.rx.try_recv() {
            drop_pos = Some(Pos2::new(ev.client_px[0] / ppp, ev.client_px[1] / ppp));
            split_paths_and_shortcut_urls(
                ev.paths,
                &mut frame.dropped_paths,
                &mut frame.dropped_urls,
            );
            for u in ev.urls {
                push_unique_url(&mut frame.dropped_urls, u);
            }
        }
        if let Some(pos) = drop_pos {
            frame.cursor_pos = Some(pos);
        }

        // Merge with egui's raw drag-and-drop input so non-Windows targets (and tests) work seamlessly.
        let (raw_hovered, raw_paths, raw_pointer) = ctx.input(|i| {
            let hovered = !i.raw.hovered_files.is_empty();
            let paths: Vec<PathBuf> = i
                .raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect();
            (hovered, paths, i.pointer.latest_pos())
        });
        if raw_hovered {
            frame.hovered = true;
        }
        if !raw_paths.is_empty() {
            split_paths_and_shortcut_urls(
                raw_paths,
                &mut frame.dropped_paths,
                &mut frame.dropped_urls,
            );
        }
        if frame.cursor_pos.is_none() {
            frame.cursor_pos = raw_pointer;
        }
        frame
    }
}

impl Drop for OsDropController {
    fn drop(&mut self) {
        #[cfg(windows)]
        if let Some(hwnd) = self.hwnd_raw.take() {
            win32::uninstall_drop_target(hwnd);
        }
    }
}

fn push_unique_url(out: &mut Vec<OsDroppedUrl>, item: OsDroppedUrl) {
    let trimmed = item.url.trim();
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return;
    }
    if !out.iter().any(|existing| existing.url == trimmed) {
        out.push(OsDroppedUrl {
            url: trimmed.to_string(),
            title: item
                .title
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty()),
        });
    }
}

fn split_paths_and_shortcut_urls(
    raw_paths: Vec<PathBuf>,
    out_paths: &mut Vec<PathBuf>,
    out_urls: &mut Vec<OsDroppedUrl>,
) {
    for p in raw_paths {
        let is_url_file = p.is_file()
            && p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("url"));
        if is_url_file && let Some(url) = parse_internet_shortcut_file(&p) {
            let title = p
                .file_stem()
                .and_then(|s| s.to_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            push_unique_url(out_urls, OsDroppedUrl { url, title });
        } else if !out_paths.contains(&p) {
            out_paths.push(p);
        }
    }
}

pub(crate) fn parse_internet_shortcut_file(path: &Path) -> Option<String> {
    let body = std::fs::read_to_string(path).ok()?;
    parse_internet_shortcut_str(&body)
}

fn parse_internet_shortcut_str(body: &str) -> Option<String> {
    for line in body.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed
            .strip_prefix("URL=")
            .or_else(|| trimmed.strip_prefix("url="))
        {
            let url = rest.trim();
            if url.starts_with("http://") || url.starts_with("https://") {
                return Some(url.to_string());
            }
        }
    }
    None
}

fn extract_urls_from_text(text: &str) -> Vec<OsDroppedUrl> {
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            let url = trimmed.split_whitespace().next().unwrap_or(trimmed);
            push_unique_url(
                &mut out,
                OsDroppedUrl {
                    url: url.to_string(),
                    title: None,
                },
            );
        }
    }
    out
}

fn parse_moz_url(text: &str) -> Option<OsDroppedUrl> {
    let mut lines = text.lines().map(str::trim);
    let url = lines.next()?;
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return None;
    }
    let title = lines
        .next()
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    Some(OsDroppedUrl {
        url: url.to_string(),
        title,
    })
}

#[cfg(windows)]
mod win32 {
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
                let _ = ScreenToClient(self.hwnd, &mut client);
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
                let mut medium: STGMEDIUM = data.GetData(&fmt).ok()?;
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
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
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
                let Ok(mut medium) = data.GetData(&fmt) else {
                    return paths;
                };
                let hdrop = HDROP(medium.u.hGlobal.0);
                let count = DragQueryFileW(hdrop, u32::MAX, None);
                for idx in 0..count {
                    let len = DragQueryFileW(hdrop, idx, None);
                    if len == 0 {
                        continue;
                    }
                    let mut buf = vec![0u16; (len as usize) + 1];
                    let written = DragQueryFileW(hdrop, idx, Some(&mut buf));
                    if written > 0 {
                        let s = String::from_utf16_lossy(&buf[..written as usize]);
                        paths.push(PathBuf::from(s));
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
                    let _ = self.tx.send(OsDropEvent {
                        client_px: pos,
                        paths,
                        urls,
                    });
                    self.egui_ctx.request_repaint();
                }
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
        let fmt_inet_url_a = unsafe { RegisterClipboardFormatW(w!("UniformResourceLocator")) } as u16;
        let fmt_moz_url = unsafe { RegisterClipboardFormatW(w!("text/x-moz-url")) } as u16;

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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_windows_url_shortcut_and_moz_url() {
        let ini = "[InternetShortcut]\r\nURL=https://www.youtube.com/watch?v=dQw4w9WgXcQ\r\n";
        assert_eq!(
            parse_internet_shortcut_str(ini).as_deref(),
            Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ")
        );

        let moz = "https://youtu.be/s_h3Pd3h_BE\nOTYKEN - STORM";
        let parsed = parse_moz_url(moz).unwrap();
        assert_eq!(parsed.url, "https://youtu.be/s_h3Pd3h_BE");
        assert_eq!(parsed.title.as_deref(), Some("OTYKEN - STORM"));
    }

    #[test]
    fn extracts_only_valid_http_urls_from_text() {
        let sample = "not a url\nhttps://www.youtube.com/watch?v=abc123\nhttps://www.youtube.com/watch?v=abc123\nhttp://stream.example.com:8000/live\n";
        let urls = extract_urls_from_text(sample);
        assert_eq!(urls.len(), 2);
        assert_eq!(urls[0].url, "https://www.youtube.com/watch?v=abc123");
        assert_eq!(urls[1].url, "http://stream.example.com:8000/live");
    }
}

