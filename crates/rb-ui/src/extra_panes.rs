use crate::RustbarApp;
use crate::artwork_cache::ArtworkKey;
use crate::icons::{IconKind, icon_button};
use crate::panes::PendingAction;
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{Color32, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use rb_core::{Track, TrackId, format_duration_ms};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::Instant;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LyricLine {
    pub(crate) timestamp_ms: Option<u64>,
    pub(crate) text: String,
}

pub(crate) fn parse_lyrics(raw: &str) -> (Vec<LyricLine>, bool) {
    let mut synced = Vec::new();
    let mut plain = Vec::new();

    for raw_line in raw.lines() {
        let mut rest = raw_line.trim();
        let mut stamps = Vec::new();
        while rest.starts_with('[')
            && let Some(end) = rest.find(']')
        {
            let tag = &rest[1..end];
            if let Some(ms) = parse_lrc_timestamp(tag) {
                stamps.push(ms);
                rest = rest[end + 1..].trim_start();
            } else {
                // Metadata tag like [ar:...], [ti:...], skip bracket if timed line or stop
                rest = rest[end + 1..].trim_start();
                break;
            }
        }
        if stamps.is_empty() {
            plain.push(LyricLine {
                timestamp_ms: None,
                text: raw_line.trim_end().to_string(),
            });
        } else {
            for ts in stamps {
                synced.push(LyricLine {
                    timestamp_ms: Some(ts),
                    text: rest.to_string(),
                });
            }
        }
    }

    if !synced.is_empty() {
        synced.sort_by_key(|l| l.timestamp_ms.unwrap_or(0));
        (synced, true)
    } else {
        (plain, false)
    }
}

fn parse_lrc_timestamp(tag: &str) -> Option<u64> {
    let (min_s, sec_s) = tag.split_once(':')?;
    let mins: u64 = min_s.trim().parse().ok()?;
    let (sec_part, frac_ms) = if let Some((s, frac)) = sec_s.split_once('.') {
        let s_val: u64 = s.trim().parse().ok()?;
        let frac = frac.trim();
        let ms = match frac.len() {
            0 => 0,
            1 => frac.parse::<u64>().ok()? * 100,
            2 => frac.parse::<u64>().ok()? * 10,
            _ => frac[..3].parse::<u64>().ok()?,
        };
        (s_val, ms)
    } else {
        (sec_s.trim().parse::<u64>().ok()?, 0)
    };
    Some(mins * 60_000 + sec_part * 1000 + frac_ms)
}

pub(crate) fn load_lyrics_for_track(track: &Track) -> (Vec<LyricLine>, bool) {
    if !track.is_stream() {
        for ext in ["lrc", "LRC", "txt"] {
            let candidate = track.path.with_extension(ext);
            if candidate.is_file()
                && let Ok(text) = std::fs::read_to_string(&candidate)
            {
                return parse_lyrics(&text);
            }
        }
    }
    if let Some(embedded) = track
        .tags
        .get_first("LYRICS")
        .or_else(|| track.tags.get_first("UNSYNCEDLYRICS"))
    {
        return parse_lyrics(embedded);
    }
    (Vec::new(), false)
}

pub(crate) fn show_lyrics_pane(
    app: &mut RustbarApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    let sel_tid = app
        .primary_row
        .and_then(|r| app.visible_track_ids.get(r).copied());
    let target_tid = if app.lyrics_follow_selection {
        sel_tid.or(app.playing_track_id)
    } else {
        app.playing_track_id.or(sel_tid)
    };

    ui.horizontal(|ui| {
        ui.strong("Lyrics");
        let follow_lbl = if app.lyrics_follow_selection {
            "Follow: Selection"
        } else {
            "Follow: Playing"
        };
        if ui.small_button(follow_lbl).clicked() {
            app.lyrics_follow_selection = !app.lyrics_follow_selection;
        }
        if ui
            .selectable_label(app.lyrics_backdrop, "Backdrop")
            .on_hover_text("Show dimmed album cover behind lyrics")
            .clicked()
        {
            app.lyrics_backdrop = !app.lyrics_backdrop;
        }
        if let Some(tid) = target_tid {
            let fetching = app.lyrics_fetching == Some(tid);
            let btn_lbl = if fetching { "Fetching..." } else { "Fetch LRCLIB" };
            if ui
                .add_enabled(!fetching, egui::Button::new(btn_lbl).small())
                .on_hover_text("Fetch synced (.lrc) or plain lyrics from LRCLIB.net")
                .clicked()
            {
                action.fetch_lyrics = Some(tid);
            }
        }
        if app.lyrics_is_synced {
            ui.label(RichText::new("Synced").small().color(tokens.accent));
        }
    });
    ui.separator();

    let Some(tid) = target_tid else {
        ui.centered_and_justified(|ui| {
            ui.label(RichText::new("Play or select a track to view lyrics.").weak());
        });
        return;
    };

    if app.lyrics_track_id != Some(tid) {
        app.lyrics_track_id = Some(tid);
        if let Some(t) = app.get_track(tid) {
            let (mut lines, mut synced) = load_lyrics_for_track(t);
            if lines.is_empty()
                && let Ok(Some(cached)) = app.db.load_lyrics_cache(tid)
            {
                let (c_lines, c_synced) = parse_lyrics(&cached);
                lines = c_lines;
                synced = c_synced;
            }
            app.lyrics_lines = lines;
            app.lyrics_is_synced = synced;
        } else {
            app.lyrics_lines.clear();
            app.lyrics_is_synced = false;
        }
    }

    // Optional dimmed cover art backdrop behind the lyrics area
    let body_rect = ui.available_rect_before_wrap();
    if app.lyrics_backdrop
        && let Some(t) = app.get_track(tid)
    {
        let key = ArtworkKey::for_track(t);
        if let Some((tex_id, _)) = app
            .artwork_cache
            .borrow_mut()
            .get_or_request_thumb(&key, &t.path)
        {
            let side = body_rect.width().min(body_rect.height()).max(64.0);
            let img_rect = Rect::from_center_size(body_rect.center(), Vec2::splat(side));
            let p = ui.painter_at(body_rect);
            p.image(
                tex_id,
                img_rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::from_rgba_unmultiplied(255, 255, 255, if tokens.is_dark { 28 } else { 22 }),
            );
        }
    }

    if app.lyrics_lines.is_empty() {
        ui.centered_and_justified(|ui| {
            ui.label(
                RichText::new("No local or embedded lyrics found. Click 'Fetch LRCLIB' to look up online.")
                    .color(tokens.text_muted),
            );
        });
        return;
    }

    let is_active_playing = app.playing_track_id == Some(tid);
    let pos_ms = app.audio.metrics.position_ms();
    let active_idx = if app.lyrics_is_synced && is_active_playing {
        let pp = app
            .lyrics_lines
            .partition_point(|l| l.timestamp_ms.unwrap_or(0) <= pos_ms);
        pp.checked_sub(1)
    } else {
        None
    };

    let accent = tokens.accent;

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(12.0);
            for (i, line) in app.lyrics_lines.iter().enumerate() {
                let is_cur = active_idx == Some(i);
                let txt = if line.text.is_empty() { " " } else { line.text.as_str() };
                let mut rt = RichText::new(txt);
                if is_cur {
                    rt = rt.size(16.5).strong().color(accent);
                } else if app.lyrics_is_synced && line.timestamp_ms.is_some() {
                    let dist = active_idx.map(|a| a.abs_diff(i)).unwrap_or(4);
                    let col = if dist <= 1 {
                        tokens.text_primary.gamma_multiply(0.72)
                    } else {
                        tokens.text_muted.gamma_multiply(0.78)
                    };
                    rt = rt.size(13.5).color(col);
                } else {
                    rt = rt.size(13.5).color(tokens.text_primary);
                }
                ui.vertical_centered(|ui| {
                    let resp = ui.add(egui::Label::new(rt).sense(Sense::click()));
                    if is_cur && app.lyrics_last_scrolled != Some(i) {
                        app.lyrics_last_scrolled = Some(i);
                        resp.scroll_to_me(Some(egui::Align::Center));
                    }
                    if resp.clicked()
                        && is_active_playing
                        && let Some(ts) = line.timestamp_ms
                    {
                        action.seek_ms = Some(ts);
                    }
                });
                ui.add_space(4.0);
            }
            ui.add_space(16.0);
        });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum VuMeterStyle {
    #[default]
    DigitalAndScope,
    AnalogNeedles,
}

