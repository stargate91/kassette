use crate::KassetteApp;
use crate::color_utils::mix_color;
use crate::i18n::{playback_order_label, t, tf};
use crate::icons::{IconKind, icon_button, paint_icon, primary_play_button};
use crate::modals::PrefTab;
use crate::theme::{PlayerDockPosition, PlayerDockStyle, ThemeTokens};
use crate::widgets::{
    draw_peak_meter, draw_timed_cinema_seekbar, draw_timed_waveform_seekbar, mute_button,
    volume_slider,
};
use eframe::egui;
use egui::{Pos2, Rect, RichText, Sense, Stroke, Vec2};
use rb_core::{PlaybackOrder, PlaybackState};

pub(crate) fn draw_player_dock(
    app: &mut KassetteApp,
    ui: &mut egui::Ui,
    tokens: &ThemeTokens,
) {
    let bass_glow = if app.appearance.theme.audio_reactive_glow {
        app.visualizers.spectrum_visual.bass_energy
    } else {
        0.0
    };
    let panel = match app.appearance.theme.dock_position {
        PlayerDockPosition::Top => egui::Panel::top("player_dock"),
        PlayerDockPosition::Bottom => egui::Panel::bottom("player_dock"),
    };

    let stroke_col = mix_color(tokens.border_subtle, tokens.accent, bass_glow * 0.85);

    let compact = app.appearance.theme.dock_style == PlayerDockStyle::Compact;
    let margin = if compact {
        egui::Margin::symmetric(10, 3)
    } else {
        egui::Margin::symmetric(12, 8)
    };
    let frame = egui::Frame::new()
        .fill(tokens.header_fill(app.appearance.backdrop_rendered))
        .inner_margin(margin)
        .stroke(Stroke::new(1.0, stroke_col));

    let resp = panel.frame(frame).show(ui, |ui| {
        if compact {
            draw_compact_dock(app, ui, tokens);
        } else {
            draw_standard_dock(app, ui, tokens);
        }
    });

    if bass_glow > 0.005 {
        let r = resp.response.rect;
        let edge_y = match app.appearance.theme.dock_position {
            PlayerDockPosition::Bottom => r.top(),
            PlayerDockPosition::Top => r.bottom(),
        };
        let p = ui.painter();
        p.hline(
            r.left()..=r.right(),
            edge_y,
            Stroke::new(3.5, tokens.accent.gamma_multiply(0.08 + 0.22 * bass_glow)),
        );
        p.hline(
            r.left()..=r.right(),
            edge_y,
            Stroke::new(1.2, tokens.accent.gamma_multiply(0.24 + 0.62 * bass_glow)),
        );
    }
}

