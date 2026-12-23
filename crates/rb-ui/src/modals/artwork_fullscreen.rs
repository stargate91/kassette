use crate::KassetteApp;
use crate::artist_art::ArtistArtState;
use crate::icons::{IconKind, icon_button, paint_icon, primary_play_button};
use crate::jobs::BgJobMsg;
use crate::panes::artwork::{fit_size_preserving_aspect, resolve_artwork_target_tid};
use crate::slideshow::{ArtistSlideshowTrack, compute_ken_burns_uv, crossfade_alpha};
use crate::theme::ThemeTokens;
use crate::widgets::draw_timed_waveform_seekbar;
use crossbeam_channel::Sender;
use eframe::egui;
use egui::{Color32, Pos2, Rect, RichText, Sense, Stroke, TextureHandle, Vec2};
use rb_core::{PlaybackState, Track, TrackId};
use std::path::PathBuf;
use std::time::Instant;

const THEATER_CROSSFADE_SECS: f32 = 0.9;

pub(crate) struct ArtworkFullscreenState {
    pub(crate) open: bool,
    pub(crate) theater: bool,
    pub(crate) os_fullscreen: bool,
    pub(crate) prev_maximized: bool,
    theater_slideshow: ArtistSlideshowTrack,
    theater_shown_path: Option<PathBuf>,
    theater_prev_tex: Option<TextureHandle>,
    theater_fade_started: Option<Instant>,
}

impl Default for ArtworkFullscreenState {
    fn default() -> Self {
        Self {
            open: false,
            theater: true,
            os_fullscreen: false,
            prev_maximized: false,
            theater_slideshow: ArtistSlideshowTrack::default(),
            theater_shown_path: None,
            theater_prev_tex: None,
            theater_fade_started: None,
        }
    }
}

