use eframe::egui::{self, Pos2, Rect, Vec2};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Tracks an artist image slideshow sequence, index, and advance timer.
#[derive(Default)]
pub(crate) struct ArtistSlideshowTrack {
    artist: Option<String>,
    paths: Vec<PathBuf>,
    idx: usize,
    next_slide_at: Option<Instant>,
}

impl ArtistSlideshowTrack {
    pub(crate) fn reset(&mut self) {
        self.artist = None;
        self.paths.clear();
        self.idx = 0;
        self.next_slide_at = None;
    }

    /// Synchronizes the active slide list and advances the timer when due (`interval_secs == 0` disables auto-advance).
    pub(crate) fn sync(
        &mut self,
        ctx: &egui::Context,
        artist: Option<String>,
        paths: Vec<PathBuf>,
        interval_secs: u64,
    ) -> Option<&Path> {
        let now = Instant::now();
        if artist != self.artist || paths != self.paths {
            self.artist = artist;
            self.paths = paths;
            self.idx = 0;
            self.next_slide_at = if self.paths.len() > 1 && interval_secs > 0 {
                Some(now + Duration::from_secs(interval_secs))
            } else {
                None
            };
        } else if self.paths.len() > 1 && interval_secs > 0 {
            if let Some(due) = self.next_slide_at {
                if now >= due {
                    self.idx = (self.idx + 1) % self.paths.len();
                    self.next_slide_at = Some(now + Duration::from_secs(interval_secs));
                } else {
                    ctx.request_repaint_after(due - now);
                }
            } else {
                self.next_slide_at = Some(now + Duration::from_secs(interval_secs));
            }
        } else {
            self.next_slide_at = None;
        }

        self.paths.get(self.idx).map(PathBuf::as_path)
    }

    pub(crate) fn slide_count(&self) -> usize {
        self.paths.len()
    }

    pub(crate) fn current_index(&self) -> usize {
        self.idx
    }

    pub(crate) fn advance(&mut self, interval_secs: u64) {
        if self.paths.len() <= 1 {
            return;
        }
        self.idx = (self.idx + 1) % self.paths.len();
        self.next_slide_at = (interval_secs > 0)
            .then(|| Instant::now() + Duration::from_secs(interval_secs));
    }
}

/// Computes an ease-out crossfade progress in `[0.0, 1.0]`.
pub(crate) fn crossfade_alpha(started: Option<Instant>, duration_secs: f32) -> f32 {
    let Some(start) = started else {
        return 1.0;
    };
    let dur = duration_secs.max(0.05);
    let linear = (start.elapsed().as_secs_f32() / dur).clamp(0.0, 1.0);
    linear * linear * (3.0 - 2.0 * linear)
}

/// Computes normalized Cover-fit UVs in `[0, 1]` centered on the image (`focus = 0.5, 0.5`).
pub(crate) fn compute_cover_uv(container_size: Vec2, image_size: [usize; 2]) -> Rect {
    compute_cover_uv_with_focus(container_size, image_size, 0.5, 0.5)
}

/// Computes normalized Cover-fit UVs in `[0, 1]` anchored by `(focus_x, focus_y)` in `[0.0, 1.0]`.
/// Lower `focus_y` (e.g. `PORTRAIT_FOCUS_Y`) biases cropping away from the top so heads/faces stay framed.
pub(crate) fn compute_cover_uv_with_focus(
    container_size: Vec2,
    image_size: [usize; 2],
    focus_x: f32,
    focus_y: f32,
) -> Rect {
    let cw = container_size.x.max(1.0);
    let ch = container_size.y.max(1.0);
    let iw = image_size[0].max(1) as f32;
    let ih = image_size[1].max(1) as f32;
    let fx = focus_x.clamp(0.0, 1.0);
    let fy = focus_y.clamp(0.0, 1.0);

    let container_aspect = cw / ch;
    let image_aspect = iw / ih;

    if image_aspect > container_aspect {
        let frac = (container_aspect / image_aspect).clamp(0.01, 1.0);
        let min_x = (1.0 - frac) * fx;
        Rect::from_min_max(Pos2::new(min_x, 0.0), Pos2::new(min_x + frac, 1.0))
    } else {
        let frac = (image_aspect / container_aspect).clamp(0.01, 1.0);
        let min_y = (1.0 - frac) * fy;
        Rect::from_min_max(Pos2::new(0.0, min_y), Pos2::new(1.0, min_y + frac))
    }
}

