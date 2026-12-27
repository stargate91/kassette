mod backdrop;
mod backdrop_policy;
mod hud;
mod lyrics_stage;
mod showcase;
mod state;

pub(crate) use state::ArtworkFullscreenState;
pub use state::TheaterLayoutMode;

use crate::KassetteApp;
use crate::panes::artwork::resolve_artwork_target_tid;
use crate::theme::ThemeTokens;
use backdrop::{
    BackdropMode, paint_backdrop_and_atmosphere, paint_bottom_spectrum_aura,
};
use eframe::egui::{self, Color32, Key, Sense, Vec2};
use hud::{
    STAGE_BOTTOM_RESERVE, TopBarMode, compute_hud_geometry, draw_synced_lyric_line, draw_top_bar,
    draw_transport_hud,
};
use lyrics_stage::draw_lyrics_stage;
use rb_core::{PlaybackState, TrackId};
use showcase::{CoverVisual, draw_cinema_stage, draw_focus_stage, draw_video_stage};
use std::time::Instant;

fn active_synced_lyric_line(app: &KassetteApp, tid: TrackId, pos_ms: u64) -> Option<&str> {
    if !app.lyrics.is_synced || app.lyrics.track_id != Some(tid) {
        return None;
    }
    app.lyrics
        .lines
        .iter()
        .rev()
        .find(|line| line.timestamp_ms.is_some_and(|ts| ts <= pos_ms) && !line.text.trim().is_empty())
        .map(|line| line.text.trim())
}

