use crate::RustbarApp;
use crate::artwork_cache::ArtworkKey;
use crate::icons::{IconKind, icon_button, paint_icon, primary_play_button};
use crate::modals::PrefTab;
use crate::panes::PaneKind;
use crate::theme::{PlayerDockPosition, ThemeTokens};
use crate::widgets::{draw_peak_meter, draw_waveform_seekbar, mute_button};
use eframe::egui;
use egui::{Color32, RichText, Sense, Stroke, Vec2};
use rb_audio::{AudioCommand, OutputMode};
use rb_core::{PlaybackOrder, PlaybackState, ReplayGainMode, format_duration_ms};
use std::time::{Duration, Instant};

pub(crate) fn draw_player_dock(
    app: &mut RustbarApp,
    ui: &mut egui::Ui,
    tokens: &ThemeTokens,
) {
    let panel = match app.theme.dock_position {
        PlayerDockPosition::Top => egui::Panel::top("player_dock"),
        PlayerDockPosition::Bottom => egui::Panel::bottom("player_dock"),
    };

    let frame = egui::Frame::new()
        .fill(tokens.bg_header)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .stroke(Stroke::new(1.0, tokens.border_subtle));

    panel.frame(frame).show(ui, |ui| {
        let total_w = ui.available_width();
        let left_w = (total_w * 0.27).clamp(210.0, 340.0);
        let right_w = (total_w * 0.24).clamp(190.0, 270.0);
        let center_w = (total_w - left_w - right_w - 24.0).max(200.0);

        ui.horizontal(|ui| {
            // 1. LEFT ZONE: Mini Cover Art + Now Playing Track + Signal Path Badge
            ui.allocate_ui_with_layout(
                Vec2::new(left_w, 50.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    draw_dock_track_info(app, ui, tokens);
                },
            );

            ui.add_space(8.0);

            // 2. CENTER ZONE: Transport Controls + Waveform Seekbar
            ui.allocate_ui_with_layout(
                Vec2::new(center_w, 50.0),
                egui::Layout::top_down(egui::Align::Center),
                |ui| {
                    draw_dock_transport_and_seek(app, ui, tokens, center_w);
                },
            );

            ui.add_space(8.0);

            // 3. RIGHT ZONE: Queue + EQ + Volume + Peak Meter
            ui.allocate_ui_with_layout(
                Vec2::new(right_w, 50.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    draw_dock_right_controls(app, ui, tokens);
                },
            );
        });
    });
}

