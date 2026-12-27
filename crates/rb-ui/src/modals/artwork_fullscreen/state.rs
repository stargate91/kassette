use super::backdrop_policy::{TheaterRenderPlan, TheaterSlide, classify_theater_render};
use crate::artist_art::ArtistArtState;
use crate::color_utils::AccentTransition;
use crate::slideshow::{ArtistSlideshowTrack, crossfade_alpha};
use eframe::egui::{self, Pos2, TextureId, Vec2};
use rb_core::{Track, TrackId};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const THEATER_CROSSFADE_SECS: f32 = 0.9;
const COVER_CROSSFADE_SECS: f32 = 0.30;
const THEATER_IMAGE_MAX_SIDE: u32 = 2560;
const HUD_IDLE_HIDE_SECS: f32 = 2.5;
const HUD_FADE_OUT_SECS: f32 = 0.35;
const HUD_FADE_IN_SECS: f32 = 0.15;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TheaterLayoutMode {
    #[default]
    #[serde(alias = "Showcase")]
    Cinema,
    #[serde(alias = "Center")]
    Focus,
    Lyrics,
}

impl TheaterLayoutMode {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Cinema => crate::i18n::t("theater.cinema"),
            Self::Focus => crate::i18n::t("theater.focus"),
            Self::Lyrics => crate::i18n::t("theater.lyrics"),
        }
    }

    pub(crate) fn tooltip(self) -> &'static str {
        match self {
            Self::Cinema => crate::i18n::t("theater.cinema_tip"),
            Self::Focus => crate::i18n::t("theater.focus_tip"),
            Self::Lyrics => crate::i18n::t("theater.lyrics_tip"),
        }
    }
}

pub(crate) struct ArtworkFullscreenState {
    pub(crate) open: bool,
    pub(crate) layout_mode: TheaterLayoutMode,
    pub(crate) video_fill: bool,
    pub(crate) os_fullscreen: bool,
    pub(crate) os_fullscreen_user_toggled: bool,
    pub(crate) prev_maximized: bool,
    pub(super) entering_fullscreen_until: Option<Instant>,
    theater_track_id: Option<TrackId>,
    theater_artist: Option<String>,
    pub(super) theater_slideshow: ArtistSlideshowTrack,
    theater_slides_cache_key: Option<(Option<String>, Vec<PathBuf>, (i32, i32))>,
    theater_slides_sorted: Vec<PathBuf>,
    theater_shown_path: Option<PathBuf>,
    theater_prev_tex: Option<TheaterSlide>,
    theater_fade_started: Option<Instant>,
    cover_track_id: Option<TrackId>,
    cover_shown_tex: Option<(TextureId, Vec2)>,
    cover_prev_tex: Option<(TextureId, Vec2)>,
    cover_fade_started: Option<Instant>,
    pub(super) glow_transition: AccentTransition,
    pub(super) lyrics_track_id: Option<TrackId>,
    pub(super) lyrics_last_scrolled: Option<usize>,
    last_activity_at: Instant,
    last_pointer_pos: Option<Pos2>,
    hud_alpha: f32,
    last_hud_frame_at: Option<Instant>,
}

impl Default for ArtworkFullscreenState {
    fn default() -> Self {
        Self::new(TheaterLayoutMode::default())
    }
}

impl ArtworkFullscreenState {
    pub(crate) fn new(layout_mode: TheaterLayoutMode) -> Self {
        Self {
            open: false,
            layout_mode,
            video_fill: false,
            os_fullscreen: false,
            os_fullscreen_user_toggled: false,
            prev_maximized: false,
            entering_fullscreen_until: None,
            theater_track_id: None,
            theater_artist: None,
            theater_slideshow: ArtistSlideshowTrack::default(),
            theater_slides_cache_key: None,
            theater_slides_sorted: Vec::new(),
            theater_shown_path: None,
            theater_prev_tex: None,
            theater_fade_started: None,
            cover_track_id: None,
            cover_shown_tex: None,
            cover_prev_tex: None,
            cover_fade_started: None,
            glow_transition: AccentTransition::new([100, 120, 160]),
            lyrics_track_id: None,
            lyrics_last_scrolled: None,
            last_activity_at: Instant::now(),
            last_pointer_pos: None,
            hud_alpha: 1.0,
            last_hud_frame_at: None,
        }
    }

