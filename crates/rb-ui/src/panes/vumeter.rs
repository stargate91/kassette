use crate::RustbarApp;
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{Color32, Pos2, Rect, Sense, Stroke, Vec2};
use serde::{Deserialize, Serialize};
use std::time::Instant;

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

#[derive(Default)]
pub(crate) struct VuBallistics {
    pub(crate) needle_l: f32,
    pub(crate) needle_r: f32,
    pub(crate) last_update: Option<Instant>,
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
        self.needle_l +=
            (target_l - self.needle_l) * if target_l >= self.needle_l { alpha_up } else { alpha_dn };
        self.needle_r +=
            (target_r - self.needle_r) * if target_r >= self.needle_r { alpha_up } else { alpha_dn };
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
                draw_analog_vu_gauge(&mut cols[0], "L", app.vu_ballistics.needle_l, None, tokens);
                draw_analog_vu_gauge(&mut cols[1], "R", app.vu_ballistics.needle_r, None, tokens);
            });
        } else {
            let each_h = ((avail.y - 6.0) * 0.5).max(70.0);
            egui::ScrollArea::vertical()
                .id_salt("vu_stacked_scroll")
                .show(ui, |ui| {
                    draw_analog_vu_gauge(ui, "L", app.vu_ballistics.needle_l, Some(each_h), tokens);
                    ui.add_space(4.0);
                    draw_analog_vu_gauge(ui, "R", app.vu_ballistics.needle_r, Some(each_h), tokens);
                });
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
                Rect::from_min_max(
                    Pos2::new((p_rect.right() - 3.0).max(rect.left()), rect.top()),
                    p_rect.max,
                ),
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

struct VuDialLut {
    arc_dirs: [(f32, f32); 29],
    tick_dirs: [(&'static str, f32, f32, bool); 5],
}

static VU_DIAL_LUT: std::sync::LazyLock<VuDialLut> = std::sync::LazyLock::new(|| {
    let start_ang = -138.0_f32.to_radians();
    let end_ang = -42.0_f32.to_radians();
    let arc_dirs = std::array::from_fn(|i| {
        let a = start_ang + (end_ang - start_ang) * (i as f32 / 28.0);
        (a.cos(), a.sin())
    });
    let ticks = [(0.0, "-20"), (0.35, "-10"), (0.60, "-6"), (0.80, "0"), (1.0, "+3")];
    let tick_dirs = ticks.map(|(t, lbl)| {
        let a = start_ang + (end_ang - start_ang) * t;
        (lbl, a.cos(), a.sin(), t >= 0.80)
    });
    VuDialLut { arc_dirs, tick_dirs }
});

fn draw_analog_vu_gauge(
    ui: &mut egui::Ui,
    channel: &str,
    level_norm: f32,
    max_h: Option<f32>,
    tokens: ThemeTokens,
) {
    let avail = ui.available_size();
    let w = avail.x.max(84.0);
    let cap_h = max_h.unwrap_or(avail.y);
    let h = cap_h.min(w * 0.68).clamp(64.0, 170.0);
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
    let radius = (rect.width() * 0.44).min(rect.height() - 24.0).max(16.0);
    let start_ang = -138.0_f32.to_radians();
    let end_ang = -42.0_f32.to_radians();

    // Draw scale arc & red overload zone (> 0.80) using precomputed trig directions
    let lut = &*VU_DIAL_LUT;
    let split = 23_usize; // step 22..28 corresponds to t >= 0.80 (23/28 = 0.82)
    let mut normal_pts = Vec::with_capacity(split + 1);
    for &(cx, cy) in &lut.arc_dirs[..=split] {
        normal_pts.push(pivot + Vec2::new(cx, cy) * radius);
    }
    p.add(egui::Shape::line(normal_pts, Stroke::new(1.5, tokens.text_muted)));

    let mut hot_pts = Vec::with_capacity(lut.arc_dirs.len() - split);
    for &(cx, cy) in &lut.arc_dirs[split..] {
        hot_pts.push(pivot + Vec2::new(cx, cy) * radius);
    }
    p.add(egui::Shape::line(hot_pts, Stroke::new(2.5, tokens.danger)));

    if radius >= 38.0 {
        let label_font = egui::FontId::monospace(9.5);
        for &(lbl, cx, cy, is_hot) in &lut.tick_dirs {
            let dir = Vec2::new(cx, cy);
            let col = if is_hot { tokens.danger } else { tokens.text_muted };
            p.line_segment([pivot + dir * (radius - 5.0), pivot + dir * radius], Stroke::new(1.2, col));
            p.text(
                pivot + dir * (radius - 14.0),
                egui::Align2::CENTER_CENTER,
                lbl,
                label_font.clone(),
                col,
            );
        }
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