fn draw_dock_track_info(app: &mut RustbarApp, ui: &mut egui::Ui, tokens: &ThemeTokens) {
    let art_size = Vec2::splat(46.0);
    let playing_tid = app.playing_track_id;

    let thumb_tex = playing_tid.and_then(|tid| {
        app.get_track(tid).and_then(|t| {
            let key = ArtworkKey::for_track(t);
            app.artwork_cache
                .borrow_mut()
                .get_or_request_thumb(&key, &t.path)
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

    if art_resp
        .on_hover_text("Click to jump to playing track")
        .clicked()
        && let Some(row) = app.playing_row_idx
    {
        app.primary_row = Some(row);
        app.selected_rows.clear();
        app.selected_rows.insert(row);
        app.scroll_to_row = Some(row);
    }

    ui.add_space(4.0);

    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        if let Some(tid) = playing_tid
            && let Some(t) = app.get_track(tid)
        {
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
            let codec = t.audio.codec.clone();
            let track_bit_depth = t.audio.bit_depth;

            let title_resp = ui.add(
                egui::Label::new(RichText::new(title).strong().color(tokens.text_primary))
                    .truncate()
                    .sense(Sense::click()),
            );
            if title_resp.clicked()
                && let Some(row) = app.playing_row_idx
            {
                app.primary_row = Some(row);
                app.selected_rows.clear();
                app.selected_rows.insert(row);
                app.scroll_to_row = Some(row);
            }

            ui.add(
                egui::Label::new(RichText::new(sub).small().color(tokens.text_muted)).truncate(),
            );

            draw_signal_path_chips(app, ui, tokens, &codec, track_bit_depth);
        } else {
            ui.label(RichText::new("Kassette").strong().color(tokens.text_primary));
            ui.label(
                RichText::new("Select a track to play")
                    .small()
                    .color(tokens.text_muted),
            );
        }
    });
}

fn draw_signal_path_chips(
    app: &mut RustbarApp,
    ui: &mut egui::Ui,
    tokens: &ThemeTokens,
    codec: &str,
    track_bit_depth: Option<u8>,
) {
    let m = &app.audio.metrics;
    let out_rate = m.output_sample_rate();
    let out_mode = m.effective_output_mode();
    let src_rate = m.source_sample_rate();
    let src_bits = m.source_bit_depth().or(track_bit_depth);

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
    let bit_perfect = out_mode == OutputMode::WasapiExclusive
        && src_rate > 0
        && src_rate == out_rate
        && !app.eq_config.enabled
        && !app.crossfeed.enabled
        && !app.limiter_enabled;

    let path_label = format!(
        "{codec} {bits_part}{rate_khz} • {mode_tag}",
    );
    let badge_col = if bit_perfect {
        tokens.accent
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
                    tokens.accent.gamma_multiply(0.6)
                } else {
                    tokens.border_subtle
                },
            ))
            .corner_radius(3.0)
            .min_size(Vec2::new(0.0, 15.0)),
        );
        if badge_resp
            .on_hover_text("Audio signal path (click to configure Playback & Output)")
            .clicked()
        {
            app.prefs_state.tab = PrefTab::Playback;
            app.prefs_state.open = true;
        }

        for (active, tag) in [
            (app.eq_config.enabled, "EQ"),
            (app.crossfeed.enabled, "BS2B"),
            (app.replay_gain_mode != ReplayGainMode::Off, "RG"),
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
) {
    let st = app.audio.metrics.state();
    let is_shuffle = matches!(
        app.playback_order,
        PlaybackOrder::Random
            | PlaybackOrder::ShuffleTracks
            | PlaybackOrder::ShuffleAlbums
            | PlaybackOrder::ShuffleFolders
    );

    // Top row: Transport buttons centered
    ui.horizontal(|ui| {
        let btns_w = 196.0;
        let lead = ((center_w - btns_w) * 0.5).max(0.0);
        ui.add_space(lead);

        let shuf_resp = icon_button(
            ui,
            IconKind::Shuffle,
            Vec2::new(24.0, 24.0),
            &format!("Shuffle ({})", app.playback_order.label()),
            is_shuffle,
            tokens.accent,
        );
        if shuf_resp.clicked() {
            app.playback_order = if is_shuffle {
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
                    .radio_value(&mut app.playback_order, ord, ord.label())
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
        if primary_play_button(ui, st == PlaybackState::Playing, tokens.accent, play_tip).clicked() {
            match st {
                PlaybackState::Playing => app.audio.send(AudioCommand::Pause),
                PlaybackState::Paused => app.audio.send(AudioCommand::Resume),
                PlaybackState::Stopped => {
                    let row = app.primary_row.unwrap_or(0);
                    app.play_visible_row(row);
                }
            }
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
            app.stop_after_current = false;
            app.playing_track_id = None;
            app.playing_row_idx = None;
            app.audio.send(AudioCommand::Stop);
        }

        let (rep_icon, rep_active) = match app.playback_order {
            PlaybackOrder::RepeatTrack => (IconKind::RepeatOne, true),
            PlaybackOrder::RepeatPlaylist => (IconKind::Repeat, true),
            _ => (IconKind::Repeat, false),
        };
        if icon_button(
            ui,
            rep_icon,
            Vec2::new(24.0, 24.0),
            &format!("Repeat Mode ({})", app.playback_order.label()),
            rep_active,
            tokens.accent,
        )
        .clicked()
        {
            app.playback_order = match app.playback_order {
                PlaybackOrder::RepeatPlaylist => PlaybackOrder::RepeatTrack,
                PlaybackOrder::RepeatTrack => PlaybackOrder::Default,
                _ => PlaybackOrder::RepeatPlaylist,
            };
            app.rebuild_shuffle_deck();
            app.queue_next_track();
        }
    });

    // Bottom row: [0:00] [==== Waveform Seekbar ====] [3:45]
    ui.horizontal(|ui| {
        let dur_ms = app.audio.metrics.duration_ms().max(1);
        let live_ms = app.audio.metrics.position_ms().min(dur_ms);
        let pos_ms = app.seeking_ms.unwrap_or(live_ms);

        ui.label(
            RichText::new(format_duration_ms(pos_ms))
                .monospace()
                .size(11.0)
                .color(tokens.text_muted),
        );

        let seek_w = (center_w - 94.0).max(80.0);
        let peaks = app
            .playing_track_id
            .and_then(|tid| app.waveform_cache.get(&tid))
            .map(Vec::as_slice);
        if let Some((new_ms, committed)) =
            draw_waveform_seekbar(ui, seek_w, pos_ms, dur_ms, peaks, tokens)
        {
            if committed {
                app.audio.send(AudioCommand::SeekMs(new_ms));
                app.last_live_seek_ms = new_ms;
                app.last_live_seek = Instant::now();
                app.seeking_ms = None;
            } else {
                app.seeking_ms = Some(new_ms);
                if app.last_live_seek.elapsed() >= Duration::from_millis(85)
                    && new_ms.abs_diff(app.last_live_seek_ms) >= 250
                {
                    app.audio.send(AudioCommand::SeekMs(new_ms));
                    app.last_live_seek_ms = new_ms;
                    app.last_live_seek = Instant::now();
                }
            }
        }

        ui.label(
            RichText::new(format_duration_ms(dur_ms))
                .monospace()
                .size(11.0)
                .color(tokens.text_muted),
        );
    });
}

fn draw_dock_right_controls(app: &mut RustbarApp, ui: &mut egui::Ui, tokens: &ThemeTokens) {
    let (pl, pr) = app.audio.metrics.peaks();
    draw_peak_meter(ui, pl, pr, tokens);

    let vol_pct = if app.muted {
        "Mute".to_string()
    } else {
        format!("{:3}%", (app.volume * 100.0).round() as u32)
    };
    ui.label(
        RichText::new(vol_pct)
            .monospace()
            .size(11.0)
            .color(tokens.text_muted),
    );

    let mut ui_vol = app.volume;
    let vol_resp = ui.add_sized(
        [76.0, 18.0],
        egui::Slider::new(&mut ui_vol, 0.0..=1.0).show_value(false),
    );
    if vol_resp.changed() {
        app.apply_volume_change(ui_vol);
    }

    if mute_button(ui, app.muted, app.volume).clicked() {
        app.toggle_mute();
    }

    if icon_button(
        ui,
        IconKind::Equalizer,
        Vec2::new(24.0, 24.0),
        "Equalizer & DSP Chain",
        app.eq_config.enabled || app.crossfeed.enabled,
        tokens.accent,
    )
    .clicked()
    {
        app.prefs_state.tab = PrefTab::Equalizer;
        app.prefs_state.open = true;
    }

    let q_len = app.playback_queue.len();
    let q_resp = icon_button(
        ui,
        IconKind::Queue,
        Vec2::new(24.0, 24.0),
        &format!("Playback Queue ({q_len})"),
        q_len > 0,
        tokens.accent,
    );
    if q_len > 0 {
        let pill_pos = q_resp.rect.right_top() + Vec2::new(-3.0, 3.0);
        ui.painter().circle_filled(pill_pos, 4.0, tokens.accent);
        let _ = Color32::TRANSPARENT;
    }
    if q_resp.clicked() {
        app.focus_or_open_pane(PaneKind::Queue);
    }
}

