use super::ThemeConfig;
use rack_ui::{CustomPalette, mix_rgb};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};
use tracing::{debug, warn};

const POLL_INTERVAL: Duration = Duration::from_millis(750);

/// Default Noctalia output path (`$XDG_CONFIG_HOME/sonde/noctalia-theme.json`
/// or `$HOME/.config/sonde/noctalia-theme.json`).
pub fn default_noctalia_theme_path() -> Option<PathBuf> {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(xdg).join("sonde").join("noctalia-theme.json"));
    }
    if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
        return Some(
            PathBuf::from(home)
                .join(".config")
                .join("sonde")
                .join("noctalia-theme.json"),
        );
    }
    None
}

pub fn effective_noctalia_path(cfg: &ThemeConfig) -> Option<PathBuf> {
    cfg.noctalia_path
        .as_ref()
        .filter(|p| !p.as_os_str().is_empty())
        .cloned()
        .or_else(default_noctalia_theme_path)
}

/// JSON schema emitted by the Noctalia Shell template (`packaging/linux/noctalia/sonde.json.template`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct NoctaliaThemeFile {
    pub mode: Option<String>,
    pub surface: Option<String>,
    pub surface_dim: Option<String>,
    pub surface_container_lowest: Option<String>,
    pub surface_container_low: Option<String>,
    pub surface_container: Option<String>,
    pub surface_container_high: Option<String>,
    pub surface_container_highest: Option<String>,
    pub on_surface: Option<String>,
    pub on_surface_variant: Option<String>,
    pub outline_variant: Option<String>,
    pub primary: Option<String>,
    pub secondary: Option<String>,
    pub tertiary: Option<String>,
    pub error: Option<String>,
}

fn parse_hex_rgb(raw: &str) -> Result<[u8; 3], String> {
    let s = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    if s.len() != 6 || !s.is_ascii() {
        return Err(format!("invalid hex color '{raw}' (expected #RRGGBB)"));
    }
    let r = u8::from_str_radix(&s[0..2], 16)
        .map_err(|_| format!("invalid hex color '{raw}'"))?;
    let g = u8::from_str_radix(&s[2..4], 16)
        .map_err(|_| format!("invalid hex color '{raw}'"))?;
    let b = u8::from_str_radix(&s[4..6], 16)
        .map_err(|_| format!("invalid hex color '{raw}'"))?;
    Ok([r, g, b])
}

fn parse_opt_hex(field: &str, raw: Option<&str>) -> Result<Option<[u8; 3]>, String> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(v) => parse_hex_rgb(v)
            .map(Some)
            .map_err(|e| format!("field '{field}': {e}")),
        None => Ok(None),
    }
}

fn relative_luma(c: [u8; 3]) -> f32 {
    (0.2126 * c[0] as f32 + 0.7152 * c[1] as f32 + 0.0722 * c[2] as f32) / 255.0
}

impl NoctaliaThemeFile {
    pub fn from_json(json: &str) -> Result<Self, String> {
        serde_json::from_str::<Self>(json).map_err(|e| format!("invalid Noctalia JSON: {e}"))
    }