fn draw_compact_dock(app: &mut KassetteApp, ui: &mut egui::Ui, tokens: &ThemeTokens) {
    let total_w = ui.available_width().max(240.0);
    let dock_h = 24.0_f32;
    let gap = 12.0_f32;
    let (dock_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, dock_h), Sense::hover());

    let left_w = 149.0_f32.min((total_w * 0.35).max(110.0));
    let show_vol_pct = total_w >= 460.0;
    let vol_w = ((total_w - left_w - 220.0) * 0.25).clamp(44.0, 84.0);
    let right_w = 22.0 + 22.0 + vol_w + if show_vol_pct { 34.0 + 12.0 } else { 8.0 };

    let left_rect = Rect::from_min_size(dock_rect.min, Vec2::new(left_w, dock_h));
    let right_rect = Rect::from_min_size(
        Pos2::new(dock_rect.right() - right_w, dock_rect.top()),
        Vec2::new(right_w, dock_h),
    );
    let center_left = left_rect.right() + gap;
    let center_right = (right_rect.left() - gap).max(center_left + 80.0);
    let center_w = (center_right - center_left).max(80.0);
    let center_rect = Rect::from_min_size(
        Pos2::new(center_left, dock_rect.top()),
        Vec2::new(center_w, dock_h),
    );

    let mut left_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(left_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    left_ui.set_clip_rect(left_rect);
    left_ui.spacing_mut().item_spacing.x = 3.0;
    draw_transport_buttons(app, &mut left_ui, tokens, true);

    let mut center_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(center_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    center_ui.set_clip_rect(center_rect);
    let dur_ms = app.active_duration_ms().max(1);
    let pos_ms = app.seeking_ms.unwrap_or_else(|| app.active_position_ms().min(dur_ms));
    if let Some((new_ms, committed)) =
        draw_timed_cinema_seekbar(&mut center_ui, center_w, pos_ms, dur_ms, tokens)
    {
        app.handle_seekbar_interaction(new_ms, committed);
    }

    let mut right_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(right_rect)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    right_ui.set_clip_rect(right_rect);
    right_ui.spacing_mut().item_spacing.x = 4.0;
    draw_volume_and_eq(app, &mut right_ui, tokens, vol_w, show_vol_pct, true);
}

fn draw_standard_dock(app: &mut KassetteApp, ui: &mut egui::Ui, tokens: &ThemeTokens) {
    let total_w = ui.available_width().max(240.0);
    let gap = 16.0_f32;
    let min_center = 180.0_f32;
    let mut left_w = (total_w * 0.24).clamp(170.0, 320.0);
    let mut right_w = (total_w * 0.22).clamp(215.0, 300.0);
    let side_budget = (total_w - 2.0 * gap - min_center).max(160.0);
    if left_w + right_w > side_budget {
        let scale = side_budget / (left_w + right_w);
        left_w *= scale;
        right_w *= scale;
    }
    let dock_h = (ui.text_style_height(&egui::TextStyle::Body) * 3.0).clamp(56.0, 78.0);
    let (dock_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, dock_h), Sense::hover());

    // Pin left info to the left margin and right controls flush to the right margin
    // so short track titles never drag the center or right controls away from the edges.
    let left_rect = Rect::from_min_size(dock_rect.min, Vec2::new(left_w, dock_h));
    let right_rect = Rect::from_min_size(
        Pos2::new(dock_rect.right() - right_w, dock_rect.top()),
        Vec2::new(right_w, dock_h),
    );

    let avail_center_left = left_rect.right() + gap;
    let avail_center_right = right_rect.left() - gap;
    let avail_center_w = (avail_center_right - avail_center_left).max(120.0);
    let center_w = avail_center_w.min(760.0);
    let ideal_center_left = dock_rect.center().x - center_w * 0.5;
    let clamped_center_left = ideal_center_left
        .max(avail_center_left)
        .min((avail_center_right - center_w).max(avail_center_left));
    let center_rect = Rect::from_min_size(
        Pos2::new(clamped_center_left, dock_rect.top()),
        Vec2::new(center_w, dock_h),
    );

    // 1. LEFT ZONE: Mini Cover Art + Now Playing Track + Signal Path Badge
    let mut left_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(left_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    left_ui.set_clip_rect(left_rect);
    draw_dock_track_info(app, &mut left_ui, tokens, dock_h);

    // 2. CENTER ZONE: Transport Controls + Waveform Seekbar
    let mut center_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(center_rect)
            .layout(egui::Layout::top_down(egui::Align::Center)),
    );
    center_ui.set_clip_rect(center_rect);
    draw_dock_transport_and_seek(app, &mut center_ui, tokens, center_w, dock_h);

    // 3. RIGHT ZONE: Queue + EQ + Volume + Peak Meter
    let mut right_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(right_rect)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    right_ui.set_clip_rect(right_rect);
    draw_dock_right_controls(app, &mut right_ui, tokens, right_w);
}

#[derive(Clone)]
pub(crate) struct DockTrackMeta {
    pub(crate) track_id: rb_core::TrackId,
    pub(crate) rev: u64,
    pub(crate) title: String,
    pub(crate) album: String,
    pub(crate) artist: String,
    pub(crate) sub: String,
}

