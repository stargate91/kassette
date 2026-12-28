#[cfg(windows)]
mod win32;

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
pub(super) struct OsDropEvent {
    client_px: [f32; 2],
    paths: Vec<PathBuf>,
    urls: Vec<OsDroppedUrl>,
}

#[derive(Default)]
pub(super) struct OsDropHoverState {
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
        #[cfg(windows)]
        let (tx, rx) = unbounded();
        #[cfg(not(windows))]
        let (_tx, rx) = unbounded();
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

pub(super) fn push_unique_url(out: &mut Vec<OsDroppedUrl>, item: OsDroppedUrl) {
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
        if is_url_file {
            match parse_internet_shortcut_file(&p) {
                Some(url) => {
                    let title = p
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string);
                    push_unique_url(out_urls, OsDroppedUrl { url, title });
                }
                None => {
                    tracing::warn!(
                        "Dropped .url internet shortcut '{}' did not contain a valid URL; ignoring",
                        p.display()
                    );
                }
            }
        } else if !out_paths.contains(&p) {
            out_paths.push(p);
        }
    }
}

pub(crate) fn parse_internet_shortcut_file(path: &Path) -> Option<String> {
    let body = match std::fs::read_to_string(path) {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!("Failed to read dropped .url shortcut '{}': {e}", path.display());
            return None;
        }
    };
    let url = parse_internet_shortcut_str(&body);
    if url.is_none() {
        tracing::debug!(
            "Dropped .url shortcut '{}' did not contain a valid HTTP(S) URL= entry",
            path.display()
        );
    }
    url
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

#[cfg(any(windows, test))]
pub(super) fn extract_urls_from_text(text: &str) -> Vec<OsDroppedUrl> {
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

#[cfg(any(windows, test))]
pub(super) fn parse_moz_url(text: &str) -> Option<OsDroppedUrl> {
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

