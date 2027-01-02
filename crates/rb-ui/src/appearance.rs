use crate::artist_art::ArtistArtState;
use crate::backdrop::BackdropState;
use crate::color_utils::AccentTransition;
use crate::jobs::{self, BgJobMsg};
use crate::theme::noctalia::{NoctaliaLoadStatus, NoctaliaWatcher};
use crate::theme::{ThemeConfig, ThemeTokens, WorkspaceBackdropMode, apply_theme_with_palette};
use crossbeam_channel::Sender;
use eframe::egui::{self, ColorImage};
use rb_core::Track;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Owns theme configuration, resolved palette tokens, accent animation, window icon state, and backdrop.
pub(crate) struct AppearanceRuntime {
    pub(crate) theme: ThemeConfig,
    pub(crate) tokens: ThemeTokens,
    pub(crate) last_effective_accent: [u8; 3],
    pub(crate) accent_transition: AccentTransition,
    pub(crate) window_icon_accent: Option<[u8; 3]>,
    pub(crate) pending_icon_accent: Option<[u8; 3]>,
    pub(crate) adaptive_accent_rgb: Option<[u8; 3]>,
    pub(crate) backdrop: BackdropState,
    pub(crate) backdrop_rendered: bool,
    pub(crate) noctalia: NoctaliaWatcher,
}

impl AppearanceRuntime {
    pub(crate) fn new(ctx: &egui::Context, theme: ThemeConfig) -> Self {
        let mut noctalia = NoctaliaWatcher::default();
        noctalia.sync(&theme, Instant::now());
        let initial_accent = if theme.noctalia_enabled
            && let Some(pal) = noctalia.palette()
        {
            pal.accent
        } else {
            theme.accent_rgb
        };
        let tokens = apply_theme_with_palette(ctx, &theme, Some(initial_accent), noctalia.palette());
        Self {
            theme,
            tokens,
            last_effective_accent: initial_accent,
            accent_transition: AccentTransition::new(initial_accent),
            window_icon_accent: None,
            pending_icon_accent: None,
            adaptive_accent_rgb: None,
            backdrop: BackdropState::default(),
            backdrop_rendered: false,
            noctalia,
        }
    }

    pub(crate) fn noctalia_status(&self) -> &NoctaliaLoadStatus {
        self.noctalia.status()
    }

    pub(crate) fn resolved_effective_accent(&self) -> [u8; 3] {
        let noctalia_accent = self
            .theme
            .noctalia_enabled
            .then(|| self.noctalia.palette().map(|p| p.accent))
            .flatten();
        if self.theme.noctalia_accent_overrides_adaptive
            && let Some(rgb) = noctalia_accent
        {
            return rgb;
        }
        if self.theme.adaptive_accent
            && let Some(rgb) = self.adaptive_accent_rgb
        {
            return rgb;
        }
        if self.theme.accent_from_background
            && matches!(
                self.theme.background_mode,
                WorkspaceBackdropMode::CustomImage | WorkspaceBackdropMode::ArtistArt
            )
            && let Some(rgb) = self.backdrop.background_accent_rgb
        {
            return rgb;
        }
        if let Some(rgb) = noctalia_accent {
            return rgb;
        }
        self.theme.accent_rgb
    }

    pub(crate) fn refresh_theme_immediate(&mut self, ctx: &egui::Context) {
        self.noctalia.sync(&self.theme, Instant::now());
        let eff = self.resolved_effective_accent();
        self.last_effective_accent = eff;
        self.accent_transition.snap(eff);
        self.tokens =
            apply_theme_with_palette(ctx, &self.theme, Some(eff), self.noctalia.palette());
    }

    pub(crate) fn reload_noctalia_now(&mut self, ctx: &egui::Context) {
        self.noctalia.reload_now(&self.theme);
        let eff = self.resolved_effective_accent();
        self.last_effective_accent = eff;
        self.accent_transition.snap(eff);
        self.tokens =
            apply_theme_with_palette(ctx, &self.theme, Some(eff), self.noctalia.palette());
    }

    pub(crate) fn on_backdrop_loaded(
        &mut self,
        ctx: &egui::Context,
        generation: u64,
        image: Option<ColorImage>,
        ambient_image: Option<ColorImage>,
        accent_rgb: Option<[u8; 3]>,
        focus: [f32; 2],
    ) {
        self.backdrop
            .on_loaded(ctx, generation, image, ambient_image, accent_rgb, focus);
        let eff = self.resolved_effective_accent();
        self.last_effective_accent = eff;
        self.tokens =
            apply_theme_with_palette(ctx, &self.theme, Some(eff), self.noctalia.palette());
    }

    pub(crate) fn sync_frame(
        &mut self,
        ctx: &egui::Context,
        playing_track: Option<&Track>,
        artist_art: &mut ArtistArtState,
        bg_tx: &Sender<BgJobMsg>,
    ) -> (ThemeTokens, [u8; 3]) {
        self.backdrop
            .sync(ctx, &self.theme, playing_track, artist_art, bg_tx);

        let noctalia_changed = self.noctalia.sync(&self.theme, Instant::now());
        if self.theme.noctalia_enabled {
            ctx.request_repaint_after(Duration::from_millis(1000));
        }

        let target_accent = self.resolved_effective_accent();
        let (effective_accent, accent_animating) =
            self.accent_transition.step(target_accent, Instant::now());
        if noctalia_changed || effective_accent != self.last_effective_accent {
            self.last_effective_accent = effective_accent;
            self.tokens = apply_theme_with_palette(
                ctx,
                &self.theme,
                Some(effective_accent),
                self.noctalia.palette(),
            );
        }
        if accent_animating {
            ctx.request_repaint();
        }
        if self.window_icon_accent != Some(target_accent)
            && self.pending_icon_accent != Some(target_accent)
        {
            self.pending_icon_accent = Some(target_accent);
            jobs::spawn_build_accent_icons(target_accent, bg_tx.clone());
        }
        (self.tokens, effective_accent)
    }

    pub(crate) fn effective_artist_art_folder(&self, db_path: &Path) -> PathBuf {
        self.theme
            .artist_art_folder
            .as_ref()
            .filter(|p| !p.as_os_str().is_empty())
            .cloned()
            .unwrap_or_else(|| rb_library::artist_art::default_artist_art_folder(db_path))
    }

    pub(crate) fn ensure_artist_art_folder_configured(
        &mut self,
        db_path: &Path,
    ) -> Result<PathBuf, String> {
        let dir = self.effective_artist_art_folder(db_path);
        let err = std::fs::create_dir_all(&dir)
            .err()
            .map(|e| format!("Failed to create artist art folder: {e}"));
        if self
            .theme
            .artist_art_folder
            .as_ref()
            .is_none_or(|p| p.as_os_str().is_empty())
        {
            self.theme.artist_art_folder = Some(dir.clone());
        }
        match err {
            Some(msg) => Err(msg),
            None => Ok(dir),
        }
    }
}

