use super::{TheaterFitMode, TheaterLayoutMode};
use crate::KassetteApp;
use crate::icons::{IconKind, icon_button, primary_play_button};
use crate::player_bar::DockTrackMeta;
use crate::theme::ThemeTokens;
use crate::widgets::draw_timed_waveform_seekbar;
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Stroke, Vec2};

pub(super) struct HudGeometry {
    pub(super) top_bar_rect: Rect,
    pub(super) hud_rect: Rect,
    pub(super) hud_height: f32,
}

pub(super) fn compute_hud_geometry(bg_rect: Rect, layout_mode: TheaterLayoutMode) -> HudGeometry {
    let top_bar_rect = Rect::from_min_max(
        Pos2::new(bg_rect.left() + 18.0, bg_rect.top() + 14.0),
        Pos2::new(bg_rect.right() - 18.0, bg_rect.top() + 46.0),
    );
    let hud_height = match layout_mode {
        TheaterLayoutMode::Showcase => 78.0,
        TheaterLayoutMode::Center => 116.0,
    };
    let hud_w = 560.0_f32.min((bg_rect.width() - 32.0).max(260.0));
    let hud_rect = Rect::from_center_size(
        Pos2::new(bg_rect.center().x, bg_rect.bottom() - hud_height * 0.5 - 12.0),
        Vec2::new(hud_w, hud_height),
    );
    HudGeometry {
        top_bar_rect,
        hud_rect,
        hud_height,
    }
}

pub(super) enum TopBarMode<'a> {
    Artwork,
    Video(Option<&'a DockTrackMeta>),
}

pub(super) fn draw_top_bar(
    app: &mut KassetteApp,
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    rect: Rect,
    tokens: &ThemeTokens,
    alpha: f32,
    mode: TopBarMode<'_>,
) -> bool {
    if alpha <= 0.01 {
        return false;
    }
    let mut request_close = false;
    let mut top_ui = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    top_ui.set_opacity(alpha);

    if let TopBarMode::Video(Some(meta)) = mode {
        let title_w = (rect.width() - 230.0).max(120.0);
        let title_rect = Rect::from_min_size(rect.min, Vec2::new(title_w, rect.height()));
        let mut title_ui = top_ui.new_child(
            egui::UiBuilder::new()
                .max_rect(title_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        title_ui.set_clip_rect(title_rect);
        egui::Frame::new()
            .fill(tokens.bg_surface.gamma_multiply(0.72))
            .stroke(Stroke::new(1.0, tokens.border_subtle))
            .corner_radius(6.0)
            .inner_margin(egui::Margin::symmetric(10, 4))
            .show(&mut title_ui, |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(meta.title.as_str())
                            .strong()
                            .color(tokens.text_primary),
                    )
                    .truncate(),
                );
                if !meta.sub.is_empty() {
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("·  {}", meta.sub))
                                .small()
                                .color(tokens.text_muted),
                        )
                        .truncate(),
                    );
                }
            });
    }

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
            app.artwork_fullscreen.os_fullscreen_user_toggled = true;
            app.artwork_fullscreen.set_os(ctx, next);
        }
        if matches!(mode, TopBarMode::Video(_)) {
            let lbl = if app.artwork_fullscreen.video_fill {
                "Fill"
            } else {
                "Fit"
            };
            if ui
                .selectable_label(app.artwork_fullscreen.video_fill, lbl)
                .on_hover_text("Toggle video framing: Fit (entire frame uncropped) or Fill (edge-to-edge crop)")
                .clicked()
            {
                app.artwork_fullscreen.video_fill = !app.artwork_fullscreen.video_fill;
            }
            return;
        }
        if app.artwork_fullscreen.theater
            && ui
                .selectable_label(
                    app.artwork_fullscreen.fit_mode == TheaterFitMode::Fit,
                    app.artwork_fullscreen.fit_mode.label(),
                )
                .on_hover_text("Toggle backdrop framing: Fill (portrait top-crop) or Fit (entire photo uncropped)")
                .clicked()
        {
            app.artwork_fullscreen.fit_mode = app.artwork_fullscreen.fit_mode.toggled();
        }
        if ui
            .selectable_label(app.artwork_fullscreen.theater, "Theater")
            .on_hover_text("Toggle artist backdrop slideshow and Ken Burns motion")
            .clicked()
        {
            app.artwork_fullscreen.theater = !app.artwork_fullscreen.theater;
        }
        if ui
            .selectable_label(
                app.artwork_fullscreen.layout_mode == TheaterLayoutMode::Showcase,
                app.artwork_fullscreen.layout_mode.label(),
            )
            .on_hover_text("Switch between floating Showcase layout and large Center artwork")
            .clicked()
        {
            app.artwork_fullscreen.layout_mode = app.artwork_fullscreen.layout_mode.toggled();
        }
    });
    request_close
}

pub(super) fn draw_synced_lyric_pill(
    ui: &mut egui::Ui,
    bg_rect: Rect,
    tokens: &ThemeTokens,
    line_text: &str,
    y_center: f32,
) {
    let lyr_w = 680.0_f32.min((bg_rect.width() - 48.0).max(260.0));
    let lyr_rect = Rect::from_center_size(Pos2::new(bg_rect.center().x, y_center), Vec2::new(lyr_w, 28.0));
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
                        RichText::new(line_text)
                            .size(13.5)
                            .color(tokens.text_primary),
                    )
                    .truncate(),
                );
            });
    });
}

pub(super) enum HudTitle<'a> {
    Hidden,
    Show(Option<&'a DockTrackMeta>),
}

pub(super) fn draw_transport_hud(
    app: &mut KassetteApp,
    ui: &mut egui::Ui,
    hud_rect: Rect,
    tokens: &ThemeTokens,
    title: HudTitle<'_>,
    is_playing: bool,
    alpha: f32,
) {
    if alpha <= 0.01 {
        return;
    }
    let mut hud_ui = ui.new_child(egui::UiBuilder::new().max_rect(hud_rect));
    hud_ui.set_opacity(alpha);

    let border_col = Color32::from_rgba_unmultiplied(
        tokens.border_subtle.r(),
        tokens.border_subtle.g(),
        tokens.border_subtle.b(),
        ((tokens.border_subtle.a() as f32) * 0.9).round() as u8,
    );
    egui::Frame::new()
        .fill(tokens.bg_surface.gamma_multiply(0.88))
        .stroke(Stroke::new(1.0, border_col))
        .corner_radius(12.0)
        .inner_margin(egui::Margin::symmetric(16, 8))
        .show(&mut hud_ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                if let HudTitle::Show(meta_opt) = title {
                    if let Some(meta) = meta_opt {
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
                }

                let spacing_x = ui.spacing().item_spacing.x;
                let btns_w = 26.0 + 34.0 + 26.0 + spacing_x * 2.0;
                let row_w = ui.available_width().max(btns_w);
                let (btn_row_rect, _) =
                    ui.allocate_exact_size(Vec2::new(row_w, 30.0), egui::Sense::hover());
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
                    if is_playing {
                        "Pause (Space)"
                    } else {
                        "Play (Space)"
                    },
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
                if let Some((new_ms, committed)) =
                    draw_timed_waveform_seekbar(ui, seek_row_w, pos_ms, dur_ms, peaks, tokens)
                {
                    app.handle_seekbar_interaction(new_ms, committed);
                }
            });
        });
}