    pub(crate) fn set_os(&mut self, ctx: &egui::Context, enable: bool) {
        if self.os_fullscreen == enable {
            return;
        }
        self.os_fullscreen = enable;
        if enable {
            let (already_fs, was_max) = ctx.input(|i| {
                (
                    i.viewport().fullscreen.unwrap_or(false),
                    i.viewport().maximized.unwrap_or(false),
                )
            });
            self.entering_fullscreen_until = if already_fs {
                None
            } else {
                Some(Instant::now() + Duration::from_millis(200))
            };
            self.prev_maximized = was_max;
            if was_max {
                // On Windows, winit's WM_NCCALCSIZE clamps an undecorated maximized window
                // to rcWork (excluding the taskbar), leaving an unpainted bottom strip in fullscreen.
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
            // Re-apply Decorations(false) after Fullscreen(true) so egui-winit clears
            // Windows MARKER_UNDECORATED_SHADOW, avoiding winit's 1px top non-client inset line.
            ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(false));
        } else {
            self.entering_fullscreen_until = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(false));
            if self.prev_maximized {
                self.prev_maximized = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            }
        }
    }

    pub(crate) fn close(&mut self, ctx: &egui::Context) {
        self.open = false;
        self.os_fullscreen_user_toggled = false;
        self.entering_fullscreen_until = None;
        self.set_os(ctx, false);
        self.theater_track_id = None;
        self.theater_artist = None;
        self.theater_shown_path = None;
        self.theater_slideshow.reset();
        self.theater_slides_cache_key = None;
        self.theater_prev_tex = None;
        self.theater_fade_started = None;
        self.cover_track_id = None;
        self.cover_shown_tex = None;
        self.cover_prev_tex = None;
        self.cover_fade_started = None;
        self.lyrics_track_id = None;
        self.lyrics_last_scrolled = None;
        self.hud_alpha = 1.0;
        self.last_hud_frame_at = None;
    }

    /// Updates auto-hide state and returns `(current_hud_alpha, optional_next_wakeup_delay)`.
    pub(crate) fn step_hud_alpha(
        &mut self,
        can_auto_hide: bool,
        pointer_pos: Option<Pos2>,
        any_input_event: bool,
        now: Instant,
    ) -> (f32, Option<Duration>) {
        if self.last_hud_frame_at.is_none() {
            self.last_activity_at = now;
            self.hud_alpha = 1.0;
        }
        let pointer_moved = match (pointer_pos, self.last_pointer_pos) {
            (Some(cur), Some(prev)) => cur.distance_sq(prev) > 1.5,
            (Some(_), None) => true,
            _ => false,
        };
        if pointer_moved {
            self.last_pointer_pos = pointer_pos;
        }
        if pointer_moved || any_input_event || !can_auto_hide {
            self.last_activity_at = now;
        }

        let elapsed = now
            .saturating_duration_since(self.last_activity_at)
            .as_secs_f32();
        let should_hide = can_auto_hide && elapsed >= HUD_IDLE_HIDE_SECS;

        let dt = self
            .last_hud_frame_at
            .map(|prev| now.saturating_duration_since(prev).as_secs_f32().clamp(0.001, 0.1))
            .unwrap_or(1.0 / 60.0);
        self.last_hud_frame_at = Some(now);

        let target = if should_hide { 0.0 } else { 1.0 };
        if (self.hud_alpha - target).abs() > 0.001 {
            let rate = if should_hide {
                1.0 / HUD_FADE_OUT_SECS
            } else {
                1.0 / HUD_FADE_IN_SECS
            };
            if target > self.hud_alpha {
                self.hud_alpha = (self.hud_alpha + dt * rate).min(1.0);
            } else {
                self.hud_alpha = (self.hud_alpha - dt * rate).max(0.0);
            }
            return (self.hud_alpha, Some(Duration::ZERO));
        }
        self.hud_alpha = target;

        if can_auto_hide && !should_hide {
            let remaining = (HUD_IDLE_HIDE_SECS - elapsed).max(0.02);
            return (self.hud_alpha, Some(Duration::from_secs_f32(remaining)));
        }
        (self.hud_alpha, None)
    }

    pub(super) fn sync_cover_crossfade(
        &mut self,
        ctx: &egui::Context,
        target_tid: Option<TrackId>,
        cur_tex: Option<(TextureId, Vec2)>,
    ) -> (Option<(TextureId, Vec2)>, f32) {
        if self.cover_track_id != target_tid {
            self.cover_track_id = target_tid;
            if let (Some(prev), Some(_)) = (self.cover_shown_tex.take(), cur_tex) {
                self.cover_prev_tex = Some(prev);
                self.cover_fade_started = Some(Instant::now());
            } else {
                self.cover_prev_tex = None;
                self.cover_fade_started = None;
            }
        }
        if let Some(cur) = cur_tex {
            self.cover_shown_tex = Some(cur);
        }
        let alpha = crossfade_alpha(self.cover_fade_started, COVER_CROSSFADE_SECS);
        if alpha >= 1.0 {
            self.cover_prev_tex = None;
            self.cover_fade_started = None;
        } else if self.cover_prev_tex.is_some() {
            ctx.request_repaint();
        }
        (self.cover_prev_tex, alpha)
    }

    /// Updates and returns `(current_texture, prev_texture, crossfade_alpha)` for artist backdrop slides.
    pub(super) fn sync_theater_slides(
        &mut self,
        ctx: &egui::Context,
        track: Option<&Track>,
        slideshow_secs: u64,
        artist_art: &mut ArtistArtState,
    ) -> (Option<TheaterSlide>, Option<TheaterSlide>, f32) {
        let track_id = track.map(|t| t.id);
        let (artist_opt, bundle) = artist_art.resolve_for_track_cached(track);
        if self.theater_track_id != track_id || self.theater_artist != artist_opt {
            self.theater_track_id = track_id;
            self.theater_artist = artist_opt.clone();
            self.theater_shown_path = None;
            self.theater_prev_tex = None;
            self.theater_fade_started = None;
        }
        let raw_slides = bundle.all_slideshow_paths();
        let viewport = ctx.content_rect().size();
        let vp_key = (viewport.x.round() as i32, viewport.y.round() as i32);
        let cache_hit = self
            .theater_slides_cache_key
            .as_ref()
            .is_some_and(|(a, p, vp)| *a == artist_opt && p == &raw_slides && *vp == vp_key);
        if !cache_hit {
            self.theater_slides_sorted = prioritize_slides_for_theater(&raw_slides, viewport);
            self.theater_slides_cache_key = Some((artist_opt.clone(), raw_slides, vp_key));
        }
        let slides = self.theater_slides_sorted.clone();
        let interval_secs = slideshow_secs.max(12);
        let target_path = self
            .theater_slideshow
            .sync(ctx, artist_opt, slides, interval_secs)
            .map(std::path::Path::to_path_buf);

        let cur_tex = target_path.as_deref().and_then(|p| {
            artist_art
                .get_or_request_theater_image(p, THEATER_IMAGE_MAX_SIDE)
                .map(|(tex, ambient, focus)| TheaterSlide {
                    tex,
                    ambient,
                    focus,
                })
        });

        if let (Some(target), Some(_)) = (&target_path, &cur_tex)
            && self.theater_shown_path.as_ref() != Some(target)
        {
            if let Some(prev_p) = self.theater_shown_path.as_deref() {
                self.theater_prev_tex = artist_art
                    .get_cached_theater_image(prev_p, THEATER_IMAGE_MAX_SIDE)
                    .map(|(tex, ambient, focus)| TheaterSlide {
                        tex,
                        ambient,
                        focus,
                    });
                self.theater_fade_started = self.theater_prev_tex.as_ref().map(|_| Instant::now());
            }
            self.theater_shown_path = Some(target.clone());
        } else if target_path.is_none() {
            self.theater_shown_path = None;
            self.theater_prev_tex = None;
            self.theater_fade_started = None;
        }

        let alpha = crossfade_alpha(self.theater_fade_started, THEATER_CROSSFADE_SECS);
        if alpha >= 1.0 {
            self.theater_prev_tex = None;
            self.theater_fade_started = None;
        } else if self.theater_prev_tex.is_some() {
            ctx.request_repaint();
        }

        (cur_tex, self.theater_prev_tex.clone(), alpha)
    }
}

