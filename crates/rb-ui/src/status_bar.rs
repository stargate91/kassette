use crate::KassetteApp;
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::RichText;
use rb_audio::OutputMode;
use rb_core::{ReplayGainMode, format_duration_ms};
use std::sync::Arc;

fn cached_status_text(app: &mut KassetteApp) -> Arc<str> {
    let Some(tid) = app.playback.playing_track_id else {
        return Arc::from("Ready");
    };
    let rev = app.catalog.metadata_rev();
    if let Some((c_tid, c_rev, ref text)) = app.caches.status_text
        && c_tid == tid
        && c_rev == rev
    {
        return Arc::clone(text);
    }
    let Some(t) = app.get_track(tid) else {
        return Arc::from("Ready");
    };
    let text: Arc<str> = Arc::from(app.status_pattern.evaluate(t));
    app.caches.status_text = Some((tid, rev, Arc::clone(&text)));
    text
}

#[derive(Clone)]
struct CachedTrackCountSummary {
    sig: (usize, usize, u64),
    text: String,
}

fn cached_count_summary(app: &KassetteApp, ui: &egui::Ui) -> String {
    let vis_len = app.playlist.visible_track_ids.len();
    let sel_count = app.playlist.selected_rows.len();
    let sel_rev = app.playlist.selected_rows.rev();
    let meta_rev = app.catalog.metadata_rev();
    let sig = (vis_len, sel_count, sel_rev ^ meta_rev.rotate_left(17));
    let cache_id = egui::Id::unique("status_count_summary");
    if let Some(hit) = ui.ctx().data(|d| {
        d.get_temp::<CachedTrackCountSummary>(cache_id)
            .filter(|c| c.sig == sig)
            .map(|c| c.text)
    }) {
        return hit;
    }
    let text = if sel_count > 0 {
        format!(
            "{vis_len} tracks · {sel_count} selected ({})",
            format_duration_ms(app.selected_total_duration_ms())
        )
    } else {
        format!("{vis_len} tracks")
    };
    ui.ctx().data_mut(|d| {
        d.insert_temp(
            cache_id,
            CachedTrackCountSummary {
                sig,
                text: text.clone(),
            },
        );
    });
    text
}

#[derive(Clone, PartialEq, Eq)]
struct SignalPathStatusSig {
    src_rate: u32,
    out_rate: u32,
    out_mode: OutputMode,
    is_bit_perfect: bool,
    resampling_active: bool,
}

#[derive(Clone)]
struct CachedSignalPathStatus {
    sig: SignalPathStatusSig,
    label: String,
}

fn format_khz(rate: u32) -> String {
    if rate.is_multiple_of(1000) {
        format!("{}kHz", rate / 1000)
    } else {
        format!("{:.1}kHz", rate as f32 / 1000.0)
    }
}

fn cached_status_signal_label(
    ui: &egui::Ui,
    sp: &rb_audio::SignalPathSnapshot,
) -> String {
    let sig = SignalPathStatusSig {
        src_rate: sp.source_sample_rate,
        out_rate: sp.output_sample_rate,
        out_mode: sp.output_mode,
        is_bit_perfect: sp.is_bit_perfect,
        resampling_active: sp.resampling_active,
    };
    let cache_id = egui::Id::unique("status_bar_signal_path_label");
    if let Some(hit) = ui.ctx().data(|d| {
        d.get_temp::<CachedSignalPathStatus>(cache_id)
            .filter(|c| c.sig == sig)
            .map(|c| c.label)
    }) {
        return hit;
    }
    let mode_tag = match sp.output_mode {
        OutputMode::WasapiExclusive => "WASAPI EXCL",
        OutputMode::Shared => "SHARED",
    };
    let label = if sp.source_sample_rate == 0 {
        format!("{mode_tag} · {}", format_khz(sp.output_sample_rate))
    } else if sp.is_bit_perfect {
        format!("{mode_tag} · Bit-Perfect {}", format_khz(sp.output_sample_rate))
    } else if sp.resampling_active {
        format!(
            "{mode_tag} · {} -> {}",
            format_khz(sp.source_sample_rate),
            format_khz(sp.output_sample_rate)
        )
    } else {
        format!("{mode_tag} · {}", format_khz(sp.output_sample_rate))
    };
    ui.ctx().data_mut(|d| {
        d.insert_temp(
            cache_id,
            CachedSignalPathStatus {
                sig,
                label: label.clone(),
            },
        );
    });
    label
}