pub(crate) fn show_artwork_fullscreen(
    app: &mut KassetteApp,
    ctx: &egui::Context,
    tokens: &ThemeTokens,
) {
    if !app.artwork_fullscreen.open {
        return;
    }

    let screen = ctx.content_rect();
    let target_tid = resolve_artwork_target_tid(app);
    let target_track = target_tid.and_then(|tid| app.get_track(tid).cloned());

    if let Some(tid) = target_tid {
        if app.artwork_fullscreen.lyrics_track_id != Some(tid) {
            app.artwork_fullscreen.lyrics_track_id = Some(tid);
            app.artwork_fullscreen.lyrics_last_scrolled = None;
        }
        crate::panes::lyrics::ensure_lyrics_loaded(app, tid);
        crate::panes::lyrics::maybe_auto_fetch_lyrics(app, tid);
    }

    let is_showing_playing = target_tid.is_some() && target_tid == app.playback.playing_track_id;
    let is_video_active = is_showing_playing && app.mpv.has_video();
    if !is_video_active
        && app.artwork_fullscreen.layout_mode == TheaterLayoutMode::Cinema
        && app.appearance.theme.auto_fetch_artist_art
        && let Some(ref track) = target_track
        && !app.artist_art.resolve_any_for_track(track)
        && let Some(artist) = rb_library::artist_art::primary_artist_for_art(track)
    {
        app.trigger_fetch_artist_art(artist, true);
    }
    if is_video_active
        && !app.artwork_fullscreen.os_fullscreen
        && !app.artwork_fullscreen.os_fullscreen_user_toggled
    {
        app.artwork_fullscreen.set_os(ctx, true);
    }

    if let Some(until) = app.artwork_fullscreen.entering_fullscreen_until {
        let now = Instant::now();
        let in_os_fs = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        if in_os_fs || now >= until {
            app.artwork_fullscreen.entering_fullscreen_until = None;
        } else {
            egui::Area::new(egui::Id::unique("kassette_artwork_fullscreen_transition"))
                .fixed_pos(screen.min)
                .constrain(false)
                .order(egui::Order::Foreground)
                .show(ctx, |ui| {
                    let (r, _) = ui.allocate_exact_size(screen.size(), Sense::click());
                    ui.painter().rect_filled(r, 0.0, Color32::BLACK);
                });
            ctx.request_repaint();
            return;
        }
    }

    // Handle fullscreen-specific keyboard shortcuts (1/2/3 stage modes, F/F11 OS fullscreen)
    if !ctx.egui_wants_keyboard_input() {
        let (mode_pick, toggle_os_fs) = ctx.input(|i| {
            let no_mods = !i.modifiers.ctrl && !i.modifiers.alt;
            let pick = if no_mods && i.key_pressed(Key::Num1) {
                Some(TheaterLayoutMode::Cinema)
            } else if no_mods && i.key_pressed(Key::Num2) {
                Some(TheaterLayoutMode::Focus)
            } else if no_mods && i.key_pressed(Key::Num3) {
                Some(TheaterLayoutMode::Lyrics)
            } else {
                None
            };
            let fs = no_mods && (i.key_pressed(Key::F) || i.key_pressed(Key::F11));
            (pick, fs)
        });
        if let Some(mode) = mode_pick {
            app.artwork_fullscreen.layout_mode = mode;
        }
        if toggle_os_fs {
            let next = !app.artwork_fullscreen.os_fullscreen;
            app.artwork_fullscreen.os_fullscreen_user_toggled = true;
            app.artwork_fullscreen.set_os(ctx, next);
        }
    }

    let mpv_video = if is_showing_playing {
        let ppp = ctx.pixels_per_point();
        app.mpv.paint_stage_resources(Some([
            (screen.width() * ppp).round() as i32,
            (screen.height() * ppp).round() as i32,
        ]))
    } else {
        None
    };
    let (video_clip_mode, mpv_cb) = match mpv_video {
        Some((tid, sz, cb)) => (Some((tid, sz)), Some(cb)),
        None => (None, None),
    };

    let mut thumb_accent: Option<[u8; 3]> = None;
    let tex_info = if video_clip_mode.is_some() {
        video_clip_mode
    } else {
        target_tid.and_then(|tid| {
            target_track.as_ref().and_then(|t| {
                let mut cache = app.artwork_cache.borrow_mut();
                let thumb = cache.get_or_request_thumb_for_track(t);
                thumb_accent = thumb.and_then(|(_, rgb)| rgb);
                cache
                    .get_or_request_full_with_size(tid, &t.path)
                    .or_else(|| thumb.map(|(id, _)| (id, Vec2::splat(144.0))))
            })
        })
    };

    let (cover_prev, cover_alpha) = if video_clip_mode.is_none() {
        app.artwork_fullscreen
            .sync_cover_crossfade(ctx, target_tid, tex_info)
    } else {
        (None, 1.0)
    };

    let target_glow_rgb = thumb_accent
        .or(app.appearance.backdrop.background_accent_rgb)
        .unwrap_or([tokens.accent.r(), tokens.accent.g(), tokens.accent.b()]);
    let now = Instant::now();
    let (glow_rgb, glow_animating) = app
        .artwork_fullscreen
        .glow_transition
        .step(target_glow_rgb, now);
    if glow_animating {
        ctx.request_repaint();
    }
    let glow_color = Color32::from_rgb(glow_rgb[0], glow_rgb[1], glow_rgb[2]);

    let (theater_cur, theater_prev, theater_alpha) = if video_clip_mode.is_none() {
        app.artwork_fullscreen.sync_theater_slides(
            ctx,
            target_track.as_ref(),
            app.appearance.theme.artist_slideshow_secs,
            &mut app.artist_art,
        )
    } else {
        (None, None, 1.0)
    };

    let dur_ms = app.active_duration_ms().max(1);
    let live_ms = app.active_position_ms().min(dur_ms);
    let effective_layout = if video_clip_mode.is_some() {
        TheaterLayoutMode::Cinema
    } else {
        app.artwork_fullscreen.layout_mode
    };

    let lyric_line = if effective_layout != TheaterLayoutMode::Lyrics {
        app.playback
            .playing_track_id
            .and_then(|ptid| active_synced_lyric_line(app, ptid, live_ms))
            .map(str::to_string)
    } else {
        None
    };

    let mut request_close = false;
    let mut seek_from_lyrics: Option<u64> = None;
    let mut advance_slide = false;

    let is_playing = app.active_playback_state() == PlaybackState::Playing;
    let spectrum_bands = app.visualizers.spectrum_visual.smoothed;
    let bass_energy = app.visualizers.spectrum_visual.bass_energy;
    let dock_meta = target_tid.and_then(|tid| crate::player_bar::cached_dock_meta(app, tid));

    let geom = compute_hud_geometry(screen);
    let (pointer_pos, any_input_event) = ctx.input(|i| {
        let pos = i.pointer.latest_pos();
        let active_evt = i.pointer.any_click()
            || i.pointer.any_pressed()
            || i.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, .. }));
        (pos, active_evt)
    });
    let pointer_on_hud = pointer_pos
        .is_some_and(|p| geom.top_bar_rect.contains(p) || geom.hud_rect.contains(p));
    let can_auto_hide = is_playing && app.seeking_ms.is_none() && !pointer_on_hud;
    let (hud_alpha, next_wakeup) = app.artwork_fullscreen.step_hud_alpha(
        can_auto_hide,
        pointer_pos,
        any_input_event,
        now,
    );
    if let Some(delay) = next_wakeup {
        if delay.is_zero() {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(delay);
        }
    }

    if app.artwork_fullscreen.os_fullscreen && hud_alpha <= 0.02 && can_auto_hide {
        ctx.set_cursor_icon(egui::CursorIcon::None);
    }

    let slide_index = app.artwork_fullscreen.theater_slideshow.current_index();
    let slide_count = app.artwork_fullscreen.theater_slideshow.slide_count();

    egui::Area::new(egui::Id::unique("kassette_artwork_fullscreen"))
        .fixed_pos(screen.min)
        .constrain(false)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            let (bg_rect, bg_resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            let mut double_clicked = bg_resp.double_clicked();

            // Subtle scroll-wheel volume adjustment on non-scrollable stages
            if effective_layout != TheaterLayoutMode::Lyrics
                && bg_resp.hovered()
                && !pointer_on_hud
            {
                let scroll_y = ui.input(|i| i.smooth_scroll_delta.y);
                if scroll_y.abs() > 0.5 {
                    let delta = (scroll_y / 600.0).clamp(-0.08, 0.08);
                    let next_v = app.playback.volume + delta;
                    app.apply_volume_change(next_v);
                }
            }

            let mut mpv_cb = mpv_cb;
            if let Some((vid_tex, vid_native)) = video_clip_mode {
                if let Some(mut cb) = mpv_cb.take() {
                    cb.rect = egui::Rect::from_min_size(bg_rect.min, Vec2::splat(1.0));
                    ui.painter().add(cb);
                }
                draw_video_stage(
                    ui,
                    bg_rect,
                    vid_tex,
                    vid_native,
                    app.artwork_fullscreen.video_fill,
                );
            } else {
                // Fixed bottom reserve (never multiplied by hud_alpha!) so stage elements never jump.
                let lyric_space = if lyric_line.is_some() { 34.0 } else { 0.0 };
                let bottom_reserve = STAGE_BOTTOM_RESERVE + lyric_space;

                let time_secs = if is_playing {
                    ctx.input(|i| i.time)
                } else {
                    0.0
                };
                let backdrop_fallback = if theater_cur.is_none() {
                    app.appearance.backdrop.current_texture()
                } else {
                    None
                };

                let backdrop_mode = match effective_layout {
                    TheaterLayoutMode::Cinema => BackdropMode::Cinema {
                        cur: theater_cur.as_ref(),
                        prev: theater_prev.as_ref(),
                        crossfade_alpha: theater_alpha,
                        fallback: backdrop_fallback,
                        time_secs,
                    },
                    TheaterLayoutMode::Focus => BackdropMode::Ambient {
                        cur: theater_cur.as_ref(),
                        prev: theater_prev.as_ref(),
                        crossfade_alpha: theater_alpha,
                        fallback: backdrop_fallback,
                        time_secs,
                        strength: 0.36,
                    },
                    TheaterLayoutMode::Lyrics => BackdropMode::Ambient {
                        cur: theater_cur.as_ref(),
                        prev: theater_prev.as_ref(),
                        crossfade_alpha: theater_alpha,
                        fallback: backdrop_fallback,
                        time_secs,
                        strength: 0.24,
                    },
                };

                paint_backdrop_and_atmosphere(
                    ui,
                    bg_rect,
                    tokens,
                    backdrop_mode,
                    glow_color,
                );
                paint_bottom_spectrum_aura(ui.painter(), bg_rect, &spectrum_bands, glow_color);

                if is_playing && (theater_cur.is_some() || backdrop_fallback.is_some()) {
                    ctx.request_repaint();
                }

                let cover = CoverVisual {
                    cur: tex_info,
                    prev: cover_prev,
                    fade_alpha: cover_alpha,
                };
                let reactive_glow = (app.appearance.theme.audio_reactive_glow && is_showing_playing && is_playing)
                    .then_some((glow_color, bass_energy));

                let stage_double_clicked = match effective_layout {
                    TheaterLayoutMode::Cinema => draw_cinema_stage(
                        ui,
                        bg_rect,
                        tokens,
                        &cover,
                        dock_meta.as_deref(),
                        target_track.as_ref(),
                        bottom_reserve,
                    ),
                    TheaterLayoutMode::Focus => draw_focus_stage(
                        ui,
                        bg_rect,
                        tokens,
                        &cover,
                        dock_meta.as_deref(),
                        target_track.as_ref(),
                        reactive_glow,
                        bottom_reserve,
                    ),
                    TheaterLayoutMode::Lyrics => {
                        let out = draw_lyrics_stage(
                            ui,
                            bg_rect,
                            tokens,
                            &cover,
                            dock_meta.as_deref(),
                            target_track.as_ref(),
                            target_tid,
                            is_showing_playing,
                            live_ms,
                            &app.lyrics,
                            &mut app.artwork_fullscreen.lyrics_last_scrolled,
                            glow_color,
                            STAGE_BOTTOM_RESERVE,
                        );
                        seek_from_lyrics = out.seek_ms;
                        out.double_clicked
                    }
                };
                if stage_double_clicked {
                    double_clicked = true;
                }
            }

            if double_clicked {
                request_close = true;
            }

            let top_mode = if video_clip_mode.is_some() {
                TopBarMode::Video(dock_meta.as_deref())
            } else {
                TopBarMode::Artwork {
                    slide_index,
                    slide_count,
                }
            };
            let top_out = draw_top_bar(
                app,
                ctx,
                ui,
                geom.top_bar_rect,
                tokens,
                hud_alpha,
                top_mode,
            );
            if top_out.close {
                request_close = true;
            }
            if top_out.advance_slide {
                advance_slide = true;
            }

            if let Some(ref line_text) = lyric_line {
                let lyric_y = bg_rect.bottom() - STAGE_BOTTOM_RESERVE - 18.0;
                draw_synced_lyric_line(ui, bg_rect, line_text, lyric_y);
            }

            draw_transport_hud(
                app,
                ui,
                geom.hud_rect,
                tokens,
                is_playing,
                hud_alpha,
            );
        });

    if advance_slide {
        let interval = app.appearance.theme.artist_slideshow_secs.max(12);
        app.artwork_fullscreen.theater_slideshow.advance(interval);
    }
    if let Some(ms) = seek_from_lyrics {
        app.seek_to_ms(ms);
    }
    if request_close {
        app.artwork_fullscreen.close(ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::backdrop::{build_feathered_image_mesh, paint_bottom_spectrum_aura};
    use super::backdrop_policy::{
        TheaterRenderPlan, classify_theater_render, compute_editorial_split_rect,
    };
    use super::hud::STAGE_BOTTOM_RESERVE;
    use super::showcase::{
        compute_focus_layout, compute_showcase_layout, compute_video_stage_rect, format_audio_spec,
    };
    use eframe::egui::{self, Color32, Pos2, Vec2};
    use rb_core::Track;
    use std::path::PathBuf;

    #[test]
    fn theater_render_plan_guards_against_pixelation_and_ratio_mismatch() {
        let hd = Vec2::new(1920.0, 1080.0);
        let qhd = Vec2::new(2560.0, 1440.0);

        assert_eq!(
            classify_theater_render(hd, Vec2::new(2560.0, 1440.0), false),
            TheaterRenderPlan::SharpFill
        );
        assert_eq!(
            classify_theater_render(hd, Vec2::new(1920.0, 1280.0), false),
            TheaterRenderPlan::SharpFill
        );
        assert_eq!(
            classify_theater_render(hd, Vec2::new(1900.0, 1900.0), false),
            TheaterRenderPlan::SharpFill
        );
        assert_eq!(
            classify_theater_render(qhd, Vec2::new(1900.0, 1900.0), false),
            TheaterRenderPlan::SharpFill
        );
        assert_eq!(
            classify_theater_render(hd, Vec2::new(1600.0, 1200.0), false),
            TheaterRenderPlan::SharpFill
        );
        assert_eq!(
            classify_theater_render(hd, Vec2::new(1200.0, 1200.0), false),
            TheaterRenderPlan::EditorialSplit {
                max_scale: 1.12,
                ambient_strength: 0.20,
            }
        );
        assert_eq!(
            classify_theater_render(qhd, Vec2::new(800.0, 800.0), false),
            TheaterRenderPlan::EditorialSplit {
                max_scale: 1.0,
                ambient_strength: 0.34,
            }
        );
        assert_eq!(
            classify_theater_render(hd, Vec2::new(500.0, 500.0), false),
            TheaterRenderPlan::AmbientOnly
        );
        assert!(matches!(
            classify_theater_render(hd, Vec2::new(700.0, 1200.0), false),
            TheaterRenderPlan::EditorialSplit { .. }
        ));
        assert_eq!(
            classify_theater_render(hd, Vec2::new(420.0, 420.0), true),
            TheaterRenderPlan::AmbientOnly
        );
    }

    #[test]
    fn cinema_cover_never_overlaps_editorial_split_artist_photo() {
        for (w, h) in [(800.0_f32, 600.0_f32), (1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0)] {
            let bg = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(w, h));
            let showcase = compute_showcase_layout(bg, Vec2::new(1000.0, 1000.0), STAGE_BOTTOM_RESERVE);
            for img_sz in [Vec2::new(700.0, 1200.0), Vec2::new(1200.0, 1200.0), Vec2::new(800.0, 600.0)] {
                let editorial = compute_editorial_split_rect(bg, img_sz, 1.12);
                assert!(
                    editorial.left() > showcase.cover_rect.right(),
                    "editorial artist photo ({}) overlapped cover ({}) at {w}x{h} for {img_sz:?}",
                    editorial.left(),
                    showcase.cover_rect.right(),
                );
            }
        }
    }

    #[test]
    fn cinema_focus_and_video_layouts_stay_within_small_and_large_viewports() {
        for (w, h) in [(800.0_f32, 600.0_f32), (1920.0, 1080.0)] {
            let bg = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(w, h));
            let layout = compute_showcase_layout(bg, Vec2::new(1000.0, 1000.0), STAGE_BOTTOM_RESERVE);
            assert!(layout.cover_rect.left() >= bg.left());
            assert!(layout.cover_rect.bottom() <= bg.bottom() - STAGE_BOTTOM_RESERVE + 0.5);
            assert!(layout.meta_rect.left() > layout.cover_rect.right());
            assert!(layout.meta_rect.right() <= bg.right());

            let focus = compute_focus_layout(bg, Vec2::new(1000.0, 1000.0), STAGE_BOTTOM_RESERVE);
            assert!(focus.cover_rect.left() >= bg.left() && focus.cover_rect.right() <= bg.right());
            assert!(focus.cover_rect.top() >= bg.top());
            assert!(focus.meta_rect.bottom() <= bg.bottom() - STAGE_BOTTOM_RESERVE + 0.5);

            let video = compute_video_stage_rect(bg, Vec2::new(1280.0, 640.0));
            assert!(video.left() >= bg.left() && video.right() <= bg.right());
            assert!(video.top() >= bg.top() && video.bottom() <= bg.bottom());
            assert!((video.width() - w).abs() < 1.0);
        }
    }

    #[test]
    fn feathered_editorial_mesh_tessellates_cleanly() {
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let mesh = build_feathered_image_mesh(
                egui::TextureId::default(),
                egui::Rect::from_min_size(Pos2::new(400.0, 40.0), Vec2::new(600.0, 800.0)),
                egui::Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                235,
                0.32,
                0.08,
                0.08,
                0.18,
            );
            ui.painter().add(egui::Shape::mesh(mesh));
        });
        out.textures_delta.clear();
        let clipped = ctx.tessellate(out.shapes, out.pixels_per_point);
        assert!(!clipped.is_empty());
    }

    #[test]
    fn format_audio_spec_formats_lossless_and_lossy_tracks() {
        let mut flac = Track::new_stream(PathBuf::from("test.flac"), Some("Song"));
        flac.audio.codec = "flac".to_string();
        flac.audio.bit_depth = Some(24);
        flac.audio.sample_rate = 96_000;
        assert_eq!(
            format_audio_spec(Some(&flac)).as_deref(),
            Some("FLAC · 24-bit · 96 kHz")
        );

        let mut mp3 = Track::new_stream(PathBuf::from("test.mp3"), Some("Song"));
        mp3.audio.codec = "mp3".to_string();
        mp3.audio.bitrate_kbps = Some(320);
        assert_eq!(
            format_audio_spec(Some(&mp3)).as_deref(),
            Some("MP3 · 320 kbps")
        );
    }

    #[test]
    fn bottom_spectrum_aura_tessellates_cleanly_without_nan_at_right_edge() {
        let ctx = egui::Context::default();
        let mut bands = [0.4_f32; rb_audio::SPECTRUM_BANDS];
        bands[rb_audio::SPECTRUM_BANDS - 1] = 0.85;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    Pos2::ZERO,
                    Vec2::new(1920.0, 1080.0),
                )),
                ..Default::default()
            },
            |ui| {
                let bg = ui.ctx().content_rect();
                paint_bottom_spectrum_aura(ui.painter(), bg, &bands, Color32::LIGHT_GREEN);
            },
        );
        out.textures_delta.clear();
        let clipped = ctx.tessellate(out.shapes, out.pixels_per_point);
        assert!(!clipped.is_empty());
    }
}