impl VuMeterStyle {
    pub fn label(self) -> &'static str {
        match self {
            Self::DigitalAndScope => "Digital + Scope",
            Self::AnalogNeedles => "Analog VU",
        }
    }
}

pub(crate) struct VuBallistics {
    pub(crate) needle_l: f32,
    pub(crate) needle_r: f32,
    pub(crate) last_update: Option<Instant>,
}

impl Default for VuBallistics {
    fn default() -> Self {
        Self {
            needle_l: 0.0,
            needle_r: 0.0,
            last_update: None,
        }
    }
}

impl VuBallistics {
    pub(crate) fn step(&mut self, rms_l: f32, rms_r: f32, dt: f32) {
        let dt = dt.clamp(0.001, 0.1);
        let to_vu_norm = |rms: f32| -> f32 {
            let db = if rms <= 1e-5 { -40.0 } else { 20.0 * rms.log10() };
            // VU scale: -20 dB..+3 dB mapped onto 0.0..1.0 (with 0 dBFS near 0.87)
            ((db + 23.0) / 23.0).clamp(0.0, 1.0)
        };
        let target_l = to_vu_norm(rms_l);
        let target_r = to_vu_norm(rms_r);
        let alpha_up = 1.0 - (-dt * 16.0).exp();
        let alpha_dn = 1.0 - (-dt * 7.5).exp();
        self.needle_l += (target_l - self.needle_l) * if target_l >= self.needle_l { alpha_up } else { alpha_dn };
        self.needle_r += (target_r - self.needle_r) * if target_r >= self.needle_r { alpha_up } else { alpha_dn };
    }
}