impl ArtworkFullscreenState {
    pub(crate) fn set_os(&mut self, ctx: &egui::Context, enable: bool) {
        if self.os_fullscreen == enable {
            return;
        }
        self.os_fullscreen = enable;
        if enable {
            let was_max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            self.prev_maximized = was_max;
            if was_max {
                // On Windows, winit's WM_NCCALCSIZE clamps an undecorated maximized window
                // to rcWork (excluding the taskbar), leaving an unpainted bottom strip in fullscreen.
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            if self.prev_maximized {
                self.prev_maximized = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            }
        }
    }

    pub(crate) fn close(&mut self, ctx: &egui::Context) {
        self.open = false;
        self.set_os(ctx, false);
        self.theater_prev_tex = None;
        self.theater_fade_started = None;
    }

    /// Updates and returns `(current_texture, prev_texture, crossfade_alpha)` for fullscreen Theater mode.
    fn sync_theater_slides(
        &mut self,
        ctx: &egui::Context,
        track: Option<&Track>,
        slideshow_secs: u64,
        artist_art: &mut ArtistArtState,
        bg_tx: &Sender<BgJobMsg>,
    ) -> (Option<TextureHandle>, Option<TextureHandle>, f32) {
        let (artist_opt, bundle) = artist_art.resolve_for_track(track);
        let slides = bundle.backdrop_paths().to_vec();
        let interval_secs = slideshow_secs.max(12);
        let target_path = self
            .theater_slideshow
            .sync(ctx, artist_opt, slides, interval_secs)
            .map(std::path::Path::to_path_buf);

        let cur_tex = target_path
            .as_deref()
            .and_then(|p| artist_art.get_or_request_image(bg_tx, p, 1920).cloned());

        if let (Some(target), Some(_)) = (&target_path, &cur_tex)
            && self.theater_shown_path.as_ref() != Some(target)
        {
            if let Some(prev_p) = self.theater_shown_path.as_deref() {
                self.theater_prev_tex = artist_art.get_cached_texture(prev_p, 1920).cloned();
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
    let tex_info = target_tid.and_then(|tid| {
        app.get_track(tid).and_then(|t| {
            let mut cache = app.artwork_cache.borrow_mut();
            cache
                .get_or_request_full_with_size(tid, &t.path)
                .or_else(|| {
                    cache
                        .get_or_request_thumb_for_track(t)
                        .map(|(id, _)| (id, Vec2::splat(144.0)))
                })
        })
    });

    let target_track = target_tid.and_then(|tid| app.get_track(tid).cloned());
    let (theater_cur, theater_prev, theater_alpha) = if app.artwork_fullscreen.theater {
        app.artwork_fullscreen.sync_theater_slides(
            ctx,
            target_track.as_ref(),
            app.theme.artist_slideshow_secs,
            &mut app.artist_art,
            &app.bg_tx,
        )
    } else {
        (None, None, 1.0)
    };
    let dur_ms = app.audio.metrics.duration_ms().max(1);
    let live_ms = app.audio.metrics.position_ms().min(dur_ms);
    let lyric_line = if app.artwork_fullscreen.theater {
        app.playback
            .playing_track_id
            .and_then(|ptid| active_synced_lyric_line(app, ptid, live_ms))
            .map(str::to_string)
    } else {
        None
    };

    let mut request_close = false;
    let is_playing = app.audio.metrics.state() == PlaybackState::Playing;
    let bass_aura = if app.theme.audio_reactive_glow && is_playing {
        app.visualizers.spectrum_visual.bass_energy
    } else {
        0.0
    };

    egui::Area::new(egui::Id::unique("kassette_artwork_fullscreen"))
        .fixed_pos(screen.min)
        .constrain(false)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            let (bg_rect, bg_resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            let time_secs = if is_playing {
                ctx.input(|i| i.time)
            } else {
                0.0
            };
            let theater_fallback = if app.artwork_fullscreen.theater && theater_cur.is_none() {
                app.backdrop.texture.clone()
            } else {
                None
            };
            let has_theater_bg = app.artwork_fullscreen.theater
                && (theater_cur.is_some() || theater_fallback.is_some());

            let solid_alpha = if has_theater_bg { 255 } else { 242 };
            let bg_col = Color32::from_rgba_unmultiplied(
                tokens.bg_canvas.r(),
                tokens.bg_canvas.g(),
                tokens.bg_canvas.b(),
                solid_alpha,
            );
            ui.painter().rect_filled(bg_rect, 0.0, bg_col);

            if has_theater_bg {
                let painter = ui.painter();
                if let Some(ref cur) = theater_cur {
                    if theater_alpha < 1.0
                        && let Some(ref prev) = theater_prev
                    {
                        let prev_a = ((230.0 * (1.0 - theater_alpha)).round() as u8).max(1);
                        let prev_uv =
                            compute_ken_burns_uv(bg_rect.size(), prev.resolution(), time_secs);
                        painter.image(
                            prev.id(),
                            bg_rect,
                            prev_uv,
                            Color32::from_rgba_unmultiplied(255, 255, 255, prev_a),
                        );
                    }
                    let cur_a = ((230.0 * theater_alpha).round() as u8).max(1);
                    let cur_uv =
                        compute_ken_burns_uv(bg_rect.size(), cur.resolution(), time_secs);
                    painter.image(
                        cur.id(),
                        bg_rect,
                        cur_uv,
                        Color32::from_rgba_unmultiplied(255, 255, 255, cur_a),
                    );
                } else if let Some(ref fb) = theater_fallback {
                    let fb_uv = compute_ken_burns_uv(bg_rect.size(), fb.resolution(), time_secs);
                    painter.image(
                        fb.id(),
                        bg_rect,
                        fb_uv,
                        Color32::from_rgba_unmultiplied(255, 255, 255, 190),
                    );
                }
                // Contrast scrim for crisp foreground album cover, lyrics, and transport HUD
                painter.rect_filled(
                    bg_rect,
                    0.0,
                    Color32::from_rgba_unmultiplied(
                        tokens.bg_canvas.r(),
                        tokens.bg_canvas.g(),
                        tokens.bg_canvas.b(),
                        145,
                    ),
                );
                if is_playing {
                    ctx.request_repaint();
                }
            }
            if bg_resp.double_clicked() {
                request_close = true;
            }

            // Top bar controls (Theater toggle + OS Fullscreen toggle + Close)
            let top_bar_rect = Rect::from_min_max(
                Pos2::new(bg_rect.left() + 18.0, bg_rect.top() + 14.0),
                Pos2::new(bg_rect.right() - 18.0, bg_rect.top() + 46.0),
            );
            let mut top_ui = ui.new_child(egui::UiBuilder::new().max_rect(top_bar_rect));
            top_ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_button(
                    ui,
                    IconKind::Close,
                    Vec2::splat(26.0),
                    "Exit Fullscreen (Esc / Double-click)",
                    false,
                    tokens.danger,
                )
                .clicked()
                {
                    request_close = true;
                }
                let os_lbl = if app.artwork_fullscreen.os_fullscreen {
                    "Exit OS Fullscreen"
                } else {
                    "OS Fullscreen"
                };
                if ui
                    .selectable_label(app.artwork_fullscreen.os_fullscreen, os_lbl)
                    .on_hover_text("Toggle monitor-wide OS fullscreen")
                    .clicked()
                {
                    let next = !app.artwork_fullscreen.os_fullscreen;
                    app.artwork_fullscreen.set_os(ctx, next);
                }
                if ui
                    .selectable_label(app.artwork_fullscreen.theater, "Theater")
                    .on_hover_text("Toggle artist backdrop slideshow and Ken Burns motion")
                    .clicked()
                {
                    app.artwork_fullscreen.theater = !app.artwork_fullscreen.theater;
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new("Double-click or press Esc to exit")
                            .small()
                            .color(tokens.text_muted),
                    );
                });
            });

            // Center artwork frame
            let lyric_reserve = if lyric_line.is_some() { 38.0 } else { 0.0 };
            let hud_reserve = 122.0;
            let art_area = Rect::from_min_max(
                Pos2::new(bg_rect.left() + 36.0, bg_rect.top() + 56.0),
                Pos2::new(
                    bg_rect.right() - 36.0,
                    (bg_rect.bottom() - hud_reserve - lyric_reserve - 16.0)
                        .max(bg_rect.top() + 160.0),
                ),
            );
            let mut art_ui = ui.new_child(egui::UiBuilder::new().max_rect(art_area));
            if let Some((tex_id, native_size)) = tex_info {
                let fitted = fit_size_preserving_aspect(art_area.size(), native_size);
                let img_resp = art_ui
                    .centered_and_justified(|ui| {
                        ui.add(
                            egui::Image::new((tex_id, fitted))
                                .corner_radius(10.0)
                                .sense(Sense::click()),
                        )
                    })
                    .inner;
                if img_resp.double_clicked() {
                    request_close = true;
                }
                let r = img_resp.rect;
                let p = ui.painter();
                if bass_aura > 0.001 {
                    p.rect_stroke(
                        r.expand(3.0 + bass_aura * 5.0),
                        13.0,
                        Stroke::new(3.5, tokens.accent.gamma_multiply(0.45 * bass_aura)),
                        egui::StrokeKind::Outside,
                    );
                }
                p.rect_stroke(
                    r,
                    10.0,
                    Stroke::new(1.0, tokens.border_subtle),
                    egui::StrokeKind::Outside,
                );
            } else {
                let placeholder_side = art_area.width().min(art_area.height()).clamp(120.0, 320.0);
                let p_rect = Rect::from_center_size(art_area.center(), Vec2::splat(placeholder_side));
                let p_resp = ui.interact(
                    p_rect,
                    egui::Id::unique("fullscreen_art_placeholder"),
                    Sense::click(),
                );
                let p = ui.painter_at(p_rect);
                p.rect_filled(p_rect, 12.0, tokens.bg_elevated);
                p.rect_stroke(
                    p_rect,
                    12.0,
                    Stroke::new(1.0, tokens.border_subtle),
                    egui::StrokeKind::Inside,
                );
                paint_icon(
                    &p,
                    p_rect.shrink(placeholder_side * 0.28),
                    IconKind::Disc,
                    tokens.text_muted,
                );
                if p_resp.double_clicked() {
                    request_close = true;
                }
            }

            // Optional Theater active synced lyric line above transport HUD
            if let Some(ref line_text) = lyric_line {
                let lyr_w = 680.0_f32.min((bg_rect.width() - 48.0).max(260.0));
                let lyr_rect = Rect::from_center_size(
                    Pos2::new(bg_rect.center().x, bg_rect.bottom() - hud_reserve - 24.0),
                    Vec2::new(lyr_w, 28.0),
                );
                let mut lyr_ui = ui.new_child(egui::UiBuilder::new().max_rect(lyr_rect));
                lyr_ui.vertical_centered(|ui| {
                    egui::Frame::new()
                        .fill(tokens.bg_surface.gamma_multiply(0.84))
                        .stroke(Stroke::new(1.0, tokens.border_subtle))
                        .corner_radius(14.0)
                        .inner_margin(egui::Margin::symmetric(14, 4))
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(line_text.as_str())
                                        .size(13.5)
                                        .color(tokens.text_primary),
                                )
                                .truncate(),
                            );
                        });
                });
            }

            // Bottom Now Playing & Transport HUD
            let hud_w = 560.0_f32.min((bg_rect.width() - 32.0).max(260.0));
            let hud_rect = Rect::from_center_size(
                Pos2::new(bg_rect.center().x, bg_rect.bottom() - hud_reserve * 0.5 - 6.0),
                Vec2::new(hud_w, hud_reserve - 10.0),
            );
            let mut hud_ui = ui.new_child(egui::UiBuilder::new().max_rect(hud_rect));
            let dock_meta = target_tid.and_then(|tid| crate::player_bar::cached_dock_meta(app, tid));
            egui::Frame::new()
                .fill(tokens.bg_surface.gamma_multiply(0.92))
                .stroke(Stroke::new(1.0, tokens.border_subtle))
                .corner_radius(10.0)
                .inner_margin(egui::Margin::symmetric(16, 8))
                .show(&mut hud_ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        if let Some(ref meta) = dock_meta {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(meta.title.as_str())
                                        .size(15.0)
                                        .strong()
                                        .color(tokens.text_primary),
                                )
                                .truncate(),
                            );
                            if !meta.sub.is_empty() {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(meta.sub.as_str())
                                            .small()
                                            .color(tokens.text_muted),
                                    )
                                    .truncate(),
                                );
                            }
                        } else {
                            ui.label(
                                RichText::new("Nothing playing")
                                    .strong()
                                    .color(tokens.text_muted),
                            );
                        }

                        let spacing_x = ui.spacing().item_spacing.x;
                        let btns_w = 26.0 + 34.0 + 26.0 + spacing_x * 2.0;
                        let row_w = ui.available_width().max(btns_w);
                        let (btn_row_rect, _) =
                            ui.allocate_exact_size(Vec2::new(row_w, 30.0), Sense::hover());
                        let btns_rect =
                            Rect::from_center_size(btn_row_rect.center(), Vec2::new(btns_w, 30.0));
                        let mut btns_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(btns_rect)
                                .layout(egui::Layout::left_to_right(egui::Align::Center)),
                        );
                        if icon_button(
                            &mut btns_ui,
                            IconKind::Prev,
                            Vec2::new(26.0, 26.0),
                            "Previous Track",
                            false,
                            tokens.accent,
                        )
                        .clicked()
                        {
                            app.play_prev();
                        }
                        if primary_play_button(
                            &mut btns_ui,
                            is_playing,
                            tokens.accent,
                            if is_playing { "Pause (Space)" } else { "Play (Space)" },
                        )
                        .clicked()
                        {
                            app.toggle_play_pause();
                        }
                        if icon_button(
                            &mut btns_ui,
                            IconKind::Next,
                            Vec2::new(26.0, 26.0),
                            "Next Track",
                            false,
                            tokens.accent,
                        )
                        .clicked()
                        {
                            app.play_next();
                        }

                        let seek_row_w = ui.available_width().max(120.0);
                        let dur_ms = app.audio.metrics.duration_ms().max(1);
                        let live_ms = app.audio.metrics.position_ms().min(dur_ms);
                        let pos_ms = app.seeking_ms.unwrap_or(live_ms);
                        let peaks = app
                            .playback
                            .playing_track_id
                            .and_then(|tid| app.caches.waveform.get(&tid))
                            .map(Vec::as_slice);
                        if let Some((new_ms, committed)) = draw_timed_waveform_seekbar(
                            ui,
                            seek_row_w,
                            pos_ms,
                            dur_ms,
                            peaks,
                            tokens,
                        ) {
                            app.handle_seekbar_interaction(new_ms, committed);
                        }
                    });
                });
        });

    if request_close {
        app.artwork_fullscreen.close(ctx);
    }
}