pub(crate) fn cached_dock_meta(
    app: &mut KassetteApp,
    tid: rb_core::TrackId,
) -> Option<std::sync::Arc<DockTrackMeta>> {
    let rev = app.catalog.metadata_rev();
    if let Some(ref hit) = app.caches.dock_meta
        && hit.track_id == tid
        && hit.rev == rev
    {
        return Some(std::sync::Arc::clone(hit));
    }
    let t = app.get_track(tid)?;
    let title = rb_titlefmt::resolve_field("title", t).text;
    let artist = rb_titlefmt::resolve_field("artist", t).text;
    let album = rb_titlefmt::resolve_field("album", t).text;
    let sub = match (artist.is_empty(), album.is_empty()) {
        (false, false) => format!("{artist} - {album}"),
        (false, true) => artist.clone(),
        (true, false) => album.clone(),
        (true, true) => t
            .path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_else(|| crate::i18n::t("player.unknown"))
            .to_string(),
    };
    let meta = std::sync::Arc::new(DockTrackMeta {
        track_id: tid,
        rev,
        title,
        album,
        artist,
        sub,
    });
    app.caches.dock_meta = Some(std::sync::Arc::clone(&meta));
    Some(meta)
}

fn draw_dock_track_info(app: &mut KassetteApp, ui: &mut egui::Ui, tokens: &ThemeTokens, dock_h: f32) {
    let art_size = Vec2::splat((dock_h - 4.0).clamp(44.0, 68.0));
    let playing_tid = app.playback.playing_track_id;

    let thumb_tex = playing_tid.and_then(|tid| {
        app.get_track(tid).and_then(|t| {
            app.artwork_cache
                .borrow_mut()
                .get_or_request_thumb_for_track(t)
                .map(|(id, _)| id)
        })
    });

    let art_resp = if let Some(tex_id) = thumb_tex {
        ui.add(
            egui::Image::new((tex_id, art_size))
                .corner_radius(6.0)
                .sense(Sense::click()),
        )
    } else {
        let (rect, resp) = ui.allocate_exact_size(art_size, Sense::click());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 6.0, tokens.bg_elevated);
        p.rect_stroke(
            rect,
            6.0,
            Stroke::new(1.0, tokens.border_subtle),
            egui::StrokeKind::Inside,
        );
        paint_icon(&p, rect.shrink(12.0), IconKind::Disc, tokens.text_muted);
        resp
    };

    let art_resp = art_resp.on_hover_text(t("player.art_tip"));
    if art_resp.double_clicked() {
        app.artwork_fullscreen.open = true;
    } else if art_resp.clicked()
        && let Some(row) = app.playback.playing_row_idx
    {
        app.select_single_row(row);
        app.playlist.scroll_to_row = Some((row, Some(egui::Align::Center)));
    }

    ui.add_space(4.0);

    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        if let Some(tid) = playing_tid
            && let Some(dock_meta) = cached_dock_meta(app, tid)
        {
            let has_album = !dock_meta.album.is_empty();
            let has_artist = !dock_meta.artist.is_empty();
            let show_fallback_sub = !has_album && !has_artist && !dock_meta.sub.is_empty();
            let line_count = 1
                + usize::from(has_album)
                + usize::from(has_artist)
                + usize::from(show_fallback_sub);
            let text_h = match line_count {
                1 => 16.0,
                2 => 33.0,
                _ => 49.0,
            };
            let top_pad = ((art_size.y - text_h) * 0.5).max(0.0);
            if top_pad > 0.0 {
                ui.add_space(top_pad);
            }

            let title_resp = ui.add(
                egui::Label::new(
                    RichText::new(dock_meta.title.as_str())
                        .strong()
                        .color(tokens.text_primary),
                )
                .truncate()
                .sense(Sense::click()),
            );
            if title_resp.clicked()
                && let Some(row) = app.playback.playing_row_idx
            {
                app.select_single_row(row);
                app.playlist.scroll_to_row = Some((row, Some(egui::Align::Center)));
            }

            if has_album {
                ui.add(
                    egui::Label::new(
                        RichText::new(dock_meta.album.as_str())
                            .small()
                            .color(tokens.text_muted),
                    )
                    .truncate(),
                );
            }
            if has_artist {
                ui.add(
                    egui::Label::new(
                        RichText::new(dock_meta.artist.as_str())
                            .small()
                            .color(tokens.text_muted),
                    )
                    .truncate(),
                );
            }
            if show_fallback_sub {
                ui.add(
                    egui::Label::new(
                        RichText::new(dock_meta.sub.as_str())
                            .small()
                            .color(tokens.text_muted),
                    )
                    .truncate(),
                );
            }
        } else {
            let top_pad = ((art_size.y - 16.0) * 0.5).max(0.0);
            if top_pad > 0.0 {
                ui.add_space(top_pad);
            }
            ui.label(
                RichText::new(t("player.nothing_playing"))
                    .small()
                    .color(tokens.text_muted),
            );
        }
    });
}

