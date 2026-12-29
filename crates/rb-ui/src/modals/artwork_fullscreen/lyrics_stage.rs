use super::showcase::{
    CoverVisual, draw_cover_card, format_audio_spec, format_showcase_subtitle,
};
use crate::i18n::t;
use crate::panes::artwork::fit_size_preserving_aspect;
use crate::panes::lyrics::{LyricsState, scroll_lyrics_to_active_if_offscreen};
use crate::player_bar::DockTrackMeta;
use crate::theme::ThemeTokens;
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, Vec2};
use egui::scroll_area::ScrollBarVisibility;
use rb_core::{Track, TrackId};

pub(super) struct LyricsStageOutcome {
    pub(super) double_clicked: bool,
    pub(super) seek_ms: Option<u64>,
}

/// Renders full-stage Lyrics mode: companion cover + metadata on the left (or top on narrow windows)
/// and spacious synchronized/scrollable lyrics on the right.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_lyrics_stage(
    ui: &mut egui::Ui,
    bg_rect: Rect,
    tokens: &ThemeTokens,
    cover: &CoverVisual,
    meta: Option<&DockTrackMeta>,
    track: Option<&Track>,
    target_tid: Option<TrackId>,
    is_showing_playing: bool,
    pos_ms: u64,
    lyrics: &LyricsState,
    last_scrolled: &mut Option<usize>,
    glow_color: Color32,
    bottom_reserve: f32,
) -> LyricsStageOutcome {
    let mut outcome = LyricsStageOutcome {
        double_clicked: false,
        seek_ms: None,
    };

    let side_pad = (bg_rect.width() * 0.055).clamp(24.0, 72.0);
    let safe_rect = Rect::from_min_max(
        Pos2::new(bg_rect.left() + side_pad, bg_rect.top() + 62.0),
        Pos2::new(
            (bg_rect.right() - side_pad).max(bg_rect.left() + 260.0),
            (bg_rect.bottom() - bottom_reserve).max(bg_rect.top() + 200.0),
        ),
    );

    let wide = safe_rect.width() >= 700.0;
    let lyrics_rect = if wide {
        let left_w = (safe_rect.width() * 0.36).clamp(240.0, 380.0);
        let gap = (safe_rect.width() * 0.06).clamp(28.0, 64.0);
        let left_rect = Rect::from_min_size(safe_rect.min, Vec2::new(left_w, safe_rect.height()));

        let cover_max = left_w.min((safe_rect.height() - 108.0).max(120.0)).min(340.0);
        let fitted = fit_size_preserving_aspect(Vec2::splat(cover_max), cover.native_size(260.0));
        let block_h = fitted.y + 18.0 + 72.0;
        let block_top = left_rect.top() + ((left_rect.height() - block_h).max(0.0) * 0.42);
        let cover_rect = Rect::from_min_size(
            Pos2::new(left_rect.left() + (left_w - fitted.x) * 0.5, block_top),
            fitted,
        );
        if draw_cover_card(
            ui,
            cover_rect,
            10.0,
            tokens,
            cover,
            "lyrics_art_placeholder",
        ) {
            outcome.double_clicked = true;
        }

        let meta_rect = Rect::from_min_size(
            Pos2::new(left_rect.left(), cover_rect.bottom() + 18.0),
            Vec2::new(left_w, 78.0),
        );
        let mut meta_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(meta_rect)
                .layout(egui::Layout::top_down(egui::Align::Center)),
        );
        meta_ui.set_clip_rect(meta_rect);
        meta_ui.spacing_mut().item_spacing.y = 4.0;
        if let Some(m) = meta {
            meta_ui.add(
                egui::Label::new(
                    RichText::new(m.title.as_str())
                        .size(19.0)
                        .strong()
                        .color(Color32::from_rgb(248, 250, 252)),
                )
                .truncate(),
            );
            let sub = format_showcase_subtitle(m, track);
            if !sub.is_empty() {
                meta_ui.add(
                    egui::Label::new(
                        RichText::new(sub)
                            .size(13.5)
                            .color(Color32::from_rgba_unmultiplied(214, 222, 234, 200)),
                    )
                    .truncate(),
                );
            }
            if let Some(spec) = format_audio_spec(track) {
                meta_ui.add(
                    egui::Label::new(
                        RichText::new(spec)
                            .monospace()
                            .size(10.5)
                            .color(Color32::from_rgba_unmultiplied(186, 196, 214, 150)),
                    )
                    .truncate(),
                );
            }
        }

        let right_left = left_rect.right() + gap;
        Rect::from_min_max(
            Pos2::new(right_left, safe_rect.top()),
            Pos2::new(safe_rect.right().max(right_left + 160.0), safe_rect.bottom()),
        )
    } else {
        // Compact header strip on narrower windows
        let header_h = 68.0;
        let cover_sz = fit_size_preserving_aspect(Vec2::splat(58.0), cover.native_size(58.0));
        let cover_rect = Rect::from_min_size(
            Pos2::new(safe_rect.left(), safe_rect.top() + (header_h - cover_sz.y) * 0.5),
            cover_sz,
        );
        if draw_cover_card(
            ui,
            cover_rect,
            6.0,
            tokens,
            cover,
            "lyrics_compact_art_placeholder",
        ) {
            outcome.double_clicked = true;
        }
        let meta_rect = Rect::from_min_max(
            Pos2::new(cover_rect.right() + 14.0, safe_rect.top()),
            Pos2::new(safe_rect.right(), safe_rect.top() + header_h),
        );
        let mut meta_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(meta_rect)
                .layout(egui::Layout::top_down(egui::Align::LEFT)),
        );
        meta_ui.set_clip_rect(meta_rect);
        meta_ui.add_space(10.0);
        if let Some(m) = meta {
            meta_ui.add(
                egui::Label::new(
                    RichText::new(m.title.as_str())
                        .size(17.0)
                        .strong()
                        .color(Color32::from_rgb(248, 250, 252)),
                )
                .truncate(),
            );
            let sub = format_showcase_subtitle(m, track);
            if !sub.is_empty() {
                meta_ui.add(
                    egui::Label::new(
                        RichText::new(sub)
                            .size(13.0)
                            .color(Color32::from_rgba_unmultiplied(214, 222, 234, 200)),
                    )
                    .truncate(),
                );
            }
        }
        Rect::from_min_max(
            Pos2::new(safe_rect.left(), safe_rect.top() + header_h + 14.0),
            safe_rect.max,
        )
    };

    let mut lyr_ui = ui.new_child(egui::UiBuilder::new().max_rect(lyrics_rect));
    lyr_ui.set_clip_rect(lyrics_rect);

    let Some(tid) = target_tid else {
        lyr_ui.centered_and_justified(|ui| {
            ui.label(
                RichText::new(t("lyrics.no_track_selected"))
                    .size(16.0)
                    .color(tokens.text_muted),
            );
        });
        return outcome;
    };

    if lyrics.lines.is_empty() {
        let (msg, col) = lyrics.empty_status_message(tid, tokens);
        lyr_ui.centered_and_justified(|ui| {
            ui.label(RichText::new(msg).size(16.0).color(col));
        });
        return outcome;
    }

    let active_idx = lyrics.active_line_index(is_showing_playing, pos_ms);

    let line_count = lyrics.lines.len();
    let row_h = 40.0_f32;
    let need_scroll = active_idx.filter(|&a| *last_scrolled != Some(a));
    let active_accent = Color32::from_rgb(
        glow_color.r().max(150),
        glow_color.g().max(150),
        glow_color.b().max(150),
    );

    egui::ScrollArea::vertical()
        .id_salt("fullscreen_lyrics_scroll")
        .auto_shrink([false, false])
        .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
        .show_rows(&mut lyr_ui, row_h, line_count, |ui, row_range| {
            scroll_lyrics_to_active_if_offscreen(ui, &row_range, row_h, need_scroll, last_scrolled);
            let clip = ui.clip_rect();
            let stride = row_h + ui.spacing().item_spacing.y;
            let content_top = ui.min_rect().top();
            let content_bottom =
                content_top + (line_count as f32) * stride - ui.spacing().item_spacing.y;
            let edge_fade = LyricsEdgeFadeParams::new(clip, content_top, content_bottom);

            let row_w = ui.available_width().max(80.0);
            for i in row_range {
                let Some(line) = lyrics.lines.get(i) else {
                    continue;
                };
                let is_cur = active_idx == Some(i);
                let row_center_y = ui.cursor().top() + row_h * 0.5;
                let edge_alpha = edge_fade.row_alpha(row_center_y, is_cur);
                let txt = if line.text.is_empty() {
                    " "
                } else {
                    line.text.as_str()
                };
                let (font_size, strong, base_col) = if is_cur {
                    (22.0, true, Color32::from_rgb(252, 253, 255))
                } else if lyrics.is_synced && line.timestamp_ms.is_some() {
                    let dist = active_idx.map(|a| a.abs_diff(i)).unwrap_or(4);
                    let col = if dist <= 1 {
                        Color32::from_rgba_unmultiplied(226, 232, 242, 168)
                    } else if dist <= 3 {
                        Color32::from_rgba_unmultiplied(200, 210, 224, 112)
                    } else {
                        Color32::from_rgba_unmultiplied(180, 190, 206, 72)
                    };
                    (16.5, false, col)
                } else {
                    (
                        16.5,
                        false,
                        Color32::from_rgba_unmultiplied(232, 236, 244, 210),
                    )
                };
                let mut rt = RichText::new(txt)
                    .size(font_size)
                    .color(base_col.gamma_multiply(edge_alpha));
                if strong {
                    rt = rt.strong();
                }

                let align_layout = if wide {
                    egui::Layout::left_to_right(egui::Align::Center)
                } else {
                    egui::Layout::centered_and_justified(egui::Direction::LeftToRight)
                };
                let resp = ui
                    .allocate_ui_with_layout(Vec2::new(row_w, row_h), align_layout, |ui| {
                        let lbl_resp = ui.add(egui::Label::new(rt).truncate().sense(Sense::click()));
                        if is_cur && wide {
                            let bar = Rect::from_min_size(
                                Pos2::new(
                                    lbl_resp.rect.left() - 10.0,
                                    lbl_resp.rect.center().y - 10.0,
                                ),
                                Vec2::new(3.0, 20.0),
                            );
                            ui.painter()
                                .rect_filled(bar, 1.5, active_accent.gamma_multiply(edge_alpha));
                        }
                        lbl_resp
                    })
                    .inner;

                if is_cur && *last_scrolled != Some(i) {
                    *last_scrolled = Some(i);
                    resp.scroll_to_me(Some(egui::Align::Center));
                }
                if resp.clicked()
                    && is_showing_playing
                    && let Some(ts) = line.timestamp_ms
                {
                    outcome.seek_ms = Some(ts);
                }
            }
        });

    outcome
}