pub(crate) fn show_vumeter_pane(app: &mut RustbarApp, tokens: ThemeTokens, ui: &mut egui::Ui) {
    let (pk_l, pk_r) = app.audio.metrics.peaks();
    let (rms_l, rms_r) = app.audio.metrics.rms_peaks();
    let scope = app.audio.metrics.scope_samples();

    let now = Instant::now();
    let dt = app
        .vu_ballistics
        .last_update
        .map(|prev| (now - prev).as_secs_f32())
        .unwrap_or(1.0 / 60.0);
    app.vu_ballistics.last_update = Some(now);
    app.vu_ballistics.step(rms_l, rms_r, dt);

    ui.horizontal(|ui| {
        ui.strong("Meters");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            for mode in [VuMeterStyle::AnalogNeedles, VuMeterStyle::DigitalAndScope] {
                if ui
                    .selectable_label(app.vu_meter_style == mode, mode.label())
                    .clicked()
                {
                    app.vu_meter_style = mode;
                }
            }
        });
    });
    ui.separator();

    if app.vu_meter_style == VuMeterStyle::AnalogNeedles {
        let avail = ui.available_size().max(Vec2::new(140.0, 90.0));
        if avail.x >= 260.0 {
            ui.columns(2, |cols| {
                draw_analog_vu_gauge(&mut cols[0], "L", app.vu_ballistics.needle_l, tokens);
                draw_analog_vu_gauge(&mut cols[1], "R", app.vu_ballistics.needle_r, tokens);
            });
        } else {
            draw_analog_vu_gauge(ui, "L", app.vu_ballistics.needle_l, tokens);
            ui.add_space(4.0);
            draw_analog_vu_gauge(ui, "R", app.vu_ballistics.needle_r, tokens);
        }
        return;
    }

    let to_dbfs = |amp: f32| -> f32 {
        if amp <= 1e-5 { -90.0 } else { (20.0 * amp.log10()).clamp(-90.0, 0.0) }
    };
    let norm_db = |db: f32| -> f32 { ((db + 60.0) / 60.0).clamp(0.0, 1.0) };

    let accent = tokens.accent;
    let bg = tokens.bg_canvas;

    for (ch, pk, rms) in [("L", pk_l, rms_l), ("R", pk_r, rms_r)] {
        let pk_db = to_dbfs(pk);
        let rms_db = to_dbfs(rms);
        ui.horizontal(|ui| {
            ui.monospace(format!("{ch}  Peak {pk_db:5.1} dB | RMS {rms_db:5.1} dB"));
        });
        let w = ui.available_width().max(60.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 12.0), Sense::hover());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 2.0, bg);
        let pk_norm = norm_db(pk_db);
        let rms_norm = norm_db(rms_db);
        let bar_col = if pk_db > -1.0 {
            tokens.danger
        } else if pk_db > -6.0 {
            tokens.warn
        } else {
            accent
        };
        if rms_norm > 0.0 {
            let r_rect = Rect::from_min_max(
                rect.min,
                Pos2::new(rect.left() + rect.width() * rms_norm, rect.bottom()),
            );
            p.rect_filled(r_rect, 2.0, bar_col.gamma_multiply(0.55));
        }
        if pk_norm > 0.0 {
            let p_rect = Rect::from_min_max(
                rect.min,
                Pos2::new(rect.left() + rect.width() * pk_norm, rect.bottom()),
            );
            p.rect_filled(
                Rect::from_min_max(Pos2::new((p_rect.right() - 3.0).max(rect.left()), rect.top()), p_rect.max),
                1.0,
                bar_col,
            );
        }
    }

    ui.add_space(6.0);
    let avail = ui.available_size().max(Vec2::new(80.0, 50.0));
    let (rect, _) = ui.allocate_exact_size(avail, Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 3.0, bg);
    let mid_y = rect.center().y;
    painter.hline(rect.left()..=rect.right(), mid_y, Stroke::new(1.0, tokens.border_subtle));

    let n = scope.len();
    if n >= 2 {
        let half_h = (rect.height() - 8.0) * 0.5;
        let pts: Vec<Pos2> = scope
            .iter()
            .enumerate()
            .map(|(i, &s)| {
                let x = rect.left() + (i as f32 / (n - 1) as f32) * rect.width();
                let y = mid_y - s.clamp(-1.0, 1.0) * half_h;
                Pos2::new(x, y)
            })
            .collect();
        painter.add(egui::Shape::line(pts, Stroke::new(1.5, accent)));
    }
}