fn prioritize_slides_for_theater(paths: &[PathBuf], viewport: Vec2) -> Vec<PathBuf> {
    if paths.len() <= 1 {
        return paths.to_vec();
    }
    let mut scored: Vec<(usize, i64, PathBuf)> = paths
        .iter()
        .enumerate()
        .map(|(idx, path)| {
            let score = match image::image_dimensions(path) {
                Ok((w, h)) => {
                    let sz = Vec2::new(w as f32, h as f32);
                    let tier_bonus = match classify_theater_render(viewport, sz, false) {
                        TheaterRenderPlan::SharpFill => 1_000_000_i64,
                        TheaterRenderPlan::EditorialSplit { .. } => 100_000_i64,
                        TheaterRenderPlan::AmbientOnly => 0_i64,
                    };
                    let long_side = w.max(h).min(2560) as i64;
                    tier_bonus + long_side
                }
                Err(e) => {
                    tracing::debug!(
                        "Failed to inspect artist slide dimensions for {}: {e}",
                        path.display()
                    );
                    0
                }
            };
            (idx, score, path.clone())
        })
        .collect();
    if scored.iter().any(|(_, score, _)| *score >= 100_000) {
        scored.retain(|(_, score, _)| *score >= 100_000);
    }
    scored.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    scored.into_iter().map(|(_, _, p)| p).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_theater_layout_mode_deserializes_to_cinema_and_focus() {
        let cinema: TheaterLayoutMode = serde_json::from_str("\"Showcase\"").unwrap();
        let focus: TheaterLayoutMode = serde_json::from_str("\"Center\"").unwrap();
        let lyrics: TheaterLayoutMode = serde_json::from_str("\"Lyrics\"").unwrap();
        assert_eq!(cinema, TheaterLayoutMode::Cinema);
        assert_eq!(focus, TheaterLayoutMode::Focus);
        assert_eq!(lyrics, TheaterLayoutMode::Lyrics);
    }

    #[test]
    fn hud_auto_hide_fades_after_idle_and_wakes_on_activity() {
        let mut st = ArtworkFullscreenState::new(TheaterLayoutMode::Cinema);
        let t0 = Instant::now();
        let (a0, wake0) = st.step_hud_alpha(true, Some(Pos2::new(100.0, 100.0)), false, t0);
        assert_eq!(a0, 1.0);
        assert!(wake0.is_some());

        let t1 = t0 + Duration::from_secs_f32(1.5);
        let (a1, _) = st.step_hud_alpha(true, Some(Pos2::new(100.0, 100.0)), false, t1);
        assert_eq!(a1, 1.0);

        let mut t = t0 + Duration::from_secs_f32(2.6);
        for _ in 0..20 {
            t += Duration::from_millis(30);
            st.step_hud_alpha(true, Some(Pos2::new(100.0, 100.0)), false, t);
        }
        assert!(
            st.hud_alpha < 0.05,
            "expected HUD faded out, got {}",
            st.hud_alpha
        );

        for _ in 0..20 {
            t += Duration::from_millis(20);
            st.step_hud_alpha(false, Some(Pos2::new(120.0, 100.0)), false, t);
        }
        assert!(
            st.hud_alpha > 0.95,
            "expected HUD visible on wakeup, got {}",
            st.hud_alpha
        );
    }
}

