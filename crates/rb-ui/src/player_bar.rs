use crate::RustbarApp;
use crate::icons::{IconKind, icon_button, paint_icon, primary_play_button};
use crate::modals::PrefTab;
use crate::panes::PaneKind;
use crate::theme::{PlayerDockPosition, ThemeTokens};
use crate::widgets::{draw_peak_meter, draw_waveform_seekbar, mute_button};
use eframe::egui;
use egui::{Color32, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use rb_audio::OutputMode;
use rb_core::{PlaybackOrder, PlaybackState, ReplayGainMode, format_duration_ms};

pub(crate) fn draw_player_dock(
    app: &mut RustbarApp,
    ui: &mut egui::Ui,
    tokens: &ThemeTokens,
) {
    let bass_glow = if app.theme.audio_reactive_glow {
        app.spectrum_visual.bass_energy
    } else {
        0.0
    };
    let panel = match app.theme.dock_position {
        PlayerDockPosition::Top => egui::Panel::top("player_dock"),
        PlayerDockPosition::Bottom => egui::Panel::bottom("player_dock"),
    };

    let stroke_col = if bass_glow > 0.005 {
        mix_color(tokens.border_subtle, tokens.accent, bass_glow * 0.85)
    } else {
        tokens.border_subtle
    };

    let frame = egui::Frame::new()
        .fill(tokens.header_fill(app.backdrop_rendered))
        .inner_margin(egui::Margin::symmetric(12, 8))
        .stroke(Stroke::new(1.0, stroke_col));

    let resp = panel.frame(frame).show(ui, |ui| {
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
    });

    if bass_glow > 0.005 {
        let r = resp.response.rect;
        let edge_y = match app.theme.dock_position {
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

fn mix_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    Color32::from_rgba_unmultiplied(
        (a.r() as f32 * inv + b.r() as f32 * t).round() as u8,
        (a.g() as f32 * inv + b.g() as f32 * t).round() as u8,
        (a.b() as f32 * inv + b.b() as f32 * t).round() as u8,
        (a.a() as f32 * inv + b.a() as f32 * t).round() as u8,
    )
}

#[derive(Clone)]
pub(crate) struct DockTrackMeta {
    pub(crate) track_id: rb_core::TrackId,
    pub(crate) rev: u64,
    pub(crate) title: String,
    pub(crate) sub: String,
    pub(crate) codec: String,
    pub(crate) bit_depth: Option<u8>,
}

pub(crate) fn cached_dock_meta(
    app: &mut RustbarApp,
    tid: rb_core::TrackId,
) -> Option<std::sync::Arc<DockTrackMeta>> {
    let rev = app.metadata_rev.get();
    if let Some(ref hit) = app.dock_meta_cache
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
        (false, false) => format!("{artist} — {album}"),
        (false, true) => artist,
        (true, false) => album,
        (true, true) => t
            .path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Unknown")
            .to_string(),
    };
    let meta = std::sync::Arc::new(DockTrackMeta {
        track_id: tid,
        rev,
        title,
        sub,
        codec: t.audio.codec.clone(),
        bit_depth: t.audio.bit_depth,
    });
    app.dock_meta_cache = Some(std::sync::Arc::clone(&meta));
    Some(meta)
}

fn draw_dock_track_info(app: &mut RustbarApp, ui: &mut egui::Ui, tokens: &ThemeTokens, dock_h: f32) {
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

    let art_resp = art_resp.on_hover_text("Click to jump to playing track · Double-click for fullscreen");
    if art_resp.double_clicked() {
        app.artwork_fullscreen = true;
    } else if art_resp.clicked()
        && let Some(row) = app.playback.playing_row_idx
    {
        app.select_single_row(row);
        app.scroll_to_row = Some((row, Some(egui::Align::Center)));
    }

    ui.add_space(4.0);

    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        if let Some(tid) = playing_tid
            && let Some(dock_meta) = cached_dock_meta(app, tid)
        {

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
                app.scroll_to_row = Some((row, Some(egui::Align::Center)));
            }

            ui.add(
                egui::Label::new(
                    RichText::new(dock_meta.sub.as_str())
                        .small()
                        .color(tokens.text_muted),
                )
                .truncate(),
            );

            draw_signal_path_chips(app, ui, tokens, &dock_meta.codec, dock_meta.bit_depth);
        } else {
            ui.label(
                RichText::new("Nothing playing")
                    .small()
                    .color(tokens.text_muted),
            );
        }
    });
}

#[derive(Clone, PartialEq, Eq)]
struct SignalChipSig {
    codec: String,
    src_bits: Option<u8>,
    out_rate: u32,
    out_mode: OutputMode,
}

#[derive(Clone)]
struct CachedSignalChip {
    sig: SignalChipSig,
    label: String,
}