fn draw_analog_vu_gauge(ui: &mut egui::Ui, channel: &str, level_norm: f32, tokens: ThemeTokens) {
    let avail = ui.available_size();
    let w = avail.x.max(96.0);
    let h = avail.y.min(w * 0.68).clamp(80.0, 170.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    let p = ui.painter_at(rect);

    let dial_bg = if tokens.is_dark {
        Color32::from_rgb(28, 25, 22)
    } else {
        Color32::from_rgb(245, 238, 224)
    };
    p.rect_filled(rect, 6.0, dial_bg);
    p.rect_stroke(
        rect,
        6.0,
        Stroke::new(1.0, tokens.border_subtle),
        egui::StrokeKind::Inside,
    );

    let pivot = Pos2::new(rect.center().x, rect.bottom() - 10.0);
    let radius = (rect.width() * 0.44).min(rect.height() - 22.0).max(28.0);
    // Sweep from -138 deg to -42 deg (top-left to top-right in screen coords where -Y is up)
    let start_ang = -138.0_f32.to_radians();
    let end_ang = -42.0_f32.to_radians();

    // Draw scale arc & red overload zone (> 0.80)
    let steps = 28;
    for s in 0..steps {
        let t0 = s as f32 / steps as f32;
        let t1 = (s + 1) as f32 / steps as f32;
        let a0 = start_ang + (end_ang - start_ang) * t0;
        let a1 = start_ang + (end_ang - start_ang) * t1;
        let col = if t0 >= 0.80 {
            tokens.danger
        } else {
            tokens.text_muted
        };
        p.line_segment(
            [
                pivot + Vec2::new(a0.cos(), a0.sin()) * radius,
                pivot + Vec2::new(a1.cos(), a1.sin()) * radius,
            ],
            Stroke::new(if t0 >= 0.80 { 2.5 } else { 1.5 }, col),
        );
    }

    let label_font = egui::FontId::monospace(9.5);
    for (t, lbl) in [(0.0, "-20"), (0.35, "-10"), (0.60, "-6"), (0.80, "0"), (1.0, "+3")] {
        let ang = start_ang + (end_ang - start_ang) * t;
        let dir = Vec2::new(ang.cos(), ang.sin());
        let col = if t >= 0.80 { tokens.danger } else { tokens.text_muted };
        p.line_segment([pivot + dir * (radius - 5.0), pivot + dir * radius], Stroke::new(1.2, col));
        p.text(
            pivot + dir * (radius - 14.0),
            egui::Align2::CENTER_CENTER,
            lbl,
            label_font.clone(),
            col,
        );
    }

    p.text(
        Pos2::new(rect.left() + 12.0, rect.top() + 12.0),
        egui::Align2::LEFT_CENTER,
        format!("VU {channel}"),
        egui::FontId::monospace(10.5),
        tokens.accent,
    );

    let needle_ang = start_ang + (end_ang - start_ang) * level_norm.clamp(0.0, 1.0);
    let needle_dir = Vec2::new(needle_ang.cos(), needle_ang.sin());
    let needle_col = if level_norm > 0.82 { tokens.danger } else { tokens.accent };
    p.line_segment(
        [pivot, pivot + needle_dir * (radius - 2.0)],
        Stroke::new(2.0, needle_col),
    );
    p.circle_filled(pivot, 4.5, tokens.text_primary);
}

const FACET_PATTERN_PRESETS: &[(&str, &str)] = &[
    ("Genre", "%genre%"),
    ("Album Artist", "%album artist%"),
    ("Artist", "%artist%"),
    ("Album", "%album%"),
    ("Year", "%date%"),
    ("Codec", "%codec%"),
];

pub(crate) fn show_facets_pane(
    app: &RustbarApp,
    action: &mut PendingAction,
    ui: &mut egui::Ui,
) {
    ui.horizontal(|ui| {
        ui.strong("Facets");
        if app.facets.has_active_filter() && ui.small_button("Reset All").clicked() {
            action.facet_reset = true;
        }
        ui.label(
            RichText::new("Double-click any entry to play matching tracks")
                .small()
                .weak(),
        );
    });
    ui.separator();

    let col_count = app.facets.patterns.len().max(1);
    ui.columns(col_count, |cols| {
        for (col_idx, col_ui) in cols.iter_mut().enumerate() {
            let cur_pat = app
                .facets
                .patterns
                .get(col_idx)
                .map(String::as_str)
                .unwrap_or("");
            let cur_name = FACET_PATTERN_PRESETS
                .iter()
                .find(|&&(_, p)| p == cur_pat)
                .map(|&(lbl, _)| lbl)
                .unwrap_or(cur_pat);

            col_ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt(("facet_pat", col_idx))
                    .selected_text(cur_name)
                    .width(ui.available_width() - 8.0)
                    .show_ui(ui, |ui| {
                        for &(lbl, pat) in FACET_PATTERN_PRESETS {
                            if ui.selectable_label(cur_pat == pat, lbl).clicked() {
                                action.facet_pattern_change = Some((col_idx, pat.to_string()));
                            }
                        }
                    });
            });
            col_ui.separator();

            let selected_val = app.facets.selected.get(col_idx).and_then(|o| o.as_ref());
            let entries = app
                .facets
                .cached_cols
                .get(col_idx)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let total_entries = entries.len();

            egui::ScrollArea::vertical()
                .id_salt(("facet_scroll", col_idx))
                .auto_shrink([false, false])
                .show(col_ui, |ui| {
                    if ui
                        .selectable_label(
                            selected_val.is_none(),
                            format!("All ({total_entries})"),
                        )
                        .clicked()
                    {
                        action.facet_select = Some((col_idx, None));
                    }
                    for (val, count) in entries {
                        let is_sel = selected_val.is_some_and(|s| s == val);
                        let resp = ui.selectable_label(is_sel, format!("{val} ({count})"));
                        if resp.clicked() {
                            action.facet_select = Some((col_idx, Some(val.clone())));
                        }
                        if resp.double_clicked() {
                            action.facet_play = Some((col_idx, val.clone()));
                        }
                    }
                });
        }
    });
}