pub(crate) fn draw_status_bar(app: &mut KassetteApp, ui: &mut egui::Ui, tokens: &ThemeTokens) {
    let accent = tokens.accent;

    egui::Panel::bottom("status_bar")
        .frame(
            egui::Frame::new()
                .fill(tokens.header_fill(app.backdrop_rendered))
                .stroke(egui::Stroke::new(1.0, tokens.border_subtle))
                .inner_margin(egui::Margin::symmetric(10, 3)),
        )
        .show(ui, |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let count_summary = cached_count_summary(app, ui);
                let sp = app.audio.metrics.signal_path();
                let sp_label = cached_status_signal_label(ui, &sp);
                let sp_color = if sp.source_sample_rate == 0 {
                    tokens.text_muted
                } else if sp.is_bit_perfect {
                    tokens.success
                } else {
                    accent
                };
                let sp_resp = ui.add(
                    egui::Button::new(RichText::new(sp_label).small().color(sp_color))
                        .frame(false),
                );
                if sp_resp
                    .on_hover_text("Inspect active audio signal path")
                    .clicked()
                {
                    app.modals.signal_path_open = !app.modals.signal_path_open;
                }
                let active_tags: [(&str, &str, bool); 4] = [
                    (
                        "RG",
                        "ReplayGain active in audio signal path",
                        app.playback.replay_gain_mode != ReplayGainMode::Off,
                    ),
                    (
                        "BS2B",
                        "Crossfeed active in audio signal path",
                        app.audio_cfg.crossfeed.enabled,
                    ),
                    (
                        "PEQ",
                        "Parametric EQ active in audio signal path",
                        app.audio_cfg.parametric_eq.enabled
                            && !app.audio_cfg.parametric_eq.bands.is_empty(),
                    ),
                    (
                        "EQ",
                        "10-band Equalizer active in audio signal path",
                        app.audio_cfg.eq_config.enabled,
                    ),
                ];
                let mut any_tag = false;
                for (tag, tip, active) in active_tags {
                    if active {
                        if !any_tag {
                            ui.separator();
                            any_tag = true;
                        }
                        ui.label(RichText::new(tag).small().strong().color(accent))
                            .on_hover_text(tip);
                    }
                }
                if app.lastfm.enabled || app.lastfm.is_connected() || app.lastfm_status.pending_count > 0 {
                    ui.separator();
                    let (lfm_text, lfm_col, lfm_tip) = if !app.lastfm.is_connected() {
                        (
                            "LFM (off)".to_string(),
                            tokens.text_muted,
                            "Last.fm not connected — click to configure",
                        )
                    } else if app.lastfm_status.auth_invalid {
                        (
                            "LFM !".to_string(),
                            tokens.danger,
                            "Last.fm session expired — click to reconnect",
                        )
                    } else if app.lastfm_status.pending_count > 0 {
                        (
                            format!("LFM ({})", app.lastfm_status.pending_count),
                            tokens.warn,
                            "Last.fm has offline queued scrobbles — click to inspect",
                        )
                    } else {
                        (
                            "LFM".to_string(),
                            tokens.success,
                            "Last.fm connected — click for scrobbler details",
                        )
                    };
                    if ui
                        .add(
                            egui::Button::new(RichText::new(lfm_text).small().color(lfm_col))
                                .frame(false),
                        )
                        .on_hover_text(lfm_tip)
                        .clicked()
                    {
                        app.modals.lastfm_popover_open = !app.modals.lastfm_popover_open;
                    }
                }
                ui.separator();
                ui.label(RichText::new(count_summary).small().color(tokens.text_muted));
                if let Some(snap) = app.job_progress.snapshot() {
                    ui.separator();
                    let extra = if snap.extra_tasks > 0 {
                        format!(" (+{})", snap.extra_tasks)
                    } else {
                        String::new()
                    };
                    if let Some(frac) = snap.primary.fraction {
                        let bar_text = snap
                            .primary
                            .count_text
                            .as_deref()
                            .map(|c| format!("{c}{extra}"))
                            .unwrap_or_else(|| format!("{:.0}%{extra}", frac * 100.0));
                        ui.add_sized(
                            [96.0, 14.0],
                            egui::ProgressBar::new(frac)
                                .text(RichText::new(bar_text).small())
                                .fill(accent),
                        );
                    } else {
                        ui.spinner();
                        if let Some(ref c) = snap.primary.count_text {
                            ui.label(RichText::new(format!("{c}{extra}")).small().color(tokens.text_muted));
                        }
                    }
                    let summary = if snap.primary.item.is_empty() {
                        snap.primary.label.clone()
                    } else {
                        format!("{}: {}", snap.primary.label, snap.primary.item)
                    };
                    ui.allocate_ui(egui::Vec2::new(210.0, 18.0), |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(&summary).small().color(tokens.text_primary))
                                .truncate(),
                        )
                        .on_hover_text(summary);
                    });
                } else if app.active_bg_jobs > 0 || app.scanning || app.converter_progress.is_some() {
                    ui.separator();
                    if let Some((done, total)) = app.converter_progress {
                        let frac = (done as f32 / total.max(1) as f32).clamp(0.0, 1.0);
                        ui.add_sized(
                            [96.0, 14.0],
                            egui::ProgressBar::new(frac)
                                .text(RichText::new(format!("{done}/{total}")).small())
                                .fill(accent),
                        );
                        ui.label(RichText::new("Converting...").small());
                    } else {
                        ui.label(RichText::new(format!("Working ({})...", app.active_bg_jobs.max(1))).small());
                        ui.spinner();
                    }
                }
                if !app.playback.queue.is_empty() {
                    ui.separator();
                    ui.label(
                        RichText::new(format!("Queue: {}", app.playback.queue.len()))
                            .small()
                            .color(accent),
                    );
                }
                if app.playback.stop_after_current {
                    ui.separator();
                    ui.label(
                        RichText::new("Stop After Current")
                            .small()
                            .color(tokens.warn),
                    );
                }
                if app.portable_mode {
                    ui.separator();
                    ui.label(RichText::new("Portable").small().color(tokens.text_muted));
                }

                // Fill remaining left space so status text truncates cleanly before colliding
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let status_text = cached_status_text(app);
                    let status_resp = ui
                        .add(
                            egui::Label::new(
                                RichText::new(status_text.as_ref())
                                    .small()
                                    .color(tokens.text_muted),
                            )
                            .truncate()
                            .sense(egui::Sense::click()),
                        )
                        .on_hover_text("Double-click to jump to playing track");
                    if status_resp.double_clicked()
                        && let Some(row) = app.playback.playing_row_idx
                    {
                        app.select_single_row(row);
                        app.playlist.scroll_to_row = Some((row, Some(egui::Align::Center)));
                    }
                });
            });
        });
}