fn draw_transport_buttons(
    app: &mut KassetteApp,
    ui: &mut egui::Ui,
    tokens: &ThemeTokens,
    compact: bool,
) {
    let st = app.active_playback_state();
    let is_shuffle = matches!(
        app.playback.order,
        PlaybackOrder::Random
            | PlaybackOrder::ShuffleTracks
            | PlaybackOrder::ShuffleAlbums
            | PlaybackOrder::ShuffleFolders
    );
    let side_sz = if compact {
        Vec2::splat(22.0)
    } else {
        Vec2::splat(24.0)
    };
    let step_sz = if compact {
        Vec2::splat(22.0)
    } else {
        Vec2::splat(26.0)
    };

    let shuf_resp = icon_button(
        ui,
        IconKind::Shuffle,
        side_sz,
        &tf("player.shuffle_tip", &[("order", playback_order_label(app.playback.order))]),
        is_shuffle,
        tokens.accent,
    );
    if shuf_resp.clicked() {
        app.playback.order = if is_shuffle {
            PlaybackOrder::Default
        } else {
            PlaybackOrder::ShuffleTracks
        };
        app.rebuild_shuffle_deck();
        app.queue_next_track();
    }
    shuf_resp.context_menu(|ui| {
        for ord in PlaybackOrder::ALL {
            if ui
                .radio_value(&mut app.playback.order, ord, playback_order_label(ord))
                .clicked()
            {
                app.rebuild_shuffle_deck();
                app.queue_next_track();
                ui.close();
            }
        }
    });

    if icon_button(
        ui,
        IconKind::Prev,
        step_sz,
        t("player.previous_track"),
        false,
        tokens.accent,
    )
    .clicked()
    {
        app.play_prev();
    }

    let is_playing = st == PlaybackState::Playing;
    let play_tip = if is_playing {
        t("player.pause_tip")
    } else {
        t("player.play_tip")
    };
    let play_clicked = if compact {
        let icon = if is_playing {
            IconKind::Pause
        } else {
            IconKind::Play
        };
        icon_button(ui, icon, Vec2::new(24.0, 22.0), play_tip, is_playing, tokens.accent).clicked()
    } else {
        primary_play_button(ui, is_playing, tokens.accent, play_tip).clicked()
    };
    if play_clicked {
        app.toggle_play_pause();
    }

    if icon_button(
        ui,
        IconKind::Next,
        step_sz,
        t("player.next_track"),
        false,
        tokens.accent,
    )
    .clicked()
    {
        app.play_next();
    }

    if icon_button(
        ui,
        IconKind::Stop,
        side_sz,
        t("player.stop_playback"),
        false,
        tokens.accent,
    )
    .clicked()
    {
        app.stop_playback();
    }

    let (rep_icon, rep_active) = match app.playback.order {
        PlaybackOrder::RepeatTrack => (IconKind::RepeatOne, true),
        PlaybackOrder::RepeatPlaylist => (IconKind::Repeat, true),
        _ => (IconKind::Repeat, false),
    };
    if icon_button(
        ui,
        rep_icon,
        side_sz,
        &tf("player.repeat_tip", &[("order", playback_order_label(app.playback.order))]),
        rep_active,
        tokens.accent,
    )
    .clicked()
    {
        app.playback.order = match app.playback.order {
            PlaybackOrder::RepeatPlaylist => PlaybackOrder::RepeatTrack,
            PlaybackOrder::RepeatTrack => PlaybackOrder::Default,
            _ => PlaybackOrder::RepeatPlaylist,
        };
        app.rebuild_shuffle_deck();
        app.queue_next_track();
    }
}