pub(crate) fn show_queue_pane(
    app: &RustbarApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    ui.horizontal(|ui| {
        ui.strong(format!("Playback Queue ({})", app.playback_queue.len()));
        if ui
            .add_enabled(!app.playback_queue.is_empty(), egui::Button::new("Flush"))
            .clicked()
        {
            action.queue_flush = true;
        }
    });
    ui.separator();

    if app.playback_queue.is_empty() {
        ui.label(
            RichText::new("Queue is empty. Right-click tracks -> Add to Playback Queue.")
                .weak(),
        );
        return;
    }

    egui::ScrollArea::vertical().show(ui, |ui| {
        let len = app.playback_queue.len();
        for (idx, &tid) in app.playback_queue.iter().enumerate() {
            let Some(t) = app.get_track(tid) else {
                continue;
            };
            let title = rb_titlefmt::resolve_field("title", t).text;
            let artist = rb_titlefmt::resolve_field("artist", t).text;
            let dur = format_duration_ms(t.effective_duration_ms());
            let label = if artist.is_empty() {
                format!("{}. {} ({})", idx + 1, title, dur)
            } else {
                format!("{}. {} - {} ({})", idx + 1, artist, title, dur)
            };

            ui.horizontal(|ui| {
                if ui
                    .add_enabled_ui(idx > 0, |ui| {
                        icon_button(ui, IconKind::ChevronUp, Vec2::splat(18.0), "Move Up", false, tokens.accent)
                    })
                    .inner
                    .clicked()
                {
                    action.queue_move = Some((idx, -1));
                }
                if ui
                    .add_enabled_ui(idx + 1 < len, |ui| {
                        icon_button(ui, IconKind::ChevronDown, Vec2::splat(18.0), "Move Down", false, tokens.accent)
                    })
                    .inner
                    .clicked()
                {
                    action.queue_move = Some((idx, 1));
                }
                if icon_button(
                    ui,
                    IconKind::Close,
                    Vec2::splat(18.0),
                    "Remove from Queue",
                    false,
                    tokens.danger,
                )
                .clicked()
                {
                    action.queue_remove_idx = Some(idx);
                }
                let resp = ui.selectable_label(false, label);
                if resp.double_clicked() {
                    action.queue_play_idx = Some(idx);
                }
            });
        }
    });
}

