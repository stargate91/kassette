use super::{TheaterFitMode, TheaterLayoutMode};
use crate::KassetteApp;
use crate::i18n::{t, tf};
use crate::icons::{IconKind, icon_button, primary_play_button};
use crate::player_bar::DockTrackMeta;
use crate::theme::ThemeTokens;
use crate::widgets::{draw_timed_cinema_seekbar, mute_button, volume_slider};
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
        TheaterLayoutMode::Showcase => 48.0,
        TheaterLayoutMode::Center => 74.0,
    };
    let hud_w = 780.0_f32.min((bg_rect.width() - 32.0).max(320.0));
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
            t("theater.exit_tip"),
            false,
            tokens.danger,
        )
        .clicked()
        {
            request_close = true;
        }
        let os_lbl = if app.artwork_fullscreen.os_fullscreen {
            t("theater.exit_os_fs")
        } else {
            t("theater.os_fs")
        };
        if ui
            .selectable_label(app.artwork_fullscreen.os_fullscreen, os_lbl)
            .on_hover_text(t("theater.os_fs_tip"))
            .clicked()
        {
            let next = !app.artwork_fullscreen.os_fullscreen;
            app.artwork_fullscreen.os_fullscreen_user_toggled = true;
            app.artwork_fullscreen.set_os(ctx, next);
        }
        if matches!(mode, TopBarMode::Video(_)) {
            let lbl = if app.artwork_fullscreen.video_fill {
                t("theater.fill")
            } else {
                t("theater.fit")
            };
            if ui
                .selectable_label(app.artwork_fullscreen.video_fill, lbl)
                .on_hover_text(t("theater.video_fit_tip"))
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
                .on_hover_text(t("theater.backdrop_fit_tip"))
                .clicked()
        {
            app.artwork_fullscreen.fit_mode = app.artwork_fullscreen.fit_mode.toggled();
        }
        if ui
            .selectable_label(app.artwork_fullscreen.theater, t("theater.theater"))
            .on_hover_text(t("theater.theater_tip"))
            .clicked()
        {
            app.artwork_fullscreen.theater = !app.artwork_fullscreen.theater;
        }
        if ui
            .selectable_label(
                app.artwork_fullscreen.layout_mode == TheaterLayoutMode::Showcase,
                app.artwork_fullscreen.layout_mode.label(),
            )
            .on_hover_text(t("theater.layout_tip"))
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
        ((tokens.border_subtle.a() as f32) * 0.85).round() as u8,
    );
    let show_title = matches!(title, HudTitle::Show(_));
    let corner_r = if show_title { 14.0 } else { 22.0 };
    let pad_y = if show_title { 6 } else { 5 };
    egui::Frame::new()
        .fill(tokens.bg_surface.gamma_multiply(0.84))
        .stroke(Stroke::new(1.0, border_col))
        .corner_radius(corner_r)
        .inner_margin(egui::Margin::symmetric(14, pad_y))
        .show(&mut hud_ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                if let HudTitle::Show(meta_opt) = title {
                    if let Some(meta) = meta_opt {
                        let line = if meta.sub.is_empty() {
                            meta.title.clone()
                        } else {
                            format!("{}  ·  {}", meta.title, meta.sub)
                        };
                        ui.add(
                            egui::Label::new(
                                RichText::new(line)
                                    .size(13.0)
                                    .strong()
                                    .color(tokens.text_primary),
                            )
                            .truncate(),
                        );
                    } else {
                        ui.label(
                            RichText::new(t("player.nothing_playing"))
                                .size(13.0)
                                .strong()
                                .color(tokens.text_muted),
                        );
                    }
                }

                let row_w = ui.available_width().max(260.0);
                let (row_rect, _) =
                    ui.allocate_exact_size(Vec2::new(row_w, 34.0), egui::Sense::hover());

                let (left_rect, center_rect, right_rect, vol_slider_w, pct_w, show_vol_pct) =
                    compute_transport_row_layout(row_rect);
                let center_w = center_rect.width();

                // Left: Prev / Play-Pause / Next
                let mut left_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(left_rect)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                left_ui.spacing_mut().item_spacing.x = 4.0;
                if icon_button(
                    &mut left_ui,
                    IconKind::Prev,
                    Vec2::new(24.0, 24.0),
                    t("player.previous_track"),
                    false,
                    tokens.accent,
                )
                .clicked()
                {
                    app.play_prev();
                }
                if primary_play_button(
                    &mut left_ui,
                    is_playing,
                    tokens.accent,
                    if is_playing {
                        t("player.pause_tip")
                    } else {
                        t("player.play_tip")
                    },
                )
                .clicked()
                {
                    app.toggle_play_pause();
                }
                if icon_button(
                    &mut left_ui,
                    IconKind::Next,
                    Vec2::new(24.0, 24.0),
                    t("player.next_track"),
                    false,
                    tokens.accent,
                )
                .clicked()
                {
                    app.play_next();
                }

                // Center: Slim Cinema Seekbar
                let mut center_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(center_rect)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                let dur_ms = app.active_duration_ms().max(1);
                let live_ms = app.active_position_ms().min(dur_ms);
                let pos_ms = app.seeking_ms.unwrap_or(live_ms);
                if let Some((new_ms, committed)) =
                    draw_timed_cinema_seekbar(&mut center_ui, center_w, pos_ms, dur_ms, tokens)
                {
                    app.handle_seekbar_interaction(new_ms, committed);
                }

                // Right: Mute + Volume Slider (+ % on desktop widths)
                let mut right_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(right_rect)
                        .layout(egui::Layout::right_to_left(egui::Align::Center)),
                );
                right_ui.spacing_mut().item_spacing.x = 5.0;
                if show_vol_pct {
                    let vol_pct = if app.playback.muted {
                        t("player.mute_label").to_string()
                    } else {
                        format!("{:3}%", (app.playback.volume * 100.0).round() as u32)
                    };
                    right_ui.add_sized(
                        [pct_w, 18.0],
                        egui::Label::new(
                            RichText::new(vol_pct)
                                .monospace()
                                .size(11.0)
                                .color(tokens.text_muted),
                        ),
                    );
                }
                let mut ui_vol = app.playback.volume;
                let vol_s = format!("{}", (app.playback.volume * 100.0).round() as u32);
                let vol_resp = volume_slider(&mut right_ui, &mut ui_vol, vol_slider_w, 18.0)
                    .on_hover_text(tf("player.volume_pct", &[("pct", &vol_s)]));
                if vol_resp.changed() {
                    app.apply_volume_change(ui_vol);
                }
                if mute_button(&mut right_ui, app.playback.muted, app.playback.volume, tokens)
                    .clicked()
                {
                    app.toggle_mute();
                }
            });
        });
}

