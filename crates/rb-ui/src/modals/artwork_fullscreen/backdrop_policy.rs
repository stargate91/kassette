use crate::panes::artwork::fit_size_preserving_aspect;
use eframe::egui::{Pos2, Rect, TextureHandle, Vec2};

const MAX_WIDESCREEN_FILL_UPSCALE: f32 = 1.65;
const MAX_SQUARE_FILL_UPSCALE: f32 = 1.45;
const MAX_WIDESCREEN_ASPECT_MISMATCH: f32 = 1.28;
const MAX_FILL_ASPECT_MISMATCH: f32 = 1.95;
const MIN_SHARP_FILL_LONG_SIDE: f32 = 960.0;
const MIN_SQUARE_FILL_LONG_SIDE: f32 = 1300.0;
const MIN_EDITORIAL_LONG_SIDE: f32 = 640.0;
const HIGH_RES_EDITORIAL_LONG_SIDE: f32 = 900.0;

#[derive(Clone)]
pub(super) struct TheaterSlide {
    pub(super) tex: TextureHandle,
    pub(super) ambient: Option<TextureHandle>,
    pub(super) focus: [f32; 2],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum TheaterRenderPlan {
    /// Image has enough resolution & widescreen landscape ratio to fill the viewport cleanly.
    SharpFill,
    /// Image is `>= 640px` but its ratio doesn't match widescreen `Fill` (e.g. `1:1`, `4:3`, portrait)
    /// or viewport upscale would be too aggressive: render softly feathered on the right editorial
    /// zone so it never collides with the lower-left album cover or forms a competing card.
    EditorialSplit {
        max_scale: f32,
        ambient_strength: f32,
    },
    /// Image is too low-resolution (`< 640px`) for sharp presentation (or is an already
    /// pre-blurred fallback): render solely as a soft blurred ambient atmospheric background.
    AmbientOnly,
}

pub(super) fn classify_theater_render(
    viewport_size: Vec2,
    tex_size: Vec2,
    is_blurred_fallback: bool,
) -> TheaterRenderPlan {
    if is_blurred_fallback {
        return TheaterRenderPlan::AmbientOnly;
    }

    let vw = viewport_size.x.max(1.0);
    let vh = viewport_size.y.max(1.0);
    let tw = tex_size.x.max(1.0);
    let th = tex_size.y.max(1.0);
    let tex_max = tw.max(th);

    if tex_max < MIN_EDITORIAL_LONG_SIDE {
        return TheaterRenderPlan::AmbientOnly;
    }

    let fill_scale = (vw / tw).max(vh / th);
    let viewport_aspect = vw / vh;
    let img_aspect = tw / th;
    let aspect_mismatch = (viewport_aspect / img_aspect).max(img_aspect / viewport_aspect);

    let widescreen_fill = tw > th
        && tex_max >= MIN_SHARP_FILL_LONG_SIDE
        && fill_scale <= MAX_WIDESCREEN_FILL_UPSCALE
        && aspect_mismatch <= MAX_WIDESCREEN_ASPECT_MISMATCH;
    let square_or_4_3_fill = tw >= th
        && tex_max >= MIN_SQUARE_FILL_LONG_SIDE
        && fill_scale <= MAX_SQUARE_FILL_UPSCALE
        && aspect_mismatch <= MAX_FILL_ASPECT_MISMATCH;

    if widescreen_fill || square_or_4_3_fill {
        return TheaterRenderPlan::SharpFill;
    }

    if tex_max >= HIGH_RES_EDITORIAL_LONG_SIDE {
        TheaterRenderPlan::EditorialSplit {
            max_scale: 1.12,
            ambient_strength: 0.20,
        }
    } else {
        TheaterRenderPlan::EditorialSplit {
            max_scale: 1.0,
            ambient_strength: 0.34,
        }
    }
}

fn fit_size_capped(bounds: Vec2, native: Vec2, max_scale: f32) -> Vec2 {
    let bw = bounds.x.max(1.0);
    let bh = bounds.y.max(1.0);
    if native.x <= 0.0 || native.y <= 0.0 {
        return fit_size_preserving_aspect(bounds, native);
    }
    let scale = (bw / native.x).min(bh / native.y).min(max_scale.max(0.1));
    Vec2::new((native.x * scale).max(1.0), (native.y * scale).max(1.0))
}

/// Computes the right-side editorial photo bounds for non-widescreen artist photos in Cinema mode.
pub(super) fn compute_editorial_split_rect(bg_rect: Rect, native: Vec2, max_scale: f32) -> Rect {
    let zone_left = bg_rect.left() + bg_rect.width() * 0.35;
    let zone = Rect::from_min_max(
        Pos2::new(zone_left, bg_rect.top() + 8.0),
        Pos2::new(
            (bg_rect.right() - 8.0).max(zone_left + 80.0),
            (bg_rect.bottom() - 8.0).max(bg_rect.top() + 80.0),
        ),
    );
    let fitted = fit_size_capped(zone.size(), native, max_scale);
    let x_slack = (zone.width() - fitted.x).max(0.0);
    let y_slack = (zone.height() - fitted.y).max(0.0);
    Rect::from_min_size(
        Pos2::new(zone.left() + x_slack * 0.65, zone.top() + y_slack * 0.34),
        fitted,
    )
}