pub(crate) fn show_radio_browser_pane(
    app: &mut RustbarApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    ui.horizontal(|ui| {
        ui.strong("Internet Radio Browser");
        if app.radio_searching {
            ui.spinner();
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Top Popular").clicked() {
                app.radio_query.clear();
                app.radio_tag.clear();
                action.search_radio = Some((String::new(), String::new()));
            }
        });
    });

    let mut trigger_search = false;
    ui.horizontal(|ui| {
        let name_resp = ui.add_sized(
            [170.0, 22.0],
            egui::TextEdit::singleline(&mut app.radio_query).hint_text("Station name..."),
        );
        let tag_resp = ui.add_sized(
            [120.0, 22.0],
            egui::TextEdit::singleline(&mut app.radio_tag).hint_text("Genre / tag..."),
        );
        if (name_resp.lost_focus() || tag_resp.lost_focus())
            && ui.input(|i| i.key_pressed(egui::Key::Enter))
        {
            trigger_search = true;
        }
        if ui.button("Search").clicked() {
            trigger_search = true;
        }
    });

    ui.horizontal_wrapped(|ui| {
        for (lbl, q, tag) in [
            ("FLAC", "flac", ""),
            ("Ambient", "", "ambient"),
            ("Jazz", "", "jazz"),
            ("Electronic", "", "electronic"),
            ("Classical", "", "classical"),
            ("Rock", "", "rock"),
        ] {
            if ui.small_button(lbl).clicked() {
                app.radio_query = q.to_string();
                app.radio_tag = tag.to_string();
                trigger_search = true;
            }
        }
    });

    if trigger_search && !app.radio_searching {
        action.search_radio = Some((app.radio_query.clone(), app.radio_tag.clone()));
    }

    if let Some(ref err) = app.radio_error {
        ui.colored_label(tokens.danger, format!("Radio lookup error: {err}"));
    }

    ui.separator();

    if app.radio_stations.is_empty() {
        ui.label(
            RichText::new("Search Radio Browser or click a genre chip to discover live streams (with live ICY track titles).")
                .small()
                .color(tokens.text_muted),
        );
        return;
    }

    egui::ScrollArea::vertical()
        .id_salt("radio_browser_scroll")
        .show(ui, |ui| {
            for st in &app.radio_stations {
                let Some(url) = st.stream_url() else {
                    continue;
                };
                ui.horizontal(|ui| {
                    if ui
                        .small_button("▶ Play")
                        .on_hover_text("Add and play stream immediately")
                        .clicked()
                    {
                        action.play_or_add_stream =
                            Some((url.to_string(), st.name.trim().to_string(), true));
                    }
                    if ui
                        .small_button("+ List")
                        .on_hover_text("Add station to active playlist")
                        .clicked()
                    {
                        action.play_or_add_stream =
                            Some((url.to_string(), st.name.trim().to_string(), false));
                    }
                    ui.strong(st.name.trim());
                    let codec = if st.codec.trim().is_empty() {
                        "STREAM"
                    } else {
                        st.codec.trim()
                    };
                    let meta = if st.bitrate > 0 {
                        format!("{codec} {} kbps · {} · ♥ {}", st.bitrate, st.countrycode, st.votes)
                    } else {
                        format!("{codec} · {} · ♥ {}", st.countrycode, st.votes)
                    };
                    ui.label(RichText::new(meta).small().color(tokens.accent));
                    if !st.tags.trim().is_empty() {
                        ui.add(
                            egui::Label::new(
                                RichText::new(st.tags.trim())
                                    .small()
                                    .color(tokens.text_muted),
                            )
                            .truncate(),
                        );
                    }
                });
            }
        });
}