fn compute_transport_row_layout(row_rect: Rect) -> (Rect, Rect, Rect, f32, f32, bool) {
    let row_w = row_rect.width();
    let left_w = 92.0_f32;
    let show_vol_pct = row_w >= 520.0;
    let vol_slider_w = if row_w >= 520.0 { 72.0 } else { 52.0 };
    let mute_w = 22.0_f32;
    let item_gap = 5.0_f32;
    let pct_w = 34.0_f32;
    let right_w = mute_w
        + item_gap
        + vol_slider_w
        + if show_vol_pct { item_gap + pct_w } else { 0.0 };
    let gap = 12.0_f32;
    let center_w = (row_w - left_w - right_w - gap * 2.0).max(60.0);

    let left_rect = Rect::from_min_size(row_rect.min, Vec2::new(left_w, row_rect.height()));
    let right_rect = Rect::from_min_size(
        Pos2::new(row_rect.right() - right_w, row_rect.top()),
        Vec2::new(right_w, row_rect.height()),
    );
    let center_rect = Rect::from_min_size(
        Pos2::new(left_rect.right() + gap, row_rect.top()),
        Vec2::new(center_w, row_rect.height()),
    );
    (left_rect, center_rect, right_rect, vol_slider_w, pct_w, show_vol_pct)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{ThemeConfig, ThemeTokens};

    #[test]
    fn transport_hud_right_controls_never_overlap_seekbar_duration() {
        let ctx = egui::Context::default();
        let tokens = ThemeTokens::from_config(&ThemeConfig::default(), None);

        for row_w in [752.0_f32, 520.0, 340.0, 292.0] {
            let mut center_right = 0.0_f32;
            let mut mute_left = 0.0_f32;
            let mut slider_w = 0.0_f32;
            let mut spacing_restored = false;

            let mut out = ctx.run_ui(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let (row_rect, _) =
                        ui.allocate_exact_size(Vec2::new(row_w, 34.0), egui::Sense::hover());
                    let (_, center_rect, right_rect, vol_slider_w, pct_w, show_vol_pct) =
                        compute_transport_row_layout(row_rect);
                    center_right = center_rect.right();

                    let mut right_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(right_rect)
                            .layout(egui::Layout::right_to_left(egui::Align::Center)),
                    );
                    right_ui.spacing_mut().item_spacing.x = 5.0;
                    if show_vol_pct {
                        right_ui.add_sized([pct_w, 18.0], egui::Label::new("100%"));
                    }
                    let orig_slider_w = right_ui.spacing().slider_width;
                    let mut vol = 1.0_f32;
                    let s_resp = volume_slider(&mut right_ui, &mut vol, vol_slider_w, 18.0);
                    slider_w = s_resp.rect.width();
                    spacing_restored = (right_ui.spacing().slider_width - orig_slider_w).abs() < 0.01;
                    let m_resp = mute_button(&mut right_ui, false, vol, &tokens);
                    mute_left = m_resp.rect.left();
                });
            });
            out.textures_delta.clear();

            assert!(spacing_restored, "slider_width not restored at row_w={row_w}");
            assert!(
                slider_w <= if row_w >= 520.0 { 72.5 } else { 52.5 },
                "slider exceeded target width at row_w={row_w}: {slider_w}"
            );
            assert!(
                mute_left >= center_right + 11.0,
                "mute button overlaps seekbar at row_w={row_w}: mute_left={mute_left} center_right={center_right}"
            );
        }
    }
}