/// Applies a gentle continuous zoom and pan anchored near the detected `[focus_x, focus_y]` subject.
/// Always stays strictly within `[0.0, 1.0]`.
pub(crate) fn compute_ken_burns_uv_with_focus(
    container_size: Vec2,
    image_size: [usize; 2],
    time_secs: f64,
    focus_x: f32,
    focus_y: f32,
) -> Rect {
    let base = compute_cover_uv_with_focus(container_size, image_size, focus_x, focus_y);
    let bw = base.width().max(0.02);
    let bh = base.height().max(0.02);
    let phase = time_secs * 0.22;
    let zoom_frac = 0.045 * (0.5 - 0.5 * phase.cos()) as f32;
    let w = (bw * (1.0 - zoom_frac)).max(0.01);
    let h = (bh * (1.0 - zoom_frac)).max(0.01);

    let slack_x = (bw - w).max(0.0);
    let slack_y = (bh - h).max(0.0);
    let pan_x = (0.5 + 0.5 * (time_secs * 0.14).sin()) as f32;
    let pan_y = (0.5 + 0.5 * (time_secs * 0.11 + 1.1).cos()) as f32;

    let min_x = (base.min.x + slack_x * pan_x).clamp(0.0, 1.0 - w);
    let min_y = (base.min.y + slack_y * pan_y).clamp(0.0, 1.0 - h);
    Rect::from_min_max(
        Pos2::new(min_x, min_y),
        Pos2::new((min_x + w).min(1.0), (min_y + h).min(1.0)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ken_burns_uv_remains_within_unit_bounds_across_cycle() {
        for step in 0..40 {
            let t = step as f64 * 0.75;
            let uv = compute_ken_burns_uv_with_focus(
                Vec2::new(1920.0, 1080.0),
                [1600, 1200],
                t,
                0.5,
                0.14,
            );
            assert!(uv.min.x >= 0.0 && uv.min.y >= 0.0);
            assert!(uv.max.x <= 1.0 && uv.max.y <= 1.0);
            assert!(uv.width() > 0.0 && uv.height() > 0.0);
        }
    }

    #[test]
    fn crossfade_alpha_returns_one_when_unstarted() {
        assert_eq!(crossfade_alpha(None, 0.9), 1.0);
    }

    #[test]
    fn compute_cover_uv_preserves_aspect_ratio() {
        let uv_wide = compute_cover_uv(Vec2::new(500.0, 500.0), [2000, 1000]);
        assert!((uv_wide.min.x - 0.25).abs() < 1e-4);
        assert!((uv_wide.max.x - 0.75).abs() < 1e-4);
        assert_eq!(uv_wide.min.y, 0.0);
        assert_eq!(uv_wide.max.y, 1.0);

        let uv_tall = compute_cover_uv(Vec2::new(1000.0, 500.0), [800, 800]);
        assert_eq!(uv_tall.min.x, 0.0);
        assert_eq!(uv_tall.max.x, 1.0);
        assert!((uv_tall.min.y - 0.25).abs() < 1e-4);
        assert!((uv_tall.max.y - 0.75).abs() < 1e-4);

        let uv_portrait =
            compute_cover_uv_with_focus(Vec2::new(1920.0, 1080.0), [1000, 1000], 0.5, 0.14);
        assert!(
            uv_portrait.min.y < 0.08,
            "portrait focus should keep upper head area intact, got min.y={}",
            uv_portrait.min.y
        );

        // Off-center left-side band focus keeps the left half in frame when cropping a wide photo to square.
        let uv_left = compute_ken_burns_uv_with_focus(
            Vec2::new(500.0, 500.0),
            [2000, 1000],
            0.0,
            0.15,
            0.5,
        );
        assert!(
            uv_left.min.x < 0.12,
            "left subject focus should anchor crop near left edge, got min.x={}",
            uv_left.min.x
        );
    }

    #[test]
    fn slideshow_track_resets_index_on_artist_or_paths_change() {
        let ctx = egui::Context::default();
        let mut track = ArtistSlideshowTrack::default();
        let p1 = PathBuf::from("a.jpg");
        let p2 = PathBuf::from("b.jpg");

        assert_eq!(
            track.sync(&ctx, Some("Artist A".into()), vec![p1.clone(), p2.clone()], 0),
            Some(p1.as_path())
        );
        track.idx = 1;
        assert_eq!(
            track.sync(&ctx, Some("Artist A".into()), vec![p1.clone(), p2.clone()], 0),
            Some(p2.as_path())
        );
        // Changing artist resets index back to 0
        assert_eq!(
            track.sync(&ctx, Some("Artist B".into()), vec![p1.clone(), p2.clone()], 0),
            Some(p1.as_path())
        );
    }
}