    pub fn to_custom_palette(
        &self,
        follow_mode: bool,
        fallback_is_dark: bool,
    ) -> Result<CustomPalette, String> {
        let surface = parse_opt_hex("surface", self.surface.as_deref())?
            .ok_or_else(|| "missing required field 'surface'".to_string())?;
        let on_surface = parse_opt_hex("on_surface", self.on_surface.as_deref())?
            .ok_or_else(|| "missing required field 'on_surface'".to_string())?;
        let accent = parse_opt_hex("primary", self.primary.as_deref())?
            .ok_or_else(|| "missing required field 'primary'".to_string())?;

        let is_dark = if follow_mode {
            match self.mode.as_deref().map(|s| s.trim().to_ascii_lowercase()).as_deref() {
                Some("dark") => true,
                Some("light") => false,
                _ => relative_luma(surface) < 0.5,
            }
        } else {
            fallback_is_dark
        };

        let tint_anchor = if is_dark { [255, 255, 255] } else { [0, 0, 0] };
        let bg_canvas = parse_opt_hex("surface_dim", self.surface_dim.as_deref())?
            .or(parse_opt_hex(
                "surface_container_lowest",
                self.surface_container_lowest.as_deref(),
            )?)
            .unwrap_or_else(|| mix_rgb(surface, if is_dark { [0, 0, 0] } else { [240, 240, 245] }, 0.25));
        let bg_surface = parse_opt_hex("surface_container_low", self.surface_container_low.as_deref())?
            .unwrap_or(surface);
        let bg_elevated = parse_opt_hex("surface_container", self.surface_container.as_deref())?
            .unwrap_or_else(|| mix_rgb(bg_surface, tint_anchor, if is_dark { 0.05 } else { 0.03 }));
        let bg_header = bg_canvas;
        let bg_input = parse_opt_hex("surface_container_high", self.surface_container_high.as_deref())?
            .unwrap_or_else(|| mix_rgb(bg_elevated, tint_anchor, if is_dark { 0.05 } else { 0.02 }));
        let bg_hover = parse_opt_hex(
            "surface_container_highest",
            self.surface_container_highest.as_deref(),
        )?
        .unwrap_or_else(|| mix_rgb(bg_input, tint_anchor, if is_dark { 0.08 } else { 0.05 }));
        let bg_active = mix_rgb(bg_hover, accent, 0.18);
        let row_alt = mix_rgb(bg_surface, bg_elevated, 0.6);
        let border_subtle = parse_opt_hex("outline_variant", self.outline_variant.as_deref())?
            .unwrap_or_else(|| mix_rgb(bg_surface, on_surface, 0.18));
        let text_muted = parse_opt_hex("on_surface_variant", self.on_surface_variant.as_deref())?
            .unwrap_or_else(|| mix_rgb(on_surface, bg_surface, 0.35));

        let tertiary = parse_opt_hex("tertiary", self.tertiary.as_deref())?;
        let secondary = parse_opt_hex("secondary", self.secondary.as_deref())?;
        let error = parse_opt_hex("error", self.error.as_deref())?;

        let success = tertiary.unwrap_or(if is_dark { [96, 172, 124] } else { [28, 158, 92] });
        let warn = secondary.unwrap_or(if is_dark { [212, 161, 74] } else { [206, 132, 18] });
        let danger = error.unwrap_or(if is_dark { [206, 94, 94] } else { [206, 56, 68] });

        Ok(CustomPalette {
            is_dark,
            bg_canvas,
            bg_surface,
            bg_elevated,
            bg_header,
            bg_input,
            bg_hover,
            bg_active,
            row_alt,
            border_subtle,
            text_primary: on_surface,
            text_muted,
            accent,
            success,
            warn,
            danger,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum NoctaliaLoadStatus {
    #[default]
    Disabled,
    Loaded(PathBuf),
    Missing(PathBuf),
    Error(PathBuf, String),
    NoPath,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileStamp {
    path: PathBuf,
    modified: Option<SystemTime>,
    len: u64,
}

/// Lightweight polling watcher for the Noctalia JSON theme file.
/// Polling handles atomic renames and symlink swaps cleanly with zero extra crate deps.
#[derive(Default)]
pub(crate) struct NoctaliaWatcher {
    palette: Option<CustomPalette>,
    status: NoctaliaLoadStatus,
    last_stamp: Option<FileStamp>,
    last_follow_mode: bool,
    last_fallback_is_dark: bool,
    last_poll_at: Option<Instant>,
}

impl NoctaliaWatcher {
    pub(crate) fn palette(&self) -> Option<&CustomPalette> {
        self.palette.as_ref()
    }

    pub(crate) fn status(&self) -> &NoctaliaLoadStatus {
        &self.status
    }

    pub(crate) fn clear(&mut self) -> bool {
        let had_palette = self.palette.take().is_some();
        self.status = NoctaliaLoadStatus::Disabled;
        self.last_stamp = None;
        self.last_poll_at = None;
        had_palette
    }

    pub(crate) fn reload_now(&mut self, cfg: &ThemeConfig) -> bool {
        self.last_poll_at = None;
        self.last_stamp = None;
        self.sync_internal(cfg, Instant::now(), true)
    }

    pub(crate) fn sync(&mut self, cfg: &ThemeConfig, now: Instant) -> bool {
        self.sync_internal(cfg, now, false)
    }

    fn sync_internal(&mut self, cfg: &ThemeConfig, now: Instant, force: bool) -> bool {
        if !cfg.noctalia_enabled {
            return self.clear();
        }
        let fallback_is_dark = cfg.preset.to_rack().is_dark();
        let mode_setting_changed = self.last_follow_mode != cfg.noctalia_follow_mode
            || self.last_fallback_is_dark != fallback_is_dark;
        if !force
            && !mode_setting_changed
            && let Some(prev) = self.last_poll_at
            && now.saturating_duration_since(prev) < POLL_INTERVAL
        {
            return false;
        }
        self.last_poll_at = Some(now);
        self.last_follow_mode = cfg.noctalia_follow_mode;
        self.last_fallback_is_dark = fallback_is_dark;

        let Some(path) = effective_noctalia_path(cfg) else {
            let changed = self.palette.take().is_some();
            self.status = NoctaliaLoadStatus::NoPath;
            self.last_stamp = None;
            return changed;
        };

        let meta = match std::fs::metadata(&path) {
            Ok(m) => m,
            Err(_) => {
                let changed = self.palette.take().is_some();
                self.status = NoctaliaLoadStatus::Missing(path);
                self.last_stamp = None;
                return changed;
            }
        };

        let stamp = FileStamp {
            path: path.clone(),
            modified: meta.modified().ok(),
            len: meta.len(),
        };
        if !force && !mode_setting_changed && self.last_stamp.as_ref() == Some(&stamp) {
            return false;
        }
        self.last_stamp = Some(stamp);

        self.load_from_path(&path, cfg.noctalia_follow_mode, fallback_is_dark)
    }

    fn load_from_path(
        &mut self,
        path: &Path,
        follow_mode: bool,
        fallback_is_dark: bool,
    ) -> bool {
        let content = match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) => {
                let msg = format!("read error: {e}");
                warn!("Failed reading Noctalia theme {}: {msg}", path.display());
                let changed = self.palette.take().is_some();
                self.status = NoctaliaLoadStatus::Error(path.to_path_buf(), msg);
                return changed;
            }
        };
        match NoctaliaThemeFile::from_json(&content)
            .and_then(|f| f.to_custom_palette(follow_mode, fallback_is_dark))
        {
            Ok(new_pal) => {
                let changed = self.palette != Some(new_pal);
                if changed {
                    debug!("Loaded Noctalia theme from {}", path.display());
                }
                self.palette = Some(new_pal);
                self.status = NoctaliaLoadStatus::Loaded(path.to_path_buf());
                changed
            }
            Err(msg) => {
                warn!("Failed parsing Noctalia theme {}: {msg}", path.display());
                let changed = self.palette.take().is_some();
                self.status = NoctaliaLoadStatus::Error(path.to_path_buf(), msg);
                changed
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_noctalia_json_and_respects_follow_mode() {
        let json = r##"{
            "mode": "light",
            "surface": "#f7f9fc",
            "surface_container": "#edf1f7",
            "on_surface": "#181c22",
            "on_surface_variant": "#586070",
            "outline_variant": "#cfd6e2",
            "primary": "#3366cc",
            "secondary": "#b57c18",
            "tertiary": "#248f5a",
            "error": "#c43844"
        }"##;
        let parsed = NoctaliaThemeFile::from_json(json).expect("valid json");

        let p_follow = parsed.to_custom_palette(true, true).expect("palette");
        assert!(!p_follow.is_dark);
        assert_eq!(p_follow.bg_surface, [0xf7, 0xf9, 0xfc]);
        assert_eq!(p_follow.accent, [0x33, 0x66, 0xcc]);

        let p_no_follow = parsed.to_custom_palette(false, true).expect("palette");
        assert!(p_no_follow.is_dark);
    }

    #[test]
    fn minimal_palette_derives_missing_slots_and_rejects_bad_hex() {
        let minimal = NoctaliaThemeFile::from_json(
            r##"{"surface": "#121318", "on_surface": "#eceff4", "primary": "88c0d0"}"##,
        )
        .unwrap();
        let pal = minimal.to_custom_palette(true, false).unwrap();
        assert!(pal.is_dark);
        assert_eq!(pal.accent, [0x88, 0xc0, 0xd0]);
        assert_ne!(pal.bg_surface, pal.bg_elevated);
        assert_ne!(pal.bg_surface, pal.bg_canvas);

        let bad = NoctaliaThemeFile::from_json(
            r##"{"surface": "#zzzzzz", "on_surface": "#ffffff", "primary": "#000000"}"##,
        )
        .unwrap();
        assert!(bad.to_custom_palette(true, true).is_err());
    }

    #[test]
    fn watcher_loads_and_reloads_on_file_update() {
        let dir = std::env::temp_dir().join(format!(
            "sonde_noctalia_test_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("noctalia-theme.json");
        std::fs::write(
            &path,
            r##"{"mode":"dark","surface":"#101218","on_surface":"#eef0f6","primary":"#4488ff"}"##,
        )
        .unwrap();

        let cfg = ThemeConfig {
            noctalia_enabled: true,
            noctalia_path: Some(path.clone()),
            noctalia_follow_mode: true,
            ..Default::default()
        };
        let mut w = NoctaliaWatcher::default();
        assert!(w.sync(&cfg, Instant::now()));
        assert_eq!(w.palette().unwrap().accent, [0x44, 0x88, 0xff]);
        assert!(matches!(w.status(), NoctaliaLoadStatus::Loaded(_)));

        std::fs::write(
            &path,
            r##"{"mode":"dark","surface":"#101218","on_surface":"#eef0f6","primary":"#ff5577"}"##,
        )
        .unwrap();
        assert!(w.reload_now(&cfg));
        assert_eq!(w.palette().unwrap().accent, [0xff, 0x55, 0x77]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