fn cached_signal_path_label(
    ui: &egui::Ui,
    codec: &str,
    src_bits: Option<u8>,
    out_rate: u32,
    out_mode: OutputMode,
) -> String {
    let cache_id = egui::Id::unique("dock_signal_chip_label");
    if let Some(hit) = ui.ctx().data(|d| {
        d.get_temp::<CachedSignalChip>(cache_id)
            .filter(|c| {
                c.sig.codec == codec
                    && c.sig.src_bits == src_bits
                    && c.sig.out_rate == out_rate
                    && c.sig.out_mode == out_mode
            })
            .map(|c| c.label)
    }) {
        return hit;
    }
    let rate_khz = if out_rate.is_multiple_of(1000) {
        format!("{}kHz", out_rate / 1000)
    } else {
        format!("{:.1}kHz", out_rate as f32 / 1000.0)
    };
    let bits_part = src_bits.map(|b| format!("{b}/")).unwrap_or_default();
    let mode_tag = match out_mode {
        OutputMode::WasapiExclusive => "WASAPI EXCL",
        OutputMode::Shared => "SHARED",
    };
    let label = format!("{codec} {bits_part}{rate_khz} · {mode_tag}");
    ui.ctx().data_mut(|d| {
        d.insert_temp(
            cache_id,
            CachedSignalChip {
                sig: SignalChipSig {
                    codec: codec.to_string(),
                    src_bits,
                    out_rate,
                    out_mode,
                },
                label: label.clone(),
            },
        );
    });
    label
}

fn draw_signal_path_chips(
    app: &mut RustbarApp,
    ui: &mut egui::Ui,
    tokens: &ThemeTokens,
    codec: &str,
    track_bit_depth: Option<u8>,
) {
    let sp = app.audio.metrics.signal_path();
    let out_rate = sp.output_sample_rate;
    let out_mode = sp.output_mode;
    let src_bits = sp.source_bit_depth.or(track_bit_depth);
    let bit_perfect = sp.is_bit_perfect;

    let path_label = cached_signal_path_label(ui, codec, src_bits, out_rate, out_mode);
    let badge_col = if bit_perfect {
        tokens.success
    } else {
        tokens.text_muted
    };

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let badge_resp = ui.add(
            egui::Button::new(
                RichText::new(path_label)
                    .monospace()
                    .size(10.0)
                    .color(badge_col),
            )
            .fill(tokens.bg_elevated)
            .stroke(Stroke::new(
                1.0,
                if bit_perfect {
                    tokens.success.gamma_multiply(0.6)
                } else {
                    tokens.border_subtle
                },
            ))
            .corner_radius(3.0)
            .min_size(Vec2::new(0.0, 15.0)),
        );
        if badge_resp
            .on_hover_text("Inspect active audio signal path")
            .clicked()
        {
            app.signal_path_open = !app.signal_path_open;
        }

        for (active, tag) in [
            (app.audio_cfg.eq_config.enabled, "EQ"),
            (
                app.audio_cfg.parametric_eq.enabled
                    && !app.audio_cfg.parametric_eq.bands.is_empty(),
                "PEQ",
            ),
            (app.audio_cfg.crossfeed.enabled, "BS2B"),
            (app.playback.replay_gain_mode != ReplayGainMode::Off, "RG"),
        ] {
            if active
                && ui
                    .add(
                        egui::Button::new(
                            RichText::new(tag)
                                .monospace()
                                .size(9.5)
                                .color(tokens.accent),
                        )
                        .fill(tokens.accent_soft)
                        .stroke(Stroke::NONE)
                        .corner_radius(3.0)
                        .min_size(Vec2::new(0.0, 15.0)),
                    )
                    .on_hover_text("DSP active (click to open Equalizer / DSP)")
                    .clicked()
            {
                app.prefs_state.tab = PrefTab::Equalizer;
                app.prefs_state.open = true;
            }
        }
    });
}