#[derive(Debug, Clone)]
pub(crate) struct InsightAlbum {
    pub(crate) artist: String,
    pub(crate) album: String,
    pub(crate) total_plays: u64,
    pub(crate) track_count: usize,
    pub(crate) sample_track_id: TrackId,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ListeningInsights {
    pub(crate) total_tracks: usize,
    pub(crate) total_plays: u64,
    pub(crate) total_listened_ms: u64,
    pub(crate) rated_tracks: usize,
    pub(crate) top_albums: Vec<InsightAlbum>,
    pub(crate) top_artists: Vec<(String, u64, usize)>,
    pub(crate) forgotten_favorites: Vec<TrackId>,
    pub(crate) recently_added: Vec<TrackId>,
}

pub(crate) fn compute_listening_insights(tracks: &[Track]) -> ListeningInsights {
    let mut out = ListeningInsights {
        total_tracks: tracks.len(),
        ..Default::default()
    };

    let mut album_map: HashMap<(String, String), (u64, usize, TrackId)> = HashMap::new();
    let mut artist_map: HashMap<String, (u64, usize)> = HashMap::new();
    let mut forgotten: Vec<(i64, u32, TrackId)> = Vec::new();
    let mut recent: Vec<(i64, TrackId)> = Vec::new();

    for t in tracks {
        let plays = t.play_count as u64;
        out.total_plays += plays;
        out.total_listened_ms = out
            .total_listened_ms
            .saturating_add(plays.saturating_mul(t.effective_duration_ms()));
        if t.rating.is_some() {
            out.rated_tracks += 1;
        }

        let artist = rb_titlefmt::resolve_field("album artist", t).text;
        let artist_key = if artist.trim().is_empty() {
            "Unknown Artist".to_string()
        } else {
            artist
        };
        let a_entry = artist_map.entry(artist_key.clone()).or_insert((0, 0));
        a_entry.0 += plays;
        a_entry.1 += 1;

        if let Some(alb) = t.tags.get_first("ALBUM").map(str::trim).filter(|s| !s.is_empty()) {
            let entry = album_map
                .entry((artist_key, alb.to_string()))
                .or_insert((0, 0, t.id));
            entry.0 += plays;
            entry.1 += 1;
        }

        if (t.rating.unwrap_or(0) >= 4 || t.play_count >= 3) && t.last_played_unix_secs.is_some() {
            forgotten.push((t.last_played_unix_secs.unwrap_or(0), t.play_count, t.id));
        }
        if t.added_unix_secs > 0 {
            recent.push((t.added_unix_secs, t.id));
        }
    }

    let mut albums: Vec<InsightAlbum> = album_map
        .into_iter()
        .filter(|(_, (plays, _, _))| *plays > 0)
        .map(|((artist, album), (total_plays, track_count, sample_track_id))| InsightAlbum {
            artist,
            album,
            total_plays,
            track_count,
            sample_track_id,
        })
        .collect();
    albums.sort_by(|a, b| b.total_plays.cmp(&a.total_plays).then_with(|| a.album.cmp(&b.album)));
    albums.truncate(10);
    out.top_albums = albums;

    let mut artists: Vec<(String, u64, usize)> = artist_map
        .into_iter()
        .filter(|(_, (plays, _))| *plays > 0)
        .map(|(name, (plays, cnt))| (name, plays, cnt))
        .collect();
    artists.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    artists.truncate(10);
    out.top_artists = artists;

    forgotten.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
    out.forgotten_favorites = forgotten.into_iter().take(12).map(|x| x.2).collect();

    recent.sort_by_key(|a| std::cmp::Reverse(a.0));
    out.recently_added = recent.into_iter().take(12).map(|x| x.1).collect();

    out
}

pub(crate) fn show_insights_pane(
    app: &mut RustbarApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    let insights = compute_listening_insights(&app.tracks);

    ui.strong("Listening Insights & Library Stats");
    ui.separator();

    ui.horizontal_wrapped(|ui| {
        for (lbl, val) in [
            ("Tracks", format!("{}", insights.total_tracks)),
            ("Total Plays", format!("{}", insights.total_plays)),
            ("Listening Time", format_duration_ms(insights.total_listened_ms)),
            ("Rated", format!("{}", insights.rated_tracks)),
        ] {
            egui::Frame::new()
                .fill(tokens.bg_surface)
                .stroke(Stroke::new(1.0, tokens.border_subtle))
                .corner_radius(6.0)
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(lbl).small().color(tokens.text_muted));
                        ui.label(RichText::new(val).strong().color(tokens.accent));
                    });
                });
        }
    });

    ui.add_space(6.0);
    egui::ScrollArea::vertical()
        .id_salt("listening_insights_scroll")
        .show(ui, |ui| {
            ui.strong("Top Played Albums");
            if insights.top_albums.is_empty() {
                ui.label(
                    RichText::new("Play tracks to build your album statistics.")
                        .small()
                        .color(tokens.text_muted),
                );
            } else {
                ui.horizontal_wrapped(|ui| {
                    for alb in &insights.top_albums {
                        egui::Frame::new()
                            .fill(tokens.bg_surface)
                            .stroke(Stroke::new(1.0, tokens.border_subtle))
                            .corner_radius(6.0)
                            .inner_margin(egui::Margin::same(6))
                            .show(ui, |ui| {
                                ui.set_width(156.0);
                                let thumb = app.get_track(alb.sample_track_id).and_then(|t| {
                                    let key = ArtworkKey::for_track(t);
                                    app.artwork_cache
                                        .borrow_mut()
                                        .get_or_request_thumb(&key, &t.path)
                                        .map(|(id, _)| id)
                                });
                                ui.horizontal(|ui| {
                                    if let Some(tid) = thumb {
                                        ui.add(
                                            egui::Image::new((tid, Vec2::splat(38.0)))
                                                .corner_radius(4.0),
                                        );
                                    }
                                    ui.vertical(|ui| {
                                        let resp = ui.add(
                                            egui::Button::new(
                                                RichText::new(&alb.album).strong().small(),
                                            )
                                            .frame(false),
                                        );
                                        if resp.clicked() {
                                            action.album_filter = Some(Some((
                                                alb.artist.clone(),
                                                Some(alb.album.clone()),
                                            )));
                                        }
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(format!(
                                                    "{} · {} plays ({} tracks)",
                                                    alb.artist, alb.total_plays, alb.track_count
                                                ))
                                                .small()
                                                .color(tokens.text_muted),
                                            )
                                            .truncate(),
                                        );
                                    });
                                });
                            });
                    }
                });
            }

            ui.add_space(8.0);
            ui.columns(2, |cols| {
                cols[0].strong("Top Artists");
                if insights.top_artists.is_empty() {
                    cols[0].label(RichText::new("No play history yet.").small().color(tokens.text_muted));
                } else {
                    for (idx, (art, plays, cnt)) in insights.top_artists.iter().enumerate() {
                        if cols[0]
                            .selectable_label(false, format!("{}. {} ({plays} plays · {cnt} tracks)", idx + 1, art))
                            .clicked()
                        {
                            action.album_filter = Some(Some((art.clone(), None)));
                        }
                    }
                }

                cols[1].strong("Forgotten Favorites");
                if insights.forgotten_favorites.is_empty() {
                    cols[1].label(
                        RichText::new("Rate tracks 4-5★ or play favorites to populate.")
                            .small()
                            .color(tokens.text_muted),
                    );
                } else {
                    for &tid in &insights.forgotten_favorites {
                        if let Some(t) = app.get_track(tid) {
                            let artist = rb_titlefmt::resolve_field("artist", t).text;
                            let title = rb_titlefmt::resolve_field("title", t).text;
                            let lbl = if artist.is_empty() {
                                title
                            } else {
                                format!("{artist} - {title}")
                            };
                            if cols[1]
                                .selectable_label(false, format!("▶ {lbl} ({}x)", t.play_count))
                                .double_clicked()
                            {
                                action.play_tracks_ids = Some((vec![tid], false));
                            }
                        }
                    }
                }
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_synced_lrc_timestamps_and_multi_tags() {
        let raw = "[ti:Song]\n[00:12.50][01:02.00]Chorus line\n[00:05.125]Intro line\n";
        let (lines, synced) = parse_lyrics(raw);
        assert!(synced);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].timestamp_ms, Some(5125));
        assert_eq!(lines[0].text, "Intro line");
        assert_eq!(lines[1].timestamp_ms, Some(12_500));
        assert_eq!(lines[2].timestamp_ms, Some(62_000));
    }

    #[test]
    fn compute_listening_insights_ranks_albums_and_totals() {
        let make_track = |id: i64, artist: &str, album: &str, plays: u32, rating: Option<u8>, last: Option<i64>| {
            let mut tags = rb_core::TagMap::new();
            tags.set_single("ARTIST", artist);
            tags.set_single("ALBUM", album);
            tags.set_single("TITLE", format!("Track {id}"));
            Track {
                id: TrackId(id),
                path: std::path::PathBuf::from(format!("t{id}.flac")),
                subsong_index: None,
                start_ms: None,
                end_ms: None,
                tags,
                audio: rb_core::AudioProperties {
                    duration_ms: 60_000,
                    ..Default::default()
                },
                replay_gain: rb_core::ReplayGainInfo::default(),
                file_size: 1000,
                modified_unix_secs: 0,
                added_unix_secs: 100 + id,
                last_played_unix_secs: last,
                play_count: plays,
                rating,
            }
        };
        let tracks = vec![
            make_track(1, "Artist A", "Album One", 5, Some(5), Some(50)),
            make_track(2, "Artist A", "Album One", 4, None, Some(80)),
            make_track(3, "Artist B", "Album Two", 3, Some(4), Some(10)),
        ];
        let ins = compute_listening_insights(&tracks);
        assert_eq!(ins.total_tracks, 3);
        assert_eq!(ins.total_plays, 12);
        assert_eq!(ins.total_listened_ms, 12 * 60_000);
        assert_eq!(ins.rated_tracks, 2);
        assert_eq!(ins.top_albums[0].album, "Album One");
        assert_eq!(ins.top_albums[0].total_plays, 9);
        assert_eq!(ins.forgotten_favorites[0], TrackId(3));
    }
}