fn draw_dock_transport_and_seek(
    app: &mut KassetteApp,
    ui: &mut egui::Ui,
    tokens: &ThemeTokens,
    center_w: f32,
    dock_h: f32,
) {
    let spacing_y = ui.spacing().item_spacing.y;
    let content_h = 30.0 + spacing_y + 20.0;
    let top_pad = ((dock_h - content_h) * 0.5).max(0.0);
    if top_pad > 0.0 {
        ui.add_space(top_pad);
    }

    // Top row: Transport buttons horizontally and vertically centered within the 30px row
    let spacing_x = ui.spacing().item_spacing.x;
    let btns_w = 24.0 + 26.0 + 34.0 + 26.0 + 24.0 + 24.0 + spacing_x * 5.0;
    ui.allocate_ui_with_layout(
        Vec2::new(btns_w.min(center_w), 30.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            draw_transport_buttons(app, ui, tokens, false);
        },
    );

    // Bottom row: [0:00] [==== Waveform Seekbar ====] [3:45]
    let dur_ms = app.active_duration_ms().max(1);
    let live_ms = app.active_position_ms().min(dur_ms);
    let pos_ms = app.seeking_ms.unwrap_or(live_ms);
    let peaks = app
        .playback
        .playing_track_id
        .and_then(|tid| app.caches.waveform.get(&tid))
        .map(Vec::as_slice);
    if let Some((new_ms, committed)) =
        draw_timed_waveform_seekbar(ui, center_w, pos_ms, dur_ms, peaks, tokens)
    {
        app.handle_seekbar_interaction(new_ms, committed);
    }
}

fn draw_volume_and_eq(
    app: &mut KassetteApp,
    ui: &mut egui::Ui,
    tokens: &ThemeTokens,
    vol_w: f32,
    show_vol_pct: bool,
    compact: bool,
) {
    if show_vol_pct {
        let vol_pct = if app.playback.muted {
            t("player.mute_label").to_string()
        } else {
            format!("{:3}%", (app.playback.volume * 100.0).round() as u32)
        };
        ui.add_sized(
            [34.0, 18.0],
            egui::Label::new(
                RichText::new(vol_pct)
                    .monospace()
                    .size(11.0)
                    .color(tokens.text_muted),
            ),
        );
    }

    let mut ui_vol = app.playback.volume;
    let vol_resp = volume_slider(ui, &mut ui_vol, vol_w, 18.0);
    if vol_resp.changed() {
        app.apply_volume_change(ui_vol);
    }

    if mute_button(ui, app.playback.muted, app.playback.volume, tokens).clicked() {
        app.toggle_mute();
    }

    let eq_sz = if compact {
        Vec2::splat(22.0)
    } else {
        Vec2::splat(24.0)
    };
    if icon_button(
        ui,
        IconKind::Equalizer,
        eq_sz,
        t("player.eq_dsp_tip"),
        app.audio_cfg.any_dsp_active(),
        tokens.accent,
    )
    .clicked()
    {
        app.modals.prefs.tab = PrefTab::Equalizer;
        app.modals.prefs.open = true;
    }
}

fn draw_dock_right_controls(
    app: &mut KassetteApp,
    ui: &mut egui::Ui,
    tokens: &ThemeTokens,
    right_w: f32,
) {
    ui.spacing_mut().item_spacing.x = 5.0;
    let meter_w = if right_w >= 265.0 { 64.0 } else { 52.0 };
    let (pl, pr) = app.audio.metrics.peaks();
    draw_peak_meter(ui, pl, pr, tokens, meter_w);

    let fixed_controls_w = meter_w + 34.0 + 22.0 + 24.0 + 24.0 + 25.0;
    let vol_w = (right_w - fixed_controls_w).clamp(36.0, 108.0);
    draw_volume_and_eq(app, ui, tokens, vol_w, true, false);
}