fn draw_dock_transport_and_seek(
    app: &mut RustbarApp,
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

    let st = app.audio.metrics.state();
    let is_shuffle = matches!(
        app.playback.order,
        PlaybackOrder::Random
            | PlaybackOrder::ShuffleTracks
            | PlaybackOrder::ShuffleAlbums
            | PlaybackOrder::ShuffleFolders
    );

    // Top row: Transport buttons horizontally and vertically centered within the 30px row
    let spacing_x = ui.spacing().item_spacing.x;
    let btns_w = 24.0 + 26.0 + 34.0 + 26.0 + 24.0 + 24.0 + spacing_x * 5.0;
    ui.allocate_ui_with_layout(
        Vec2::new(btns_w.min(center_w), 30.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            let shuf_resp = icon_button(
                ui,
                IconKind::Shuffle,
                Vec2::new(24.0, 24.0),
                &format!("Shuffle ({})", app.playback.order.label()),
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
                        .radio_value(&mut app.playback.order, ord, ord.label())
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
                Vec2::new(26.0, 26.0),
                "Previous Track",
                false,
                tokens.accent,
            )
            .clicked()
            {
                app.play_prev();
            }

            let play_tip = if st == PlaybackState::Playing {
                "Pause (Space)"
            } else {
                "Play (Space)"
            };
            if primary_play_button(ui, st == PlaybackState::Playing, tokens.accent, play_tip)
                .clicked()
            {
                app.toggle_play_pause();
            }

            if icon_button(
                ui,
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

            if icon_button(
                ui,
                IconKind::Stop,
                Vec2::new(24.0, 24.0),
                "Stop Playback",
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
                Vec2::new(24.0, 24.0),
                &format!("Repeat Mode ({})", app.playback.order.label()),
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
        },
    );

    // Bottom row: [0:00] [==== Waveform Seekbar ====] [3:45]
    ui.allocate_ui_with_layout(
        Vec2::new(center_w, 20.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            let dur_ms = app.audio.metrics.duration_ms().max(1);
            let live_ms = app.audio.metrics.position_ms().min(dur_ms);
            let pos_ms = app.seeking_ms.unwrap_or(live_ms);
            let ts_w = if dur_ms >= 3_600_000 { 50.0 } else { 36.0 };

            ui.allocate_ui_with_layout(
                Vec2::new(ts_w, 20.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    ui.label(
                        RichText::new(format_duration_ms(pos_ms))
                            .monospace()
                            .size(11.0)
                            .color(tokens.text_muted),
                    );
                },
            );

            let gap_x = ui.spacing().item_spacing.x;
            let seek_w = (center_w - 2.0 * (ts_w + gap_x)).max(60.0);
            let peaks = app
                .playback
                .playing_track_id
                .and_then(|tid| app.waveform_cache.get(&tid))
                .map(Vec::as_slice);
            if let Some((new_ms, committed)) =
                draw_waveform_seekbar(ui, seek_w, pos_ms, dur_ms, peaks, tokens)
            {
                app.handle_seekbar_interaction(new_ms, committed);
            }

            ui.allocate_ui_with_layout(
                Vec2::new(ts_w, 20.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.label(
                        RichText::new(format_duration_ms(dur_ms))
                            .monospace()
                            .size(11.0)
                            .color(tokens.text_muted),
                    );
                },
            );
        },
    );
}

fn draw_dock_right_controls(
    app: &mut RustbarApp,
    ui: &mut egui::Ui,
    tokens: &ThemeTokens,
    right_w: f32,
) {
    ui.spacing_mut().item_spacing.x = 5.0;
    let meter_w = if right_w >= 265.0 { 64.0 } else { 52.0 };
    let (pl, pr) = app.audio.metrics.peaks();
    draw_peak_meter(ui, pl, pr, tokens, meter_w);

    let vol_pct = if app.playback.muted {
        "Mute".to_string()
    } else {
        format!("{:3}%", (app.playback.volume * 100.0).round() as u32)
    };
    let vol_lbl_w = 34.0_f32;
    ui.add_sized(
        [vol_lbl_w, 18.0],
        egui::Label::new(
            RichText::new(vol_pct)
                .monospace()
                .size(11.0)
                .color(tokens.text_muted),
        ),
    );

    let fixed_controls_w = meter_w + vol_lbl_w + 22.0 + 24.0 + 24.0 + 25.0;
    let vol_w = (right_w - fixed_controls_w).clamp(36.0, 108.0);
    let mut ui_vol = app.playback.volume;
    let vol_resp = ui.add_sized(
        [vol_w, 18.0],
        egui::Slider::new(&mut ui_vol, 0.0..=1.0).show_value(false),
    );
    if vol_resp.changed() {
        app.apply_volume_change(ui_vol);
    }

    if mute_button(ui, app.playback.muted, app.playback.volume, tokens).clicked() {
        app.toggle_mute();
    }

    if icon_button(
        ui,
        IconKind::Equalizer,
        Vec2::new(24.0, 24.0),
        "Equalizer & DSP Chain",
        app.audio_cfg.eq_config.enabled || app.audio_cfg.crossfeed.enabled,
        tokens.accent,
    )
    .clicked()
    {
        app.prefs_state.tab = PrefTab::Equalizer;
        app.prefs_state.open = true;
    }

    let q_len = app.playback.queue.len();
    let q_active = q_len > 0 || app.queue_popover_open || app.is_pane_visible(PaneKind::Queue);
    let q_resp = icon_button(
        ui,
        IconKind::Queue,
        Vec2::new(24.0, 24.0),
        &format!("Playback Queue ({q_len}) — Click to toggle"),
        q_active,
        tokens.accent,
    );
    if q_len > 0 {
        let pill_pos = q_resp.rect.right_top() + Vec2::new(-3.0, 3.0);
        ui.painter().circle_filled(pill_pos, 4.0, tokens.accent);
    }
    if q_resp.clicked() {
        app.toggle_queue_view();
    }
}