struct LyricsEdgeFadeParams {
    clip_top: f32,
    clip_bottom: f32,
    fade_zone: f32,
    top_strength: f32,
    bot_strength: f32,
}

impl LyricsEdgeFadeParams {
    fn new(clip: Rect, content_top: f32, content_bottom: f32) -> Self {
        let scrolled_past_top = (clip.top() - content_top).max(0.0);
        let overflow_bottom = (content_bottom - clip.bottom()).max(0.0);
        Self {
            clip_top: clip.top(),
            clip_bottom: clip.bottom(),
            fade_zone: 52.0_f32.min(clip.height() * 0.22),
            top_strength: (scrolled_past_top / 20.0).clamp(0.0, 1.0),
            bot_strength: (overflow_bottom / 20.0).clamp(0.0, 1.0),
        }
    }

    fn row_alpha(&self, row_center_y: f32, is_active_line: bool) -> f32 {
        if self.fade_zone <= 1.0 {
            return 1.0;
        }
        let smoothstep = |t: f32| {
            let x = t.clamp(0.0, 1.0);
            x * x * (3.0 - 2.0 * x)
        };
        let top_a = if self.top_strength > 0.0 {
            let s = smoothstep((row_center_y - self.clip_top) / self.fade_zone);
            1.0 - self.top_strength * (1.0 - s)
        } else {
            1.0
        };
        let bot_a = if self.bot_strength > 0.0 {
            let s = smoothstep((self.clip_bottom - row_center_y) / self.fade_zone);
            1.0 - self.bot_strength * (1.0 - s)
        } else {
            1.0
        };
        let alpha = top_a.min(bot_a);
        if is_active_line {
            alpha.max(0.85)
        } else {
            alpha
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lyrics_edge_fade_only_dims_scrolled_or_overflowing_edges() {
        let clip = Rect::from_min_max(Pos2::new(0.0, 100.0), Pos2::new(400.0, 500.0));
        // At scroll top, overflowing at bottom: top line crisp, bottom line fades softly.
        let p = LyricsEdgeFadeParams::new(clip, 100.0, 700.0);
        assert_eq!(p.row_alpha(110.0, false), 1.0);
        assert_eq!(p.row_alpha(300.0, false), 1.0);
        let near_bot = p.row_alpha(490.0, false);
        assert!(near_bot > 0.0 && near_bot < 0.35, "got {near_bot}");

        // Scrolled down, end of lyrics visible: top fades, bottom crisp.
        let p_end = LyricsEdgeFadeParams::new(clip, 20.0, 500.0);
        let near_top = p_end.row_alpha(110.0, false);
        assert!(near_top > 0.0 && near_top < 0.35, "got {near_top}");
        assert_eq!(p_end.row_alpha(490.0, false), 1.0);

        // Active line stays readable even near an edge.
        assert!(p_end.row_alpha(110.0, true) >= 0.85);
    }
}

